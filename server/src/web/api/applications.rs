// SPDX-License-Identifier: AGPL-3.0-only

use super::{created, error, paged, refused, unique_key, write, Call, ErrorBox, Refusal, Reply};
use crate::{
    applications::{self, Target},
    instance_secrets, setting,
    web::{access::Bearer, console_api, jobs::json_reply},
};
use hyper::{header, StatusCode};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

const INSTALLS: &str = "application-installs";
#[cfg(not(test))]
const CATALOGUE: &str = applications::ROOT;
#[cfg(test)]
const CATALOGUE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../modules/applications");

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Update,
    Backup,
    Reset,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Backup => "backup",
            Self::Reset => "reset-access",
        }
    }

    fn trace(self) -> &'static str {
        match self {
            Self::Update => "api.application_update",
            Self::Backup => "api.application_backup",
            Self::Reset => "api.application_reset_access",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Install {
    device_id: Option<i64>,
    remote_host_id: Option<i64>,
    application: String,
    version: Option<String>,
    settings: Map<String, Value>,
    facade: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    version: Option<String>,
}

pub(super) fn list(page: u32) -> Result<Reply, ErrorBox> {
    let items = applications::catalogue(Path::new(CATALOGUE))?
        .into_iter()
        .map(|app| {
            json!({"id":app["id"], "name":app["name"], "version":app["version"],
                   "previous_version":app["previous_version"], "recommended":app["recommended"],
                   "fields":app["fields"]})
        })
        .collect();
    paged(items, page)
}

pub(super) fn show(db: &Connection, id: i64) -> Result<Reply, ErrorBox> {
    let Some(item) = applications::get(db, id)? else {
        return error(StatusCode::NOT_FOUND, "application_install_not_found");
    };
    json_reply(
        StatusCode::OK,
        json!({
            "id": id, "device_id": item["machine_id"], "deployment_id": item["machine_action_id"],
            "remote_host_id": item["remote_host_id"], "application": item["application"],
            "address": item["address"], "version": item["version"], "operation": item["operation"],
            "status": item["status"], "step": item["step"], "step_status": item["step_status"],
            "reason": item["reason"], "last_backup": item["last_backup"],
            "initial_access_available": item["initial_access_available"],
            "created_at": item["created_at"], "started_at": item["started_at"],
            "updated_at": item["updated_at"], "ended_at": item["ended_at"],
        }),
    )
}

fn conflict(code: &str, message: &str) -> Reply {
    console_api::error(StatusCode::CONFLICT, code, message, None)
}

fn body(call: &Call) -> Result<Value, Refusal> {
    match serde_json::from_slice::<Value>(&call.body) {
        Ok(value) if value.is_object() => Ok(value),
        Ok(_) => Err(Refusal::invalid("", "Envoyez un objet JSON.")),
        Err(_) => Err(Refusal {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_json",
            ..Refusal::invalid("", "Le contenu envoyé est illisible.")
        }),
    }
}

fn installed_device(tx: &Connection, id: i64) -> rusqlite::Result<Option<i64>> {
    tx.query_row(
        "SELECT a.id FROM actions a WHERE a.id=(
           SELECT max(id) FROM actions WHERE machine_id=?1
           AND type IN ('install_only','reinstall') AND status<>'cancelled')
         AND a.status='success' AND EXISTS (
           SELECT 1 FROM installations i WHERE i.id=(
             SELECT max(id) FROM installations WHERE machine_id=?1 AND action_id=a.id)
           AND i.install_status='success' AND i.ansible_status IN ('success','no_role'))",
        [id],
        |row| row.get(0),
    )
    .optional()
}

