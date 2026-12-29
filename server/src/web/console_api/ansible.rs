// SPDX-License-Identifier: AGPL-3.0-only

//! Ansible pour la nouvelle console : réglages, approbation des sources et des variables, coffre et
//! commandes d’un appareil. Les règles sont celles des pages HTML.

#[cfg(test)]
mod tests;

use super::{
    device_actions::{read, Nothing},
    devices::device_id,
    error, method_not_allowed, not_found, sentence,
    settings::{invalid, refused, write},
};
use crate::{
    apt_updates, setting,
    web::{
        access::{Account, Permission},
        ansible_settings::{self, Fields, DEFAULT_TARGET_USER, DEFAULT_WORKDIR},
        ansible_webhook,
        device_ansible::{self, Outcome},
        devices::approved_sources,
        jobs::json_reply,
        onboarding,
        preset_ansible::Choices,
        presets::valid_playbook,
        ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{borrow::Cow, path::Path};

const CHANGED_SOURCES: &str =
    "Les sources ont changé. Relisez les fichiers avant de les approuver.";
const CHANGED_VARIABLES: &str =
    "Les variables ont changé. Relisez-les avant de les approuver.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Git {
    sync_presets: bool,
    repo_url: String,
    repo_branch: String,
    repo_profile: String,
    approved_sources: bool,
    github_user: String,
    /// Vide : le jeton enregistré est gardé.
    #[serde(default)]
    github_token: String,
    #[serde(default)]
    github_token_clear: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Module {
    enabled: bool,
    target_user: String,
    ssh_pubkey: String,
    playbooks_dir: Option<String>,
    webhook_enabled: bool,
    #[serde(default)]
    webhook_secret: String,
    #[serde(default)]
    webhook_secret_clear: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Approval {
    playbook: String,
    digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct VariablesApproval {
    digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Vault {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct AutoDeploy {
    enabled: bool,
}

pub(in crate::web) enum Command {
    Pull,
    Redeploy,
    Retry,
}

pub(in crate::web) enum Route {
    View,
    Git(Option<Box<Git>>),
    Module(Option<Box<Module>>),
    WebhookSecret(Option<Nothing>),
    Approve(Option<Approval>),
    ApproveVariables(Option<VariablesApproval>),
    Vault(Option<Vault>),
    Device(i64, Command, Option<Nothing>),
    AutoDeploy(i64, Option<AutoDeploy>),
}

impl Route {
    /// `None` : l’adresse ne concerne pas Ansible.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let segments: Vec<_> = path.split('/').collect();
        let route = match (&segments[..], method) {
            (["settings", "ansible"], _) if readable => Self::View,
            (["settings", "ansible", "git"], &Method::PUT) => Self::Git(read(body).map(Box::new)),
            (["settings", "ansible", "module"], &Method::PUT) => {
                Self::Module(read(body).map(Box::new))
            }
            (["settings", "ansible", "webhook-secret"], &Method::POST) => {
                Self::WebhookSecret(read(body))
            }
            (["settings", "ansible", "approve"], &Method::POST) => Self::Approve(read(body)),
            (["settings", "ansible", "approve-variables"], &Method::POST) => {
                Self::ApproveVariables(read(body))
            }
            (["settings", "ansible", "vault"], &Method::POST) => Self::Vault(read(body)),
            (["devices", id, "ansible", "auto-deploy"], &Method::PUT) => match device_id(id) {
                Some(id) => Self::AutoDeploy(id, read(body)),
                None => return Ok(None),
            },
            (
                ["devices", id, "ansible", command @ ("pull" | "redeploy" | "retry")],
                &Method::POST,
            ) => {
                let Some(id) = device_id(id) else {
                    return Ok(None);
                };
                let command = match *command {
                    "pull" => Command::Pull,
                    "redeploy" => Command::Redeploy,
                    _ => Command::Retry,
                };
                Self::Device(id, command, read(body))
            }
            (
                ["settings", "ansible"]
                | [
                    "settings",
                    "ansible",
                    "git" | "module" | "webhook-secret" | "approve" | "approve-variables" | "vault",
                ]
                | ["devices", _, "ansible", "pull" | "redeploy" | "retry" | "auto-deploy"],
                _,
            ) => return Err(method_not_allowed()),
            _ => return Ok(None),
        };
        Ok(Some(route))
    }

    /// La lecture des réglages se limite au bilan des variables pour un lecteur.
    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::View => Permission::SettingsRead,
            Self::Device(..) | Self::AutoDeploy(..) => Permission::Ansible,
            _ => Permission::Admin,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::View if !account.admin => json_reply(
                StatusCode::OK,
                json!({ "variable_status": variable_status(db)? }),
            ),
            Self::View => json_reply(StatusCode::OK, view(db)?),
            Self::Git(Some(body)) => save_git(path, body),
            Self::Module(Some(body)) => save_module(path, body),
            Self::WebhookSecret(Some(_)) => new_secret(path),
            Self::Approve(Some(body)) => approve(path, body),
            Self::ApproveVariables(Some(body)) => approve_variables(path, &body.digest),
            Self::Vault(Some(body)) => vault(db, &body.password),
            Self::Device(id, command, Some(_)) => run(path, *id, command),
            Self::AutoDeploy(id, Some(body)) => Ok(
                if device_ansible::set_auto_deploy(path, *id, body.enabled)? {
                    json_reply(StatusCode::OK, json!({ "enabled": body.enabled }))?
                } else {
                    not_found()
                },
            ),
            Self::Git(None)
            | Self::Module(None)
            | Self::WebhookSecret(None)
            | Self::Approve(None)
            | Self::ApproveVariables(None)
            | Self::Vault(None)
            | Self::Device(_, _, None)
            | Self::AutoDeploy(_, None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
        }
    }
}

/// Les noms que lit la validation commune avec les pages.
fn form<'a>(pairs: impl IntoIterator<Item = (&'static str, &'a str)>) -> Fields<'a> {
    pairs
        .into_iter()
        .map(|(name, value)| (Cow::Borrowed(name), Cow::Borrowed(value)))
        .collect()
}

fn api_field(field: &str) -> &str {
    match field {
        "preset_git_enabled" => "sync_presets",
        "github_push_token" => "github_token",
        other => other,
    }
}

fn refusal((field, message): ansible_settings::Refused) -> Reply {
    invalid(api_field(field), &sentence(message))
}

fn module_required() -> Reply {
    refused(StatusCode::CONFLICT, ansible_settings::MODULE_REQUIRED)
}

fn saved(db: &Connection) -> Result<Reply, ErrorBox> {
    Ok(json_reply(StatusCode::OK, view(db)?)?)
}

fn save_git(path: &Path, body: &Git) -> Result<Reply, ErrorBox> {
    let on = |value| if value { "on" } else { "off" };
    let mut fields = form([
        ("preset_git_enabled", on(body.sync_presets)),
        ("approved_sources", on(body.approved_sources)),
        ("repo_url", body.repo_url.as_str()),
        ("repo_branch", body.repo_branch.as_str()),
        ("repo_profile", body.repo_profile.as_str()),
        ("github_push_user", body.github_user.as_str()),
        ("github_push_token", body.github_token.as_str()),
    ]);
    if body.github_token_clear {
        fields.extend(form([("github_push_token_clear", "1")]));
    }
    write(path, |db| {
        let (values, _) = match ansible_settings::git_settings(db, &fields)? {
            Ok(mutation) => mutation,
            Err(problem) => return Ok(refusal(problem)),
        };
        for (key, value) in values {
            onboarding::store(db, key, &value)?;
        }
        saved(db)
    })
}

fn save_module(path: &Path, body: &Module) -> Result<Reply, ErrorBox> {
    let mut fields = form([
        ("target_user", body.target_user.as_str()),
        ("ssh_pubkey", body.ssh_pubkey.as_str()),
        ("webhook_secret", body.webhook_secret.as_str()),
    ]);
    for (present, name, value) in [
        (body.enabled, "ansible_enabled", "on"),
        (body.webhook_enabled, "webhook_enabled", "on"),
        (body.webhook_secret_clear, "webhook_secret_clear", "1"),
    ] {
        if present {
            fields.extend(form([(name, value)]));
        }
    }
    if let Some(directory) = &body.playbooks_dir {
        fields.extend(form([("playbooks_dir", directory.as_str())]));
    }
    write(path, |db| {
        if !ansible_settings::module_available(db)? {
            return Ok(module_required());
        }
        let (values, _) = match ansible_settings::settings(db, &fields, true)? {
            Ok(mutation) => mutation,
            Err(problem) => return Ok(refusal(problem)),
        };
        for (key, value) in values {
            onboarding::store(db, key, &value)?;
        }
        saved(db)
    })
}

/// Le secret n’est rendu qu’ici : ensuite la console sait seulement qu’il est enregistré.
fn new_secret(path: &Path) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        if !ansible_settings::module_available(db)? {
            return Ok(module_required());
        }
        let mut fields = form([("webhook_action", "regen_secret")]);
        if setting(db, "ansible_repo_webhook_enabled")? == "on" {
            fields.extend(form([("webhook_enabled", "on")]));
        }
        let (values, secret) = match ansible_settings::settings(db, &fields, true)? {
            Ok(mutation) => mutation,
            Err(problem) => return Ok(refusal(problem)),
        };
        for (key, value) in values {
            onboarding::store(db, key, &value)?;
        }
        Ok(json_reply(
            StatusCode::CREATED,
            json!({ "secret": secret }),
        )?)
    })
}

fn approve(path: &Path, body: &Approval) -> Result<Reply, ErrorBox> {
    if !valid_playbook(&body.playbook) {
        return Ok(invalid("playbook", "Playbook invalide."));
    }
    write(path, |db| {
        if !ansible_settings::approve(db, &body.playbook, &body.digest)? {
            return Ok(refused(StatusCode::CONFLICT, CHANGED_SOURCES));
        }
        saved(db)
    })
}

fn approve_variables(path: &Path, digest: &str) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        if !ansible_settings::approve_variables(db, digest)? {
            return Ok(refused(StatusCode::CONFLICT, CHANGED_VARIABLES));
        }
        saved(db)
    })
}

