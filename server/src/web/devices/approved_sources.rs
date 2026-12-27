// SPDX-License-Identifier: LGPL-3.0-only

use crate::setting;
use rusqlite::{params, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

use super::ErrorBox;

pub(in crate::web) const VARIABLES_REFUSED: &str = "Variables Ansible non approuvées. Enregistrez-les dans un modèle, puis faites-les approuver par un administrateur dans les réglages Ansible.";

/// The setting that records an administrator's approval of a role's extra variables.
/// The worker reads the same one before every run.
pub(in crate::web) fn variables_key(role: &str, variables: &str) -> String {
    format!("ansible_approved_variables:{}", fingerprint(&format!("{role}\0{variables}")))
}

/// Extra variables reach Ansible next to the approved files and can change what runs:
/// while sources need an approval, their exact text needs one too.
pub(in crate::web) fn variables_approved(db: &rusqlite::Connection, plan: &Value) -> rusqlite::Result<bool> {
    let Some(role) = plan["ansible_role"].as_str().filter(|role| !role.is_empty()) else {
        return Ok(true);
    };
    if setting(db, "ansible_approved_sources")? != "on" {
        return Ok(true);
    }
    let variables = match &plan["ansible_extra_vars"] {
        Value::Null => return Ok(true),
        Value::String(text) => text.trim(),
        _ => return Ok(false),
    };
    Ok(variables.is_empty() || setting(db, &variables_key(role, variables))? == variables)
}

// Ansible builds its own types from these keys instead of reading the text.
fn plain_json(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().all(|(key, value)| !key.starts_with("__ansible") && plain_json(value)),
        Value::Array(items) => items.iter().all(plain_json),
        _ => true,
    }
}

/// Variables that a model or a device would hand to a playbook, with who carries them.
pub(in crate::web) struct Variables {
    pub(in crate::web) role: String,
    pub(in crate::web) text: String,
    pub(in crate::web) used_by: Vec<String>,
}

impl Variables {
    pub(in crate::web) fn digest(&self) -> String {
        fingerprint(&format!("{}\0{}", self.role, self.text))
    }

    /// What an administrator can read and approve: a plain JSON object. `@file`, `key=value`
    /// or a `__ansible*` key would load, or mean, more than the text shows.
    pub(in crate::web) fn object(&self) -> Option<Value> {
        serde_json::from_str::<Value>(&self.text)
            .ok()
            .filter(|value| value.is_object() && plain_json(value))
    }
}

pub(in crate::web) fn variables_in_use(db: &rusqlite::Connection) -> rusqlite::Result<Vec<Variables>> {
    let mut found = BTreeMap::<(String, String), Vec<String>>::new();
    for (kind, query) in [
        ("modèle", "SELECT name,ansible_role,ansible_extra_vars FROM presets"),
        ("appareil", "SELECT COALESCE(NULLIF(hostname,''),mac),
                CASE WHEN json_type(install_config_json,'$.ansible_role')='text' THEN json_extract(install_config_json,'$.ansible_role') END,
                CASE WHEN json_type(install_config_json,'$.ansible_extra_vars')='text' THEN json_extract(install_config_json,'$.ansible_extra_vars') END
            FROM machines WHERE json_valid(install_config_json)"),
        ("serveur distant", "SELECT name,playbook,variables FROM remote_hosts"),
    ] {
        let mut statement = db.prepare(query)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let role = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            let text = row.get::<_, Option<String>>(2)?.unwrap_or_default();
            let text = text.trim();
            if !text.is_empty() && crate::web::presets::valid_playbook(&role) {
                found.entry((role, text.to_owned())).or_default().push(format!("{kind} {name}"));
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|((role, text), used_by)| Variables { role, text, used_by })
        .collect())
}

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
pub(in crate::web) fn selected(tx: &Transaction<'_>, plan: &Value) -> Result<Option<String>, ErrorBox> {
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
    if !variables_approved(tx, plan)? {
        return Err(VARIABLES_REFUSED.into());
    }
    Ok(Some(raw))
}

/// Vrai si cette installation porte des sources approuvées à sa programmation. Une relance les
/// rejoue ; le worker en vérifie le contenu.
pub(in crate::web) fn bound(db: &rusqlite::Connection, action: i64) -> rusqlite::Result<bool> {
    let known: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='ansible_action_sources')",
        [],
        |row| row.get(0),
    )?;
    Ok(known
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM ansible_action_sources WHERE action_id=?1)",
            [action],
            |row| row.get(0),
        )?)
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
