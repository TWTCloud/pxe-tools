// SPDX-License-Identifier: LGPL-3.0-only

//! Les modèles d’installation pour la nouvelle console : liste, copie et retrait. La création et la
//! modification restent aux pages HTML, qui portent les réglages de chaque famille.

#[cfg(test)]
mod tests;

use super::{
    device_actions::read, devices::device_id, error, method_not_allowed, not_found,
};
use crate::{
    deployment_model,
    web::{
        access::{Account, Permission},
        jobs::json_reply,
        presets as pages, ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Named {
    name: String,
}

pub(in crate::web) enum Route {
    List,
    Duplicate(i64, Option<Named>),
    Delete(i64),
}

impl Route {
    /// `None` : l’adresse n’est pas celle d’un modèle.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let preset = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let (expected, route) = match segments[..] {
            ["presets"] => (Method::GET, Self::List),
            ["presets", id, "duplicate"] => (
                Method::POST,
                Self::Duplicate(preset(id)?, read(body.unwrap_or(&Value::Null))),
            ),
            ["presets", id] => (Method::DELETE, Self::Delete(preset(id)?)),
            _ => return Ok(None),
        };
        if *method == expected || (expected == Method::GET && *method == Method::HEAD) {
            Ok(Some(route))
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::List => Permission::PresetsRead,
            _ => Permission::PresetsEdit,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::List => list(db, account.allows(Permission::PresetsEdit)),
            Self::Duplicate(id, Some(body)) => duplicate(path, *id, body.name.trim()),
            Self::Duplicate(_, None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
            Self::Delete(id) => delete(path, *id),
        }
    }
}

fn list(db: &Connection, editable: bool) -> Result<Reply, ErrorBox> {
    let repository = pages::repository_configured(db)?;
    let mut statement = db.prepare(&format!(
        "SELECT id,name,COALESCE(description,''),distro,
                COALESCE(NULLIF(version_full,''),codename,''),variant,({}),
                (SELECT COUNT(*) FROM machines WHERE preset_id=presets.id),
                EXISTS(SELECT 1 FROM machines
                        WHERE preset_id=presets.id AND COALESCE(install_config_json,'')='')
           FROM presets ORDER BY name,id",
        pages::GUIDED
    ))?;
    let mut rows = statement.query([])?;
    let mut presets = Vec::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let family: String = row.get(3)?;
        let variant: String = row.get(5)?;
        let guided: bool = row.get(6)?;
        let method = match (family.as_str(), variant.as_str(), guided) {
            ("windows", deployment_model::VARIANT, _) => "winpe",
            (_, deployment_model::VARIANT, _) => "automatic",
            ("debian", "debian", true) => "debian_guided",
            ("debian", "debian", false) => "debian_advanced",
            _ => "legacy",
        };
        let actions = editable.then(|| -> rusqlite::Result<Value> {
            let used: bool = row.get(8)?;
            Ok(json!({
                "duplicate": variant != "proxmox-ve",
                "delete": {"allowed": !used, "reason": used.then_some("in_use")},
            }))
        });
        presets.push(json!({
            "id": id.to_string(),
            "name": row.get::<_, String>(1)?,
            "description": if editable { row.get::<_, String>(2)? } else { String::new() },
            "family": family,
            "version": row.get::<_, String>(4)?,
            "method": method,
            "devices": row.get::<_, i64>(7)?,
            "git_conflict": repository && pages::git_conflict(db, id)?.is_some_and(|(_, job)| job.is_some()),
            "actions": actions.transpose()?,
        }));
    }
    json_reply(StatusCode::OK, json!({"presets": presets}))
}

fn duplicate(path: &Path, id: i64, name: &str) -> Result<Reply, ErrorBox> {
    let refusal = |status, code, message| Ok(error(status, code, message, Some("name")));
    if !pages::valid_profile_name(name) {
        return refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_name",
            "Indiquez un nom de modèle de 100 caractères au plus.",
        );
    }
    match pages::copy(path, id, name)? {
        pages::Duplicated::Created(copied) => {
            json_reply(StatusCode::CREATED, json!({"id": copied.to_string()}))
        }
        pages::Duplicated::NotFound => Ok(not_found()),
        pages::Duplicated::NameTaken => refusal(
            StatusCode::CONFLICT,
            "name_taken",
            "Ce nom de modèle est déjà utilisé. Choisissez un autre nom.",
        ),
    }
}

fn delete(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    match pages::delete(path, id)? {
        pages::Removal::Removed => json_reply(StatusCode::OK, json!({})),
        pages::Removal::NotFound => Ok(not_found()),
        pages::Removal::InUse => Ok(error(
            StatusCode::CONFLICT,
            "in_use",
            "Ce modèle est encore utilisé par une fiche avec une configuration historique.",
            None,
        )),
    }
}
