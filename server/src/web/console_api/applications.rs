// SPDX-License-Identifier: AGPL-3.0-only

use super::{device_actions::read, devices::device_id, error, not_found};
use crate::{
    applications::{self, Change, Target},
    connect, remote_hosts, setting,
    web::{
        access::{self, Account, Permission},
        devices::Refusal,
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::Path;

#[cfg(test)]
mod tests;

#[cfg(not(test))]
const CATALOGUE: &str = applications::ROOT;
#[cfg(test)]
const CATALOGUE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../modules/applications");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Selection {
    application: String,
    settings: Map<String, Value>,
    facade: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Command {
    confirm: Option<String>,
    version: Option<String>,
    kept: Option<bool>,
}

#[derive(Clone, Copy)]
pub(in crate::web) enum Host {
    Device(i64),
    Remote(i64),
}

impl Host {
    fn permission(self) -> Permission {
        match self {
            Self::Device(_) => Permission::DevicesRead,
            Self::Remote(_) => Permission::RemoteRead,
        }
    }

    fn target(self, db: &Connection) -> Result<Option<Target>, ErrorBox> {
        Ok(match self {
            Self::Device(id) => applications::installed_device(db, id)?
                .map(|action| Target::Machine { id, action }),
            Self::Remote(id) => db.query_row(
                "SELECT state='ready' AND fingerprint IS NOT NULL FROM remote_hosts WHERE id=?1",
                [id], |row| row.get::<_, bool>(0),
            ).optional()?.filter(|ready| *ready).map(|_| Target::Remote(id)),
        })
    }
}

pub(in crate::web) enum Route {
    Catalogue,
    Remotes,
    List(Host),
    Install(Host, Option<Selection>),
    Overview,
    Detail(i64),
    Command(i64, &'static str, Option<Command>),
}

impl Route {
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, StatusCode> {
        let reading = matches!(*method, Method::GET | Method::HEAD);
        let id = |raw| device_id(raw).ok_or(StatusCode::NOT_FOUND);
        let (expected, route) = match path.split('/').collect::<Vec<_>>().as_slice() {
            ["applications"] => (Method::GET, Self::Catalogue),
            ["remote-hosts"] => (Method::GET, Self::Remotes),
            [kind @ ("devices" | "remote-hosts"), raw, "applications"] => {
                let host = if *kind == "devices" {
                    Host::Device(id(raw)?)
                } else {
                    Host::Remote(id(raw)?)
                };
                if reading {
                    (Method::GET, Self::List(host))
                } else {
                    (Method::POST, Self::Install(host, body.and_then(read)))
                }
            }
            ["application-installs"] => (Method::GET, Self::Overview),
            ["application-installs", raw] => (Method::GET, Self::Detail(id(raw)?)),
            ["application-installs", raw, op] => {
                let op = match *op {
                    "update" => "update",
                    "rollback" => "rollback",
                    "recover" => "recover",
                    "keep" => "keep",
                    "backup" => "backup",
                    "reset-access" => "reset-access",
                    "access" => "access",
                    "restore" => "restore",
                    "remove" => "remove",
                    "retry" => "retry",
                    _ => return Err(StatusCode::NOT_FOUND),
                };
                (
                    Method::POST,
                    Self::Command(id(raw)?, op, body.and_then(read)),
                )
            }
            _ => return Ok(None),
        };
        if *method == expected || (expected == Method::GET && reading) {
            Ok(Some(route))
        } else {
            Err(StatusCode::METHOD_NOT_ALLOWED)
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::Catalogue | Self::List(_) | Self::Overview | Self::Detail(_) => {
                Permission::ApplicationsRead
            }
            Self::Remotes => Permission::RemoteRead,
            Self::Command(_, "access" | "reset-access", _) => Permission::ApplicationsAccess,
            _ => Permission::ApplicationsWrite,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::Catalogue => json_reply(StatusCode::OK, catalogue(db, CatalogueUse::Host)?),
            Self::Remotes => json_reply(
                StatusCode::OK,
                json!({"items":remote_hosts::list(db)?.into_iter().map(|host| {
                let item = host.describe();
                json!({"id":host.id, "name":host.name, "address":item["address"], "state":item["state"]})
            }).collect::<Vec<_>>()}),
            ),
            Self::List(host) => {
                if !account.allows(host.permission()) {
                    return Ok(access::denied());
                }
                let target = match *host {
                    Host::Device(id) => Target::Machine { id, action: 0 },
                    Host::Remote(id) => Target::Remote(id),
                };
                let mut items = applications::list(db, target)?;
                if let Host::Device(id) = *host {
                    let latest: Option<i64> = db.query_row(
                        "SELECT max(id) FROM actions WHERE machine_id=?1 AND type IN ('install_only','reinstall') AND status<>'cancelled'",
                        [id], |row| row.get(0),
                    )?;
                    items.retain(|item| item["machine_action_id"].as_i64() == latest);
                }
                let names = if items.is_empty() {
                    Value::Null
                } else {
                    catalogue(db, CatalogueUse::Host).unwrap_or_default()
                };
                for item in &mut items {
                    item["name"] = names["items"]
                        .as_array()
                        .and_then(|apps| apps.iter().find(|app| app["id"] == item["application"]))
                        .map_or_else(|| item["application"].clone(), |app| app["name"].clone());
                    conceal(item, account);
                }
                let unavailable = match host {
                    Host::Device(id) => applications::machine_unavailable(db, *id)?,
                    Host::Remote(_) => None,
                };
                let mut result = json!({"items":items, "ready":unavailable.is_none() && host.target(db)?.is_some()});
                if let Some(reason) = unavailable {
                    result["unavailable"] = json!(reason);
                }
                json_reply(StatusCode::OK, result)
            }
            Self::Overview => {
                let mut items = applications::overview(db, Path::new(CATALOGUE))?;
                items.retain(|item| {
                    host_of(item).is_ok_and(|host| account.allows(host.permission()))
                });
                for item in &mut items {
                    conceal(item, account);
                }
                json_reply(
                    StatusCode::OK,
                    json!({"items":items, "catalogue":applications::catalogue_status(db)?}),
                )
            }
            Self::Detail(id) => {
                let Some(mut item) = applications::detail(db, Path::new(CATALOGUE), *id)? else {
                    return Ok(not_found());
                };
                if !account.allows(host_of(&item)?.permission()) {
                    return Ok(access::denied());
                }
                item["ready"] = json!(current(db, *id, &item)?);
                conceal(&mut item, account);
                json_reply(StatusCode::OK, item)
            }
            Self::Install(host, Some(selection)) => {
                if !account.allows(host.permission()) {
                    return Ok(access::denied());
                }
                let mut db = writable(path)?;
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let Some(target) = host.target(&tx)? else {
                    return Ok(conflict("Vérifiez l’identité du serveur ou terminez l’installation du système et sa configuration Ansible."));
                };
                if let Some(refusal) = enqueue(&tx, target, selection, account)? {
                    return Ok(super::device_actions::refused(&refusal));
                }
                tx.commit()?;
                json_reply(StatusCode::ACCEPTED, json!({}))
            }
            Self::Command(id, operation, Some(command)) => {
                operate(path, account, *id, operation, command)
            }
            _ => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "Vérifiez les champs de la demande.",
                None,
            )),
        }
    }
}

pub(super) enum CatalogueUse {
    Host,
    Installer,
}

pub(super) fn catalogue(db: &Connection, usage: CatalogueUse) -> Result<Value, ErrorBox> {
    Ok(catalogue_at(
        db,
        Path::new(CATALOGUE),
        setting(db, "ansible_enabled")? == "on",
        crate::apt_updates::module_installed(),
        usage,
    ))
}

fn catalogue_at(
    db: &Connection,
    root: &Path,
    enabled: bool,
    module_installed: bool,
    usage: CatalogueUse,
) -> Value {
    let installer = matches!(usage, CatalogueUse::Installer);
    if installer && !enabled {
        return json!({"items":[]});
    }
    let items = match applications::catalogue(db, root) {
        Ok(items) if enabled => items,
        Ok(_) => return json!({"items":[]}),
        Err(_) => {
            let absent = !module_installed && matches!(root.try_exists(), Ok(false));
            if installer && absent {
                return json!({"items":[]});
            }
            let message = if absent {
                "Installez le module Ansible depuis les réglages de TWT Deploy."
            } else {
                "Mettez à jour le module Ansible ou, avec Docker, l’image de TWT Deploy."
            };
            return json!({"items":[], "unavailable":message});
        }
    };
    json!({"items":items.iter().map(|app| json!({
        "id":app["id"], "name":app["name"], "version":app["version"],
        "description":app["description"], "recommended":app["recommended"],
        "field_groups":app["field_groups"], "fields":app["fields"],
    })).collect::<Vec<_>>()})
}

fn writable(path: &Path) -> rusqlite::Result<Connection> {
    connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
}

pub(in crate::web) fn enqueue(
    tx: &Transaction<'_>,
    target: Target,
    selection: &Selection,
    account: &Account,
) -> Result<Option<Refusal>, ErrorBox> {
    if setting(tx, "ansible_enabled")? != "on" || !Path::new(CATALOGUE).try_exists()? {
        return Ok(Some(Refusal::conflict(
            "applications",
            "Activez Ansible et installez le module Applications.",
        )));
    }
    let request = applications::Request {
        target,
        application: &selection.application,
        version: None,
        settings: &selection.settings,
        facade: &selection.facade,
        actor: &account.recorded_name(),
    };
    match applications::enqueue(tx, Path::new(CATALOGUE), &request) {
        Ok(id) => access::record(tx, account, "application.install", &id.to_string())?,
        Err(cause) => {
            if let Some(applications::Invalid(field, message)) = cause.downcast_ref() {
                return Ok(Some(Refusal::invalid(*field, *message)));
            }
            if cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
            {
                return Ok(Some(Refusal::conflict(
                    "applications",
                    "Cette application est déjà programmée pour cette cible.",
                )));
            }
            return Err(cause);
        }
    }
    Ok(None)
}

fn host_of(item: &Value) -> Result<Host, ErrorBox> {
    if let Some(machine) = item["machine_id"].as_i64() {
        return Ok(Host::Device(machine));
    }
    Ok(Host::Remote(
        item["remote_host_id"]
            .as_i64()
            .ok_or("Missing application target")?,
    ))
}

/// The server is still the one this application was installed on.
fn current(db: &Connection, id: i64, item: &Value) -> Result<bool, ErrorBox> {
    Ok(match host_of(item)?.target(db)? {
        Some(Target::Machine { action, .. }) => item["machine_action_id"] == action,
        Some(Target::Remote(_)) => db.query_row(
            "SELECT r.fingerprint=a.remote_fingerprint FROM application_installs a
             JOIN remote_hosts r ON r.id=a.remote_host_id WHERE a.id=?1",
            [id],
            |row| row.get::<_, bool>(0),
        )?,
        None => false,
    })
}

fn conceal(item: &mut Value, account: &Account) {
    let Some(fields) = item.as_object_mut() else {
        return;
    };
    fields.remove("settings");
    fields.remove("facade");
    if !account.allows(Permission::ApplicationsAccess) {
        fields.remove("initial_access_available");
        fields.remove("console_reset_available");
        fields.remove("access_expires_at");
    }
}

fn unconfirmed() -> Reply {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_confirmation",
        "Saisissez le nom de l’application pour confirmer.",
        Some("confirm"),
    )
}

