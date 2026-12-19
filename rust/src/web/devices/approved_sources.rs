// SPDX-License-Identifier: LGPL-3.0-only

use crate::setting;
use rusqlite::{params, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::ErrorBox;

pub(in crate::web) fn candidate(db: &rusqlite::Connection) -> Result<Option<Value>, ErrorBox> {
    let candidate: Value = serde_json::from_str(&setting(db, "ansible_approved_candidate")?)
        .unwrap_or_default();
    let scope: Vec<_> = ["ansible_repo_url", "ansible_repo_branch", "ansible_repo_profile", "ansible_playbooks_dir"]
        .iter().map(|key| setting(db, key)).collect::<rusqlite::Result<_>>()?;
    let now = crate::now();
    if setting(db, "ansible_approved_sources")? != "on"
        || scope[0].is_empty() || scope[2].is_empty()
        || candidate["profile_fingerprint"] != fingerprint(&scope.join("\0"))
        || !candidate["checked_at"].as_i64().is_some_and(|time| (now - 180..=now + 30).contains(&time))
    {
        return Ok(None);
    }
    Ok(Some(candidate))
}

pub(in crate::web) fn receipt(candidate: &Value, role: &str) -> Option<String> {
    let playbook = candidate["playbooks"].get(role)?.as_str()?;
    Some(serde_json::json!({
        "schema_version": 1, "role": role, "revisions": {"Config": candidate["revision"]},
        "playbook": playbook, "files": candidate["files"],
    }).to_string())
}

/// A receipt is approved by the operator who administers the provisioning
/// settings. Bind its exact bytes to the installation action in the same tx.
pub(super) fn selected(tx: &Transaction<'_>, plan: &Value) -> Result<Option<String>, ErrorBox> {
    let Some(role) = plan["ansible_role"]
        .as_str()
        .filter(|role| !role.is_empty())
    else {
        return Ok(None);
    };
    if setting(tx, "ansible_approved_sources")? != "on" {
        return Ok(None);
    }
    let raw = setting(tx, &format!("ansible_approved_source:{role}"))?;
    let current = candidate(tx)?.and_then(|current| receipt(&current, role));
    if raw.is_empty() || raw.len() > 2 * 1024 * 1024 || current.as_deref() != Some(&raw) {
        return Err("Reçu des sources Ansible absent ou trop volumineux.".into());
    }
    let receipt: Value = serde_json::from_str(&raw)?;
    let revisions = receipt["revisions"].as_object();
    let valid_revision = |value: &Value| {
        value.as_str().is_some_and(|sha| {
            matches!(sha.len(), 40 | 64)
                && sha
                    .bytes()
                    .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
        })
    };
    let files = receipt["files"].as_object();
    let valid_files = files.is_some_and(|files| {
        (1..=256).contains(&files.len())
            && files.iter().all(|(path, entry)| {
                let valid_path = path.len() <= 250
                    && path.split('/').all(|part| {
                        part.as_bytes().first().is_some_and(|ch| {
                            ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_')
                        }) && part.bytes().all(|ch| {
                            ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.')
                        })
                    })
                    && path
                        .match_indices('/')
                        .all(|(index, _)| !files.contains_key(&path[..index]));
                valid_path
                    && entry.as_object().is_some_and(|fields| fields.len() == 2)
                    && entry["content"]
                        .as_str()
                        .is_some_and(|content| entry["sha256"] == fingerprint(content))
            })
    });
    let playbook = receipt["playbook"].as_str();
    if receipt["schema_version"] != 1
        || receipt["role"] != role
        || !revisions.is_some_and(|refs| {
            refs.contains_key("Config")
                && refs.iter().all(|(source, value)| {
                    matches!(source.as_str(), "Config" | "Infra") && valid_revision(value)
                })
        })
        || !valid_files
        || !playbook.is_some_and(|path| {
            (path.ends_with(".yml") || path.ends_with(".yaml"))
                && files.is_some_and(|files| files.contains_key(path))
        })
    {
        return Err("Reçu des sources Ansible invalide.".into());
    }
    Ok(Some(raw))
}

pub(in crate::web) fn fingerprint(raw: &str) -> String {
    Sha256::digest(raw.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn bind(
    tx: &Transaction<'_>,
    action: i64,
    machine: i64,
    plan: &mut Value,
) -> Result<(), ErrorBox> {
    let Some(raw) = selected(tx, plan)? else {
        return Ok(());
    };
    Ok(attach(tx, action, machine, &raw, plan)?)
}

/// Binds a receipt already approved while the operator scheduled the action.
pub(super) fn attach(
    tx: &Transaction<'_>,
    action: i64,
    machine: i64,
    raw: &str,
    plan: &mut Value,
) -> rusqlite::Result<()> {
    let digest = fingerprint(raw);
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ansible_action_sources (
           action_id INTEGER PRIMARY KEY REFERENCES actions(id) ON DELETE CASCADE,
           machine_id INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
           receipt TEXT NOT NULL, digest TEXT NOT NULL
         )",
    )?;
    tx.execute(
        "INSERT INTO ansible_action_sources(action_id,machine_id,receipt,digest) VALUES (?1,?2,?3,?4)",
        params![action, machine, raw, digest],
    )?;
    plan["_approved_ansible_source"] = Value::String(digest);
    Ok(())
}