fn target(tx: &Connection, request: &Install) -> Result<Result<Target, Reply>, ErrorBox> {
    Ok(match (request.device_id, request.remote_host_id) {
        (Some(id), None) if id > 0 => {
            if let Some(action) = installed_device(tx, id)? {
                Ok(Target::Machine { id, action })
            } else if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM machines WHERE id=?1)",
                [id],
                |r| r.get(0),
            )? {
                Err(conflict(
                    "device_not_ready",
                    "Terminez l’installation du système et sa configuration Ansible.",
                ))
            } else {
                Err(error(StatusCode::NOT_FOUND, "device_not_found")?)
            }
        }
        (None, Some(id)) if id > 0 => {
            let ready = tx.query_row(
                "SELECT state='ready' AND fingerprint IS NOT NULL FROM remote_hosts WHERE id=?1",
                [id], |row| row.get(0),
            ).optional()?;
            match ready {
                Some(true) => Ok(Target::Remote(id)),
                Some(false) => Err(conflict(
                    "server_not_verified",
                    "Vérifiez d’abord l’identité du serveur distant.",
                )),
                None => Err(error(StatusCode::NOT_FOUND, "remote_host_not_found")?),
            }
        }
        _ => Err(super::unnamed(
            "Indiquez un seul identifiant positif, « device_id » ou « remote_host_id ».",
        )),
    })
}

