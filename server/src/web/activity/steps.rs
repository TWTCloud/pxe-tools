// SPDX-License-Identifier: AGPL-3.0-only

#[cfg(test)]
#[path = "steps_tests.rs"]
mod tests;

use super::{escape, Permission};
use crate::monitoring::Checkpoint;
use rusqlite::Connection;
use std::fmt::Write;

// What the device reported for one catalogue step.
struct Signal {
    code: String,
    time: String,
    error: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::web) enum State {
    Done,
    Current,
    // The next step, for which the device has sent nothing yet.
    Waiting,
    Failed,
    // Skipped over by a later signal.
    Unreported,
    Upcoming,
    Unreached,
}

pub(in crate::web) struct Entry<'a> {
    pub(in crate::web) step: &'a Checkpoint,
    pub(in crate::web) state: State,
    // When the device signalled it, as SQLite stores it.
    pub(in crate::web) at: Option<&'a str>,
    // Recorded by the server, without the device's own signal.
    pub(in crate::web) assumed: bool,
}

pub(in crate::web) struct Progress<'a> {
    steps: &'a [Checkpoint],
    signals: Vec<Signal>,
    status: &'a str,
    // The step in progress, or the one that stopped the operation.
    active: Option<usize>,
}

impl<'a> Progress<'a> {
    pub(in crate::web) fn read(
        db: &Connection,
        action: i64,
        steps: &'a [Checkpoint],
        status: &'a str,
    ) -> rusqlite::Result<Self> {
        let mut query = db.prepare(
            "SELECT checkpoint,MIN(created_at),MAX(level='error') FROM machine_events
             WHERE action_id=?1 AND checkpoint IS NOT NULL GROUP BY checkpoint",
        )?;
        let signals = query
            .query_map([action], |row| {
                Ok(Signal {
                    code: row.get(0)?,
                    time: row.get(1)?,
                    error: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut progress = Self {
            steps,
            signals,
            status,
            active: None,
        };
        if matches!(status, "pending" | "running" | "failed") {
            let next = progress.last().map_or(0, |last| {
                let waiting = steps[last].starts_work()
                    || progress
                        .signal(&steps[last])
                        .is_some_and(|signal| signal.error);
                last + usize::from(!waiting)
            });
            progress.active = Some(next).filter(|next| *next < steps.len());
        }
        Ok(progress)
    }

    // The device's own signal outranks the one the server assumed.
    fn signal(&self, step: &Checkpoint) -> Option<&Signal> {
        self.signals
            .iter()
            .filter(|signal| step.has_code(&signal.code))
            .min_by_key(|signal| step.assumed_by(&signal.code))
    }

    fn last(&self) -> Option<usize> {
        self.steps
            .iter()
            .rposition(|step| self.signal(step).is_some())
    }

    // A finished operation may skip the last steps, such as Ansible without a playbook.
    fn visible(&self) -> &'a [Checkpoint] {
        match (self.status, self.last()) {
            ("success", last) => &self.steps[..last.map_or(0, |last| last + 1)],
            _ => self.steps,
        }
    }

    pub(in crate::web) fn entries(&self) -> Vec<Entry<'_>> {
        self.visible()
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let signal = self.signal(step);
                let active = self.active == Some(index);
                let failed = active
                    && (self.status == "failed" || signal.is_some_and(|signal| signal.error));
                let state = match (active, failed, signal) {
                    (_, true, _) => State::Failed,
                    (true, _, Some(_)) => State::Current,
                    (true, _, None) => State::Waiting,
                    (false, _, Some(_)) => State::Done,
                    _ if self.last().is_some_and(|last| index < last) => State::Unreported,
                    _ if self.active.is_some() && self.status != "failed" => State::Upcoming,
                    _ => State::Unreached,
                };
                Entry {
                    step,
                    state,
                    at: signal.map(|signal| signal.time.as_str()),
                    assumed: signal.is_some_and(|signal| step.assumed_by(&signal.code)),
                }
            })
            .collect()
    }