fn vault(db: &Connection, password: &str) -> Result<Reply, ErrorBox> {
    if !ansible_settings::module_available(db)? {
        return Ok(module_required());
    }
    if !ansible_settings::valid_vault_password(password) {
        return Ok(invalid("password", "Mot de passe Vault invalide."));
    }
    Ok(match ansible_settings::save_vault(password.as_bytes()) {
        Ok(()) => json_reply(StatusCode::OK, json!({ "pending": true }))?,
        Err(_) => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "Déverrouillage Vault indisponible.",
        ),
    })
}

fn run(path: &Path, id: i64, command: &Command) -> Result<Reply, ErrorBox> {
    let action = match command {
        Command::Pull => device_ansible::Action::Pull,
        Command::Redeploy => device_ansible::Action::Redeploy,
        Command::Retry => device_ansible::Action::Retry,
    };
    Ok(match action.request(path, id)? {
        Outcome::Queued { job, action } => json_reply(
            StatusCode::ACCEPTED,
            json!({ "job_id": job.to_string(), "action_id": action.map(|action| action.to_string()) }),
        )?,
        Outcome::NotFound => not_found(),
        Outcome::Refused(message) => refused(StatusCode::CONFLICT, &sentence(message)),
    })
}

fn module_state(db: &Connection) -> Result<&'static str, ErrorBox> {
    if ansible_settings::module_available(db)? {
        return Ok("installed");
    }
    if !apt_updates::enabled() {
        return Ok("unavailable");
    }
    let state = apt_updates::State::read(db)?;
    Ok(if state.installing_module() {
        "installing"
    } else if state.phase.pending() {
        "busy"
    } else {
        "absent"
    })
}

