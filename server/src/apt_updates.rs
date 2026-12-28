// SPDX-License-Identifier: AGPL-3.0-only

use crate::setting;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, env, error::Error, fs, path::Path, process::Command};

pub(crate) const KEY: &str = "apt_console_update";
pub(crate) const CORE: &str = "pxe-tools";
pub(crate) const ANSIBLE: &str = "pxe-tools-ansible";
pub(crate) const RENAMED_CORE: &str = "twt-deploy";
pub(crate) const RENAMED_ANSIBLE: &str = "twt-deploy-ansible";
type ErrorBox = Box<dyn Error + Send + Sync>;

pub(crate) fn version<'a>(
    versions: &'a BTreeMap<String, String>,
    package: &str,
) -> Option<&'a String> {
    let renamed = match package {
        CORE => RENAMED_CORE,
        ANSIBLE => RENAMED_ANSIBLE,
        _ => package,
    };
    versions.get(renamed).or_else(|| versions.get(package))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct State {
    pub phase: Phase,
    pub channel: Channel,
    pub candidate_channel: Channel,
    /// Last suite the updater read in the server's own APT source. A different
    /// suite is a newer decision than `channel`. The console only carries it over.
    pub source_channel: Channel,
    pub installed: BTreeMap<String, String>,
    pub candidates: BTreeMap<String, String>,
    pub checked_at: i64,
    pub step: Option<Step>,
    pub progress: Option<u8>,
    pub initial_setup: bool,
    pub install_module: bool,
    pub activate_module: bool,
    pub reboot_boot_id: String,
    pub reboot_requested_at: i64,
    pub blockers: Vec<BlockerRef>,
    pub system: SystemUpdates,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct SystemUpdates {
    pub name: String,
    pub packages: Option<Vec<SystemPackage>>,
    pub debian_available: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct SystemPackage {
    pub name: String,
    pub installed: String,
    pub candidate: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct BlockerRef {
    pub source: String,
    pub id: i64,
}

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Channel {
    #[default]
    Stable,
    Test,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Step {
    Verify,
    Download,
    Prepare,
    Apply,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    #[default]
    Idle,
    Queued,
    Checking,
    InstallQueued,
    Installing,
    Available,
    UpToDate,
    Installed,
    Busy,
    Changed,
    Failed,
    Unavailable,
    RebootQueued,
    Rebooting,
    RebootBusy,
    RebootFailed,
}

impl Phase {
    pub fn pending(self) -> bool {
        matches!(
            self,
            Self::Queued
                | Self::Checking
                | Self::InstallQueued
                | Self::Installing
                | Self::RebootQueued
                | Self::Rebooting
        )
    }
}

impl State {
    pub(crate) fn queue_module_install(&mut self, activate: bool) {
        self.phase = Phase::InstallQueued;
        self.initial_setup = false;
        self.install_module = true;
        self.activate_module = activate;
        self.candidates.clear();
        self.step = None;
        self.progress = None;
        self.blockers.clear();
    }

    pub(crate) fn installing_module(&self) -> bool {
        matches!(self.phase, Phase::InstallQueued | Phase::Installing) && self.install_module
    }

    pub(crate) fn read(db: &Connection) -> Result<Self, ErrorBox> {
        let stored = setting(db, KEY)?;
        if stored.is_empty() {
            return Ok(Self::default());
        }
        let mut state: Self = serde_json::from_str(&stored)?;
        if state.channel != state.candidate_channel {
            state.candidates.clear();
        }
        if matches!(
            state.phase,
            Phase::RebootQueued | Phase::Rebooting | Phase::RebootBusy | Phase::RebootFailed
        ) {
            let same_boot = boot_id().is_some_and(|id| id == state.reboot_boot_id);
            if !same_boot || !reboot_required() {
                state.phase = Phase::Installed;
            } else if matches!(state.phase, Phase::RebootQueued | Phase::Rebooting) {
                let now: i64 = db.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
                if now.saturating_sub(state.reboot_requested_at) >= 90 {
                    state.phase = Phase::RebootFailed;
                }
            }
        }
        Ok(state)
    }
}

pub(crate) fn reboot_required() -> bool {
    Path::new("/run/reboot-required").is_file()
}

pub(crate) fn boot_id() -> Option<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let id = id.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

pub(crate) fn module_installed() -> bool {
    Path::new("/usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf").is_file()
}

pub(crate) fn enabled() -> bool {
    cfg!(target_os = "linux")
        && env::var("PXE_APT_CONSOLE_UPDATES").as_deref() == Ok("1")
        && env::var("PXE_SERVICE_MANAGER").as_deref() == Ok("systemd")
}

pub(crate) fn dispatch(db: &Connection, startup: bool) -> Result<bool, ErrorBox> {
    if !enabled() {
        return Ok(false);
    }
    let phase = State::read(db)?.phase;
    if matches!(
        phase,
        Phase::Queued | Phase::InstallQueued | Phase::RebootQueued
    ) || (startup && matches!(phase, Phase::Checking | Phase::Installing))
    {
        let status = Command::new("/usr/bin/systemctl")
            .args(["start", "--no-block", "pxe-tools-apt-update.service"])
            .status()?;
        if !status.success() {
            return Err("Impossible de démarrer le service de mise à jour APT".into());
        }
    }
    // Let the native package lifecycle quiesce the worker before replacing it.
    Ok(matches!(
        phase,
        Phase::InstallQueued | Phase::Installing | Phase::RebootQueued | Phase::Rebooting
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_writes_keep_the_last_suite_seen_in_the_source() {
        let mut state: State =
            serde_json::from_str(r#"{"channel":"test","source_channel":"test"}"#).unwrap();
        state.channel = Channel::Stable;
        let stored = serde_json::to_value(&state).unwrap();
        assert_eq!(stored["channel"], "stable");
        assert_eq!(stored["source_channel"], "test");
    }
}