    // The step that stopped the operation.
    pub(in crate::web) fn failed_step(&self) -> Option<&'a Checkpoint> {
        let steps = self.steps;
        self.active
            .filter(|_| self.status == "failed")
            .map(|active| &steps[active])
    }

    pub(in crate::web) fn last_signal(&self) -> Option<&str> {
        self.signals
            .iter()
            .map(|signal| signal.time.as_str())
            .max()
    }

    pub(super) fn render(&self, html: &mut String) -> std::fmt::Result {
        let entries = self.entries();
        if entries.is_empty() {
            return Ok(());
        }
        html.push_str(r#"<h2>Étapes</h2><ol class="job-preparation-stages task-steps">"#);
        for entry in entries {
            html.push_str(match entry.state {
                State::Failed => r#"<li data-stage="failed" aria-current="step"><span>"#,
                State::Current | State::Waiting => {
                    r#"<li data-stage="current" aria-current="step"><span>"#
                }
                State::Done => r#"<li data-stage="done"><span>"#,
                _ => "<li><span>",
            });
            escape(html, entry.step.label());
            html.push_str("</span><small>");
            match (entry.state, entry.at) {
                (State::Failed, Some(at)) => {
                    html.push_str("En échec, commencée à ");
                    clock(html, at)?;
                }
                (State::Failed, None) => html.push_str("En échec"),
                (State::Current, Some(at)) => {
                    html.push_str("En cours depuis ");
                    clock(html, at)?;
                }
                (State::Waiting, _) => html.push_str("En attente"),
                (State::Done, Some(at)) => {
                    html.push_str(if entry.assumed {
                        "Non confirmée, supposée à "
                    } else if entry.step.starts_work() {
                        "Commencée à "
                    } else {
                        "Terminée à "
                    });
                    clock(html, at)?;
                }
                (State::Unreported, _) => html.push_str("Non signalée"),
                (State::Upcoming, _) => html.push_str("À venir"),
                _ => html.push_str("Non atteinte"),
            }
            html.push_str("</small></li>");
        }
        html.push_str("</ol>");
        Ok(())
    }

    // What is happening and what to do, in one sentence.
    pub(super) fn summary(
        &self,
        html: &mut String,
        kind: &str,
        ended: Option<&str>,
        ansible_failed: bool,
    ) {
        html.push_str("<p>");
        match self.status {
            "pending" if kind == "disktest" => html.push_str("Le test commence au prochain démarrage de l’appareil sur le réseau (PXE), ou tout de suite si l’appareil attend déjà une instruction."),
            "pending" => html.push_str("En attente du démarrage de l’appareil sur le réseau (PXE). S’il ne démarre pas de lui-même, allumez-le ou redémarrez-le."),
            "running" => {
                html.push_str("Cette page s’actualise seule.");
                if let Some(time) = self.last_signal() {
                    html.push_str(" Dernier signal de l’appareil : ");
                    escape(html, time);
                    html.push_str(" UTC.");
                }
            }
            "failed" if ansible_failed => html.push_str("Le système est installé, mais sa configuration Ansible a échoué. Consultez le journal de post-installation, puis réessayez."),
            "failed" => {
                html.push_str("L’opération a échoué");
                if let Some(active) = self.active {
                    html.push_str(" à l’étape « ");
                    escape(html, self.steps[active].label());
                    html.push_str(" »");
                }
                html.push_str(". Consultez le journal et les événements ci-dessous avant de la reprogrammer.");
            }
            "success" => ending(html, "Opération terminée", ended, ""),
            "cancelled" => ending(html, "Suivi clôturé", ended, " TWT Deploy n’attend plus de signal pour cette opération."),
            _ => {}
        }
        html.push_str("</p>");
    }
}

fn ending(html: &mut String, label: &str, ended: Option<&str>, rest: &str) {
    html.push_str(label);
    if let Some(ended) = ended.filter(|ended| !ended.is_empty()) {
        html.push_str(" le ");
        escape(html, ended);
        html.push_str(" UTC");
    }
    html.push('.');
    html.push_str(rest);
}

// SQLite stores `YYYY-MM-DD HH:MM:SS` in UTC. The full date stays in the events below.
fn clock(html: &mut String, time: &str) -> std::fmt::Result {
    html.push_str(r#"<time datetime=""#);
    escape(html, time);
    html.push_str(r#"Z">"#);
    escape(html, time.get(11..16).unwrap_or(time));
    write!(html, " UTC</time>")
}

// The right, the form and the name of what can be scheduled again after a failure.
pub(in crate::web) fn reschedule(
    kind: &str,
) -> Option<(Permission, &'static str, &'static str)> {
    Some(match kind {
        "install_only" | "reinstall" => (Permission::Deploy, "deploy", "l’installation"),
        "wipe_only" => (Permission::Wipe, "wipe-disks", "l’effacement"),
        "disktest" => (Permission::Disks, "disktest", "le test"),
        _ => return None,
    })
}

// The form that schedules the same kind of operation again.
pub(super) fn retry(
    html: &mut String,
    machine: i64,
    kind: &str,
    ansible_failed: bool,
    allows: &dyn Fn(Permission) -> bool,
) -> std::fmt::Result {
    if ansible_failed {
        return write!(
            html,
            r##"<p><a class="button button--quiet" href="/admin/inventaire/{machine}#ansible">Ouvrir l’automatisation Ansible</a></p>"##
        );
    }
    let Some((permission, form, label)) = reschedule(kind) else {
        return Ok(());
    };
    if allows(permission) {
        write!(
            html,
            r#"<p><a class="button button--quiet" href="/admin/inventaire/{machine}/{form}">Reprogrammer {label}</a></p>"#
        )?;
    }
    Ok(())
}