pub(super) fn schedule(
    path: &Path,
    call: &Call,
    operation: Option<Operation>,
) -> Result<Reply, ErrorBox> {
    let key = match unique_key(call, "cette demande") {
        Ok(key) => key,
        Err(reply) => return Ok(reply),
    };
    let mut body = match body(call) {
        Ok(body) => body,
        Err(cause) => return Ok(refused(&cause)),
    };
    let invalid = || super::unnamed("Vérifiez les champs de la demande et leur type.");
    let mut install = None;
    let mut version = None;
    match operation {
        None => match serde_json::from_slice::<Install>(&call.body) {
            Ok(request) => install = Some(request),
            Err(_) => return Ok(invalid()),
        },
        Some(Operation::Update) => match serde_json::from_slice::<Update>(&call.body) {
            Ok(request) => version = request.version,
            Err(_) => return Ok(invalid()),
        },
        Some(_) if !body.as_object().expect("objet").is_empty() => return Ok(invalid()),
        Some(_) => (),
    }

    // Le corps canonique peut contenir des secrets. Seule son empreinte chiffrée est conservée.
    body.sort_all_objects();
    let fingerprint = Sha256::digest(serde_json::to_vec(&json!([
        call.route.path,
        call.id,
        body
    ]))?);
    write(path, call, |tx, bearer| {
        let owner = bearer.account.id.ok_or("API token without an account")?;
        let known: Option<(i64, i64, String)> = tx.query_row(
            "SELECT id,install_id,fingerprint FROM api_application_requests WHERE user_id=?1 AND request_key=?2",
            params![owner, key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        if let Some((request, id, known)) = known {
            if instance_secrets::open(&known)?.as_slice() != fingerprint.as_slice() {
                return Ok(Err(refused(&Refusal::reused_key())));
            }
            if operation == Some(Operation::Reset) {
                return reset_result(tx, bearer, id, request).map(Ok);
            }
            let mut reply = created(INSTALLS, StatusCode::OK, id)?;
            reply.headers_mut().insert(
                "idempotency-replayed",
                header::HeaderValue::from_static("true"),
            );
            return Ok(Ok(reply));
        }

        if setting(tx, "ansible_enabled")? != "on" {
            return Ok(Err(conflict(
                "ansible_disabled",
                "Activez le module Ansible avant de programmer une application.",
            )));
        }
        let id = if let Some(install) = &install {
            let target = match target(tx, install)? {
                Ok(target) => target,
                Err(reply) => return Ok(Err(reply)),
            };
            let request = applications::Request {
                target,
                application: &install.application,
                version: install.version.as_deref(),
                settings: &install.settings,
                facade: &install.facade,
            };
            match applications::enqueue(tx, Path::new(CATALOGUE), &request) {
                Ok(id) => id,
                Err(cause) => {
                    if let Some(applications::Invalid(field, message)) = cause.downcast_ref() {
                        return Ok(Err(refused(&Refusal::invalid(field, *message))));
                    }
                    if cause
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
                    {
                        return Ok(Err(conflict(
                            "application_exists",
                            "Cette application est déjà programmée pour cette cible.",
                        )));
                    }
                    return Err(cause);
                }
            }
        } else {
            call.id
        };
        let request = tx
            .query_row(
                "INSERT INTO api_application_requests(user_id,request_key,fingerprint,install_id)
             SELECT ?1,?2,?3,id FROM application_installs WHERE id=?4 RETURNING id",
                params![owner, key, instance_secrets::seal(&fingerprint)?, id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let Some(request) = request else {
            return error(StatusCode::NOT_FOUND, "application_install_not_found").map(Err);
        };
        if let Some(operation) = operation {
            let name = operation.name();
            if operation == Operation::Update {
                let application: String = tx.query_row(
                    "SELECT application FROM application_installs WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )?;
                let catalogue = applications::catalogue(Path::new(CATALOGUE))?;
                let selected = catalogue
                    .iter()
                    .find(|app| app["id"] == application)
                    .and_then(|app| {
                        let version = version.as_deref().or_else(|| app["version"].as_str())?;
                        app["images"]["web"]
                            .get(version)
                            .map(|_| version.to_owned())
                    });
                let Some(selected) = selected else {
                    return Ok(Err(refused(&Refusal::invalid(
                        "version",
                        "Choisissez une version du catalogue.",
                    ))));
                };
                version = Some(selected);
            }
            if tx.execute(
                "UPDATE application_installs SET operation=?2,operation_id=?3,update_version=?4,
                 status='pending',reason=NULL,step=NULL,step_status=NULL,started_at=NULL,ended_at=NULL,
                 updated_at=CURRENT_TIMESTAMP,
                 access_cipher=CASE WHEN ?2<>'reset-access' THEN access_cipher END,
                 access_expires_at=CASE WHEN ?2<>'reset-access' THEN access_expires_at END,
                 access_request_id=CASE WHEN ?2<>'reset-access' THEN access_request_id END
                 WHERE id=?1 AND address IS NOT NULL AND status NOT IN ('pending','running')",
                params![id, name, request, version],
            )? != 1 {
                return Ok(Err(conflict("application_not_ready", "Attendez la fin de l’installation ou de l’opération en cours.")));
            }
        }
        bearer.record(
            tx,
            operation.map_or("api.application_install", Operation::trace),
            &format!("application installée n° {id}"),
        )?;
        created(
            INSTALLS,
            if operation.is_none() {
                StatusCode::CREATED
            } else {
                StatusCode::ACCEPTED
            },
            id,
        )
        .map(Ok)
    })
}

fn access_reply(
    tx: &Transaction<'_>,
    bearer: &Bearer,
    id: i64,
    request: Option<i64>,
) -> Result<Option<Reply>, ErrorBox> {
    let Some(access) = applications::take_access(tx, id, request)? else {
        return Ok(None);
    };
    let operation = if request.is_some() {
        "api.application_reset_access_read"
    } else {
        "api.application_initial_access"
    };
    bearer.record(tx, operation, &format!("application installée n° {id}"))?;
    let mut reply = json_reply(
        StatusCode::OK,
        json!({"login":access.login,"password":&*access.password}),
    )?;
    reply.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(Some(reply))
}

fn unavailable() -> Reply {
    conflict(
        "access_unavailable",
        "Cet accès n’est plus disponible ou l’opération n’a pas abouti.",
    )
}

fn reset_result(
    tx: &Transaction<'_>,
    bearer: &Bearer,
    id: i64,
    request: i64,
) -> Result<Reply, ErrorBox> {
    if let Some(reply) = access_reply(tx, bearer, id, Some(request))? {
        return Ok(reply);
    }
    let pending = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM application_installs
         WHERE id=?1 AND operation_id=?2 AND status IN ('pending','running'))",
        params![id, request],
        |row| row.get(0),
    )?;
    if pending {
        created(INSTALLS, StatusCode::ACCEPTED, id)
    } else {
        Ok(unavailable())
    }
}

pub(super) fn initial_access(path: &Path, call: &Call) -> Result<Reply, ErrorBox> {
    match body(call) {
        Ok(body) if body.as_object().expect("objet").is_empty() => (),
        Ok(_) => return Ok(super::unnamed("Envoyez un objet JSON vide.")),
        Err(cause) => return Ok(refused(&cause)),
    }
    write(path, call, |tx, bearer| {
        let id = call.id;
        if let Some(reply) = access_reply(tx, bearer, id, None)? {
            return Ok(Ok(reply));
        }
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM application_installs WHERE id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )? {
            return error(StatusCode::NOT_FOUND, "application_install_not_found").map(Err);
        }
        Ok(Err(unavailable()))
    })
}
