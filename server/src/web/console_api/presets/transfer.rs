// SPDX-License-Identifier: AGPL-3.0-only

//! L’import et l’export d’un modèle en JSON. Le fichier exporté ne porte ni empreinte ni mot de
//! passe chiffré : importer sous le même nom garde ceux du serveur.

use super::{refused, writable};
use crate::{
    preseed,
    web::{
        devices::Refusal,
        jobs::json_reply,
        presets as pages, ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Upload {
    preset: Map<String, Value>,
    /// Le mot de passe du compte installé, quand le fichier n’en porte pas d’empreinte.
    password: Option<String>,
}

struct Existing {
    family: String,
    variant: String,
    hash: String,
    cipher: String,
    role: Option<String>,
    vars: Option<String>,
    advanced: String,
    reference: Option<i64>,
}

fn existing(db: &Connection, name: &str) -> rusqlite::Result<Option<Existing>> {
    db.query_row(
        "SELECT distro,variant,COALESCE(admin_user_pwhash,''),COALESCE(admin_user_password_cipher,''),
                ansible_role,ansible_extra_vars,COALESCE(advanced_config_json,''),based_on_machine_id
           FROM presets WHERE name=?1",
        [name],
        |row| {
            Ok(Existing {
                family: row.get(0)?,
                variant: row.get(1)?,
                hash: row.get(2)?,
                cipher: row.get(3)?,
                role: row.get(4)?,
                vars: row.get(5)?,
                advanced: row.get(6)?,
                reference: row.get(7)?,
            })
        },
    )
    .optional()
}

fn text<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload[key].as_str().unwrap_or_default().trim()
}

/// Un proxy peut porter ses identifiants dans son adresse.
fn without_credentials(proxy: &str) -> String {
    match proxy.rsplit_once('@') {
        None => proxy.to_owned(),
        Some((head, host)) => match head.split_once("://") {
            Some((scheme, _)) => format!("{scheme}://{host}"),
            None => host.to_owned(),
        },
    }
}

fn proxy(advanced: &str) -> Option<String> {
    let advanced: Value = serde_json::from_str(advanced).ok()?;
    advanced["mirror"]["proxy"].as_str().map(str::to_owned)
}

fn replace_proxy(advanced: &str, change: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut advanced: Value = serde_json::from_str(advanced).ok()?;
    let slot = advanced.pointer_mut("/mirror/proxy")?;
    *slot = change(slot.as_str()?)?.into();
    Some(advanced.to_string())
}

/// Retire du modèle complet tout ce qui ne doit pas quitter le serveur.
fn strip(payload: &mut Value, ansible: bool) {
    let Some(model) = payload.as_object_mut() else {
        return;
    };
    for key in ["admin_user_pwhash", "admin_user_password_cipher", "based_on_machine_id"] {
        model.remove(key);
    }
    if !ansible {
        model.remove("ansible_role");
        model.remove("ansible_extra_vars");
    }
    if let Some(Value::String(advanced)) = model.get_mut("advanced_config_json") {
        if let Some(clean) = replace_proxy(advanced, |proxy| Some(without_credentials(proxy))) {
            *advanced = clean;
        }
    }
    if let Some(slot) = payload.pointer_mut("/advanced/mirror/proxy") {
        if let Some(clean) = slot.as_str().map(without_credentials) {
            *slot = clean.into();
        }
    }
}

pub(in crate::web) fn export(db: &Connection, id: i64, ansible: bool) -> Result<Reply, ErrorBox> {
    let Some(mut payload) = pages::snapshot(db, id)? else {
        return Ok(super::not_found());
    };
    strip(&mut payload, ansible);
    json_reply(StatusCode::OK, payload)
}

pub(super) fn import(path: &Path, upload: &Upload, ansible: bool) -> Result<Reply, ErrorBox> {
    let mut payload = Value::Object(upload.preset.clone());
    if payload.to_string().len() > crate::preset_import::LIMIT {
        return Ok(refused(Refusal {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            code: "body_too_large",
            ..Refusal::invalid("preset", "Modèle JSON trop volumineux.")
        }));
    }
    let name = text(&payload, "name").to_owned();
    let family = text(&payload, "distro").to_owned();
    let password = upload.password.as_deref().filter(|password| !password.is_empty());
    if !matches!(family.as_str(), "windows" | "proxmox" | "proxmox-backup")
        && !preseed::technical_account(text(&payload, "admin_user_login"))
    {
        return Ok(refused(Refusal::invalid(
            "preset",
            "Le nom de compte du fichier ne convient pas. Le compte root est refusé.",
        )));
    }
    if let Some(password) = password {
        if family == "windows" {
            return Ok(refused(Refusal::invalid("password", "Un modèle Windows ne porte ni compte ni mot de passe.")));
        }
        if !pages::valid_password(password) {
            return Ok(refused(Refusal::invalid("password", "Le mot de passe doit compter entre 12 et 128 caractères.")));
        }
    }

    let mut target = writable(path)?;
    let tx = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let replaced = existing(&tx, &name)?.is_some();
    let id = match store(&tx, &mut payload, password, ansible)? {
        Ok(id) => id,
        Err(refusal) => return Ok(refused(refusal)),
    };
    tx.commit()?;
    json_reply(
        StatusCode::CREATED,
        json!({"id": id.to_string(), "replaced": replaced}),
    )
}

/// Enregistre le modèle du fichier. Ce que l’export retire reste celui du modèle en place.
pub(in crate::web) fn store(
    tx: &Connection,
    payload: &mut Value,
    password: Option<&str>,
    ansible: bool,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let family = text(payload, "distro").to_owned();
    let variant = payload["variant"].as_str().unwrap_or("debian").to_owned();
    let previous = existing(tx, text(payload, "name"))?;
    let same = previous
        .as_ref()
        .filter(|previous| previous.family == family && previous.variant == variant);

    let carried = text(payload, "admin_user_pwhash").to_owned();
    if let Some(password) = password {
        payload["admin_user_pwhash"] = preseed::hash_installation_password(password)?.into();
        payload["admin_user_password_cipher"] = match same {
            Some(previous) if !previous.cipher.is_empty() => {
                crate::instance_secrets::seal(password.as_bytes())?.into()
            }
            _ => Value::Null,
        };
    } else if let Some(previous) = same {
        if carried.is_empty() && !previous.hash.is_empty() {
            payload["admin_user_pwhash"] = previous.hash.clone().into();
        }
        // Le mot de passe chiffré ne vaut que pour l’empreinte dont il est la source.
        if text(payload, "admin_user_pwhash") == previous.hash && !previous.cipher.is_empty() {
            payload["admin_user_password_cipher"] = previous.cipher.clone().into();
        }
    }
    if payload.get("based_on_machine_id").is_none() {
        if let Some(reference) = same.and_then(|previous| previous.reference) {
            payload["based_on_machine_id"] = reference.into();
        }
    }
    if let Some(known) = same.and_then(|previous| proxy(&previous.advanced)) {
        // Un aller-retour export puis import ne doit pas perdre les identifiants du proxy.
        if let Some(Value::String(advanced)) = payload.get_mut("advanced_config_json") {
            let restored = replace_proxy(advanced, |incoming| {
                (incoming == without_credentials(&known)).then(|| known.clone())
            });
            if let Some(restored) = restored {
                *advanced = restored;
            }
        }
    }
    // Sans le droit Ansible, ou quand le fichier n’en dit rien, le playbook en place reste.
    let silent = payload.get("ansible_role").is_none() && payload.get("ansible_extra_vars").is_none();
    let kept = same
        .filter(|_| !ansible || silent)
        .map(|previous| (previous.role.clone(), previous.vars.clone()));

    let id = match pages::ingest_in(tx, payload, ansible)? {
        Ok(id) => id,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if let Some((role, vars)) = kept {
        tx.execute(
            "UPDATE presets SET ansible_role=?2,ansible_extra_vars=?3 WHERE id=?1",
            params![id, role, vars],
        )?;
    }
    Ok(Ok(id))
}