fn view(db: &Connection) -> Result<Value, ErrorBox> {
    let (public_key, key_on_worker) = ansible_settings::ssh_keys(db)?;
    let workspace = ansible_settings::workdir_override();
    let workdir = workspace
        .as_deref()
        .map_or_else(|| DEFAULT_WORKDIR.into(), Path::to_string_lossy);
    // Quand le service impose son dossier, celui que lit le webhook ne se règle pas.
    let playbooks_dir = workspace
        .is_none()
        .then(|| ansible_settings::with_default(db, "ansible_playbooks_dir", DEFAULT_WORKDIR))
        .transpose()?;
    let (source, names) = match Choices::read(db)? {
        Choices::Local => ("local", Vec::new()),
        Choices::Pending => ("pending", Vec::new()),
        Choices::Profile(names) => ("profile", names),
    };
    let target = setting(db, "ansible_target_user")?;
    Ok(json!({
        "module": {
            "state": module_state(db)?,
            "enabled": setting(db, "ansible_enabled")? == "on",
            "target_user": if target == DEFAULT_TARGET_USER { "" } else { &target },
            "workdir": workdir,
            "playbooks_dir": playbooks_dir,
            "ssh_pubkey": public_key,
            "private_key_on_worker": key_on_worker,
            "playbooks": { "source": source, "names": names },
        },
        "webhook": {
            "enabled": setting(db, "ansible_repo_webhook_enabled")? == "on",
            "secret_saved": !setting(db, "ansible_repo_webhook_secret")?.is_empty(),
            "path": ansible_webhook::ROUTE,
        },
        "git": {
            "sync_presets": crate::worker::schedule::git_sync_enabled(db)?,
            "repo_url": setting(db, "ansible_repo_url")?,
            "repo_branch": ansible_settings::with_default(db, "ansible_repo_branch", "main")?,
            "repo_profile": setting(db, "ansible_repo_profile")?,
            "approved_sources": setting(db, "ansible_approved_sources")? == "on",
            "github_user": setting(db, "github_push_user")?,
            "token_saved": !setting(db, "github_push_token")?.is_empty(),
        },
        "approval": approval(db)?,
        "vault_pending": ansible_settings::vault_pending(),
    }))
}

