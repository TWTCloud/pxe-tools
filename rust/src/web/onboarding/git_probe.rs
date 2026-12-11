// SPDX-License-Identifier: LGPL-3.0-only

use super::{field, options, store};
use crate::web::{ansible_settings::valid_branch, jobs::json_reply, ErrorBox, Reply};
use hyper::StatusCode;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

const KEY: &str = "rust_wizard_git_probe";
pub(super) const INVALID_REPOSITORY: &str =
    "Indiquez une URL Git HTTPS ou SSH sans secret dans l’adresse.";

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

#[derive(Deserialize, Serialize)]
pub(super) struct Probe {
    pub(super) id: String,
    pub(super) repository: String,
    pub(super) state: State,
    #[serde(default)]
    pub(super) branches: Vec<String>,
    #[serde(default)]
    pub(super) default_branch: Option<String>,
}

impl Probe {
    pub(super) fn usable(&self) -> bool {
        self.state == State::Ready && !self.branches.is_empty()
    }

    pub(super) fn waiting(&self) -> bool {
        matches!(self.state, State::Pending | State::Running)
    }

    pub(super) fn status(&self) -> &'static str {
        match self.state {
            State::Pending | State::Running => "Connexion au dépôt…",
            State::Ready if self.branches.is_empty() => "Aucune branche utilisable dans ce dépôt. Ajoutez une branche, puis réessayez.",
            State::Ready => "Dépôt vérifié. Choisissez une branche dans la liste.",
            State::Failed => "Connexion impossible. Vérifiez l’URL et l’accès Git sur le serveur, puis réessayez.",
            State::GitUnavailable => "Git est indisponible sur le serveur. Installez Git, ou décochez la synchronisation pour continuer.",
            State::SshUnavailable => "La clé SSH Git configurée est introuvable. Préparez l’accès SSH sur le serveur, ou décochez la synchronisation pour continuer.",
        }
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
    }
    Ok(probe)
}

pub(super) fn start(db: &Connection, repository: &str) -> Result<Probe, ErrorBox> {
    let probe = Probe {
        id: crate::random_token()?,
        repository: repository.to_owned(),
        state: State::Pending,
        branches: Vec::new(),
        default_branch: None,
    };
    store(db, KEY, &serde_json::to_string(&probe)?)?;
    Ok(probe)
}

pub(super) fn clear(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM settings WHERE key=?1", [KEY])?;
    Ok(())
}

pub(super) fn accepts(
    db: &Connection,
    options: &options::Options,
    id: &str,
) -> Result<bool, ErrorBox> {
    Ok(current(db, &options.repository)?.is_some_and(|probe| {
        probe.id == id && probe.usable() && probe.branches.contains(&options.branch)
    }))
}

pub(super) fn request(
    db: &Connection,
    fields: &HashMap<String, String>,
) -> Result<Reply, ErrorBox> {
    let repository = field(fields, "repo_url");
    if !options::repository_url(repository)
        || fields
            .keys()
            .any(|key| !matches!(key.as_str(), "repo_url" | "git_probe_action" | "git_probe"))
    {
        return json_reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"message": INVALID_REPOSITORY}),
        );
    }
    let probe = match field(fields, "git_probe_action") {
        "check" if !fields.contains_key("git_probe") => Some(start(db, repository)?),
        "status" => current(db, repository)?.filter(|probe| probe.id == field(fields, "git_probe")),
        _ => {
            return json_reply(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({"message": INVALID_REPOSITORY}),
            )
        }
    };
    match probe {
        Some(probe) => json_reply(
            StatusCode::OK,
            json!({
                "id": probe.id, "state": probe.state, "branches": probe.branches,
                "default_branch": probe.default_branch, "message": probe.status(),
            }),
        ),
        None => json_reply(
            StatusCode::CONFLICT,
            json!({
                "message": "La vérification n’est plus disponible. Vérifiez à nouveau le dépôt.",
            }),
        ),
    }
}