fn conflict(message: &str) -> Reply {
    error(StatusCode::CONFLICT, "application_not_ready", message, None)
}

fn operate(
    path: &Path,
    account: &Account,
    id: i64,
    operation: &str,
    command: &Command,
) -> Result<Reply, ErrorBox> {
    let mut db = writable(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(item) = applications::get(&tx, id)? else {
        return Ok(not_found());
    };
    let host = host_of(&item)?;
    if !account.allows(host.permission()) {
        return Ok(access::denied());
    }
    let application = item["application"].as_str().ok_or("Missing application")?;
    let target = format!("{application} n° {id}");
    if operation == "access" {
        let request = tx.query_row(
            "SELECT access_request_id FROM application_installs WHERE id=?1",
            [id],
            |row| row.get::<_, Option<i64>>(0),
        )?;
        if request.is_some_and(|key| key >= 0) {
            return Ok(conflict(
                "Cet accès se récupère par la demande de réinitialisation d’origine.",
            ));
        }
        let Some(access) = applications::take_access(&tx, id, request)? else {
            return Ok(conflict("Cet accès n’est plus disponible."));
        };
        access::record(&tx, account, "application.access", &target)?;
        let reply = json_reply(
            StatusCode::OK,
            json!({"login":access.login,"password":&*access.password}),
        )?;
        tx.commit()?;
        return Ok(reply);
    }
    let actor = account.recorded_name();
    if operation == "keep" {
        let Some(kept) = command.kept else {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "Vérifiez les champs de la demande.",
                None,
            ));
        };
        if !applications::keep(&tx, id, kept, &actor)? {
            return Ok(unavailable());
        }
        let trace = if kept {
            "application.keep_version"
        } else {
            "application.release_version"
        };
        access::record(&tx, account, trace, &target)?;
        tx.commit()?;
        return json_reply(StatusCode::OK, json!({}));
    }
    let root = Path::new(CATALOGUE);
    if !current(&tx, id, &item)?
        || setting(&tx, "ansible_enabled")? != "on"
        || !root.try_exists()?
    {
        return Ok(conflict(
            "La cible ou le module Applications est indisponible.",
        ));
    }
    let confirmed = command.confirm.as_deref() == Some(application);
    let previous;
    let next;
    let change = match operation {
        "retry" => None,
        "backup" => Some(Change::Backup),
        "reset-access" => Some(Change::ResetAccess),
        "recover" => Some(Change::Recover),
        "restore" | "remove" if !confirmed => return Ok(unconfirmed()),
        "restore" => Some(Change::RestoreLast),
        "remove" => Some(Change::Remove),
        "update" => {
            if item["kept"] == true {
                return Ok(conflict(
                    "Cette application reste sur sa version. Libérez-la avant de la mettre à jour.",
                ));
            }
            let version = item["version"].as_str().ok_or("Missing version")?;
            next =
                applications::available(&applications::bundle(&tx, root)?, application, version)?;
            let Some(version) = next.as_ref().and_then(|next| next["version"].as_str()) else {
                return Ok(conflict(
                    "Aucune version plus récente ne figure au catalogue.",
                ));
            };
            if command
                .version
                .as_deref()
                .is_some_and(|seen| seen != version)
            {
                return Ok(conflict(
                    "Le catalogue a changé. Relisez la nouvelle version avant de continuer.",
                ));
            }
            Some(Change::Update(version))
        }
        "rollback" => {
            previous = applications::previous_versions(&tx, id)?;
            let Some(chosen) = previous
                .iter()
                .find(|known| command.version.as_deref() == Some(known.version.as_str()))
            else {
                return Ok(conflict("Le retour à cette version n’est plus possible."));
            };
            let version = chosen.version.as_str();
            match chosen.backup.as_deref() {
                _ if chosen.keeps_data => Some(Change::Rollback(version)),
                Some(_) if !confirmed => return Ok(unconfirmed()),
                Some(backup) => Some(Change::Restore { version, backup }),
                None => return Ok(unavailable()),
            }
        }
        _ => return Ok(not_found()),
    };
    access::record(&tx, account, &format!("application.{operation}"), &target)?;
    // Les identifiants positifs désignent les demandes de l’API v1.
    let request = -tx.last_insert_rowid();
    let queued = match &change {
        None => applications::retry(&tx, root, id, &actor)?,
        Some(change) => applications::queue_operation(&tx, root, id, change, request, &actor)?,
    };
    if !queued {
        return Ok(unavailable());
    }
    tx.commit()?;
    json_reply(StatusCode::ACCEPTED, json!({}))
}

fn unavailable() -> Reply {
    conflict("Cette opération est indisponible dans l’état actuel de l’application.")
}
