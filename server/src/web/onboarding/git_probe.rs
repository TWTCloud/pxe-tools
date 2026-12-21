// SPDX-License-Identifier: LGPL-3.0-only

use super::{field, options, store};
use crate::{
    setting,
    web::{
        ansible_settings::{profile_allowed, valid_branch, valid_profile},
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

const KEY: &str = "rust_wizard_git_probe";
pub(super) const INVALID_REPOSITORY: &str =
    "Indiquez une URL Git HTTPS ou SSH sans secret dans l’adresse.";
pub(super) const INVALID_SELECTION: &str =
    "Vérifiez le dépôt et confirmez le profil ou le dépôt entier avant de continuer.";

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Pending,
    Running,
    Ready,
    Failed,
    GitUnavailable,
    SshUnavailable,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProfileState {
    Found,
    Missing,
    Invalid,
    Unavailable,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Profile {
    pub(super) name: String,
    pub(super) path: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Probe {
    pub(super) id: String,
    pub(super) repository: String,
    pub(super) state: State,
    #[serde(default)]
    pub(super) branches: Vec<String>,
    #[serde(default)]
    pub(super) default_branch: Option<String>,
    #[serde(default)]
    pub(super) inspected_branch: Option<String>,
    #[serde(default)]
    pub(super) requested_branch: String,
    #[serde(default)]
    pub(super) requested_profile: String,
    #[serde(default)]
    pub(super) profile_state: Option<ProfileState>,
    #[serde(default)]
    pub(super) profiles: Vec<Profile>,
}

impl Probe {
    pub(super) fn usable(&self) -> bool {
        self.state == State::Ready && !self.branches.is_empty()
    }

    pub(super) fn waiting(&self) -> bool {
        matches!(self.state, State::Pending | State::Running)
    }

    pub(super) fn status(&self, whole_allowed: bool) -> String {
        let plain = match self.state {
            State::Pending | State::Running => "Recherche de la branche et des profils PXE…",
            State::Ready if self.branches.is_empty() => "Aucune branche utilisable dans ce dépôt. Ajoutez une branche, puis réessayez.",
            State::Ready if self.inspected_branch.is_none() => "Choisissez une branche dans les options avancées, puis vérifiez le dépôt.",
            State::Ready => match (self.profile_state, self.profiles.as_slice()) {
                (Some(ProfileState::Found), [profile]) => return format!("Profil « {} » détecté.", profile.name),
                (Some(ProfileState::Found), _) => "Plusieurs profils PXE ont été détectés. Choisissez celui à utiliser.",
                (Some(ProfileState::Missing), _) if whole_allowed => "Aucun profil PXE détecté. Vous pouvez utiliser le dépôt entier.",
                (Some(ProfileState::Missing), _) => "Aucun profil PXE détecté. Indiquez son chemin dans les options avancées.",
                (Some(ProfileState::Invalid), _) => "Aucun profil PXE valide trouvé. Vérifiez le manifeste ou indiquez son chemin dans les options avancées.",
                _ => "La vérification des profils PXE a échoué. Vérifiez à nouveau le dépôt.",
            },
            State::Failed => "PXE Tools n’a pas pu lire le dépôt. Vérifiez son adresse. S’il est privé, suivez les étapes pour donner accès au serveur.",
            State::GitUnavailable => "Git est indisponible sur le serveur. Installez Git, ou décochez la synchronisation pour continuer.",
            State::SshUnavailable => "Le serveur ne trouve pas la clé SSH configurée pour Git. Suivez le guide de préparation de la clé, puis réessayez.",
        };
        plain.to_owned()
    }
}

pub(super) fn fresh(db: &Connection) -> rusqlite::Result<Option<Probe>> {
    let value: Option<String> = db.query_row(
        "SELECT value FROM settings WHERE key=?1 AND updated_at >= datetime('now', '-5 minutes')",
        [KEY], |row| row.get(0),
    ).optional()?;
    Ok(value.and_then(|value| serde_json::from_str(&value).ok()))
}

pub(super) fn current(db: &Connection, repository: &str) -> Result<Option<Probe>, ErrorBox> {
    let mut probe = fresh(db)?.filter(|probe| probe.repository == repository);
    if let Some(probe) = &mut probe {
        probe.branches.retain(|branch| valid_branch(branch));
        probe.branches.sort_unstable();
        probe.branches.dedup();
        probe.default_branch = probe
            .default_branch
            .take()
            .filter(|branch| probe.branches.contains(branch));
        probe.inspected_branch = probe
            .inspected_branch
            .take()
            .filter(|branch| probe.branches.contains(branch));
        probe
            .profiles
            .retain(|profile| !profile.path.is_empty() && valid_profile(&profile.path));
    }
    Ok(probe)
}

pub(super) fn start(
    db: &Connection,
    repository: &str,
    branch: &str,
    profile: &str,
) -> Result<Probe, ErrorBox> {
    let probe = Probe {
        id: crate::random_token()?,
        repository: repository.to_owned(),
        state: State::Pending,
        branches: Vec::new(),
        default_branch: None,
        inspected_branch: None,
        requested_branch: branch.to_owned(),
        requested_profile: profile.to_owned(),
        profile_state: None,
        profiles: Vec::new(),
    };
    store(db, KEY, &serde_json::to_string(&probe)?)?;
    Ok(probe)
}

pub(super) fn clear(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM settings WHERE key=?1", [KEY])?;
    Ok(())
}

pub(super) fn whole_repository_allowed(db: &Connection) -> Result<bool, ErrorBox> {
    Ok(setting(db, "ansible_approved_sources")? != "on"
        && profile_allowed("", &setting(db, "ansible_playbooks_dir")?))
}

pub(super) fn resolve(
    db: &Connection,
    options: &mut options::Options,
    id: &str,
    requested_profile: &str,
    whole_repository: bool,
) -> Result<bool, ErrorBox> {
    let Some(probe) = current(db, &options.repository)?.filter(|probe| {
        probe.id == id && probe.usable() && probe.requested_profile == requested_profile
    }) else {
        return Ok(false);
    };
    let Some(inspected) = probe.inspected_branch else {
        return Ok(false);
    };
    if !options.branch.is_empty() && options.branch != inspected {
        return Ok(false);
    }
    match (probe.profile_state, whole_repository) {
        (Some(ProfileState::Missing), true)
            if options.profile.is_empty() && whole_repository_allowed(db)? => {}
        (Some(ProfileState::Found), false) => {
            if let [profile] = probe.profiles.as_slice() {
                if options.profile.is_empty() {
                    options.profile.clone_from(&profile.path);
                }
            }
            if !probe
                .profiles
                .iter()
                .any(|profile| profile.path == options.profile)
            {
                return Ok(false);
            }
        }
        _ => return Ok(false),
    }
    options.branch = inspected;
    Ok(true)
}

pub(super) fn request(
    db: &Connection,
    fields: &HashMap<String, String>,
) -> Result<Reply, ErrorBox> {
    let repository = options::normalized_repository(field(fields, "repo_url"));
    let branch = field(fields, "repo_branch");
    let profile = field(fields, "git_profile_path");
    if !options::repository_url(&repository)
        || (!branch.is_empty() && !valid_branch(branch))
        || !valid_profile(profile)
        || fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "repo_url" | "git_probe_action" | "git_probe" | "repo_branch" | "git_profile_path"
            )
        })
    {
        return json_reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"message": INVALID_REPOSITORY}),
        );
    }
    let probe = match field(fields, "git_probe_action") {
        "check" if !fields.contains_key("git_probe") => {
            Some(start(db, &repository, branch, profile)?)
        }
        "status" if branch.is_empty() && profile.is_empty() => {
            current(db, &repository)?.filter(|probe| probe.id == field(fields, "git_probe"))
        }
        _ => {
            return json_reply(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({"message": INVALID_REPOSITORY}),
            )
        }
    };
    match probe {
        Some(probe) => {
            let whole_allowed = whole_repository_allowed(db)?;
            json_reply(
                StatusCode::OK,
                json!({
                    "id": probe.id, "state": probe.state, "branches": probe.branches,
                    "default_branch": probe.default_branch, "inspected_branch": probe.inspected_branch,
                    "profile_state": probe.profile_state, "profiles": probe.profiles,
                    "whole_allowed": whole_allowed, "message": probe.status(whole_allowed),
                }),
            )
        }
        None => json_reply(
            StatusCode::CONFLICT,
            json!({
                "message": "La vérification n’est plus disponible. Vérifiez à nouveau le dépôt.",
            }),
        ),
    }
}