pub(super) fn approval_required(db: &Connection) -> Result<bool, ErrorBox> {
    Ok(setting(db, "ansible_approved_sources")? == "on")
}

/// Seul le bilan sort des réglages réservés aux administrateurs.
fn variable_status(db: &Connection) -> Result<Value, ErrorBox> {
    if !approval_required(db)? {
        return Ok(Value::Null);
    }
    let (mut approved, mut pending, mut blocked) = (0, 0, 0);
    for entry in ansible_settings::reviewed_variables(db)? {
        if entry.approved {
            approved += 1;
        } else if entry.approvable {
            pending += 1;
        } else {
            blocked += 1;
        }
    }
    Ok(json!({ "approved": approved, "pending": pending, "blocked": blocked }))
}

/// Les variables se relisent même sans candidat Git.
fn approval(db: &Connection) -> Result<Value, ErrorBox> {
    if !approval_required(db)? {
        return Ok(Value::Null);
    }
    Ok(json!({ "candidate": candidate(db)?, "variables": variables(db)? }))
}

fn variables(db: &Connection) -> Result<Vec<Value>, ErrorBox> {
    Ok(ansible_settings::reviewed_variables(db)?
        .into_iter()
        .map(|entry| {
            json!({
                "playbook": entry.role,
                "used_by": entry.used_by,
                "text": entry.text,
                "digest": entry.digest,
                "approvable": entry.approvable,
                "approved": entry.approved,
            })
        })
        .collect())
}

/// Nul tant que le profil Git n’est pas vérifié.
fn candidate(db: &Connection) -> Result<Value, ErrorBox> {
    let Some(candidate) = approved_sources::candidate(db)? else {
        return Ok(Value::Null);
    };
    let (Some(playbooks), Some(files)) = (
        candidate["playbooks"].as_object(),
        candidate["files"].as_object(),
    ) else {
        return Ok(Value::Null);
    };
    let listed: Vec<_> = files
        .iter()
        .map(|(path, entry)| {
            json!({ "path": path, "sha256": entry["sha256"].as_str().unwrap_or_default() })
        })
        .collect();
    let mut roles = Vec::new();
    for role in playbooks.keys().filter(|role| valid_playbook(role)) {
        let Some(receipt) = approved_sources::receipt(&candidate, role) else {
            continue;
        };
        let previous = setting(db, &format!("ansible_approved_source:{role}"))?;
        let approved = previous == receipt;
        roles.push(json!({
            "name": role,
            "digest": approved_sources::fingerprint(&receipt),
            "approved": approved,
            "changes": (!approved).then(|| changes(&previous, files)).flatten(),
        }));
    }
    Ok(json!({
        "revision": candidate["revision"].as_str().unwrap_or_default(),
        "files": listed,
        "playbooks": roles,
    }))
}

/// Ce qui diffère des fichiers approuvés la dernière fois ; rien à comparer la première fois.
fn changes(previous: &str, files: &Map<String, Value>) -> Option<Value> {
    let previous: Value = serde_json::from_str(previous).ok()?;
    let old = previous["files"].as_object()?;
    let added: Vec<_> = files
        .keys()
        .filter(|path| !old.contains_key(*path))
        .collect();
    let removed: Vec<_> = old
        .keys()
        .filter(|path| !files.contains_key(*path))
        .collect();
    let modified: Vec<_> = files
        .iter()
        .filter(|(path, entry)| {
            old.get(*path)
                .is_some_and(|before| before["sha256"] != entry["sha256"])
        })
        .map(|(path, _)| path)
        .collect();
    Some(json!({ "added": added, "modified": modified, "removed": removed }))
}
