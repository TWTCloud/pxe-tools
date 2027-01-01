// SPDX-License-Identifier: AGPL-3.0-only

use super::{device_actions::read, devices::device_id, error, not_found};
use crate::{
    applications::{self, Target},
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
            ["application-installs", raw, op] => {
                let op = match *op {
                    "update" => "update",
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
            Self::Catalogue | Self::List(_) => Permission::ApplicationsRead,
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
                    if let Some(fields) = item.as_object_mut() {
                        fields.remove("settings");
                        fields.remove("facade");
                        if !account.allows(Permission::ApplicationsAccess) {
                            fields.remove("initial_access_available");
                            fields.remove("console_reset_available");
                            fields.remove("access_expires_at");
                        }
                    }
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
        Path::new(CATALOGUE),
        setting(db, "ansible_enabled")? == "on",
        crate::apt_updates::module_installed(),
        usage,
    ))
}

fn catalogue_at(root: &Path, enabled: bool, module_installed: bool, usage: CatalogueUse) -> Value {
    let installer = matches!(usage, CatalogueUse::Installer);
    if installer && !enabled {
        return json!({"items":[]});
    }
    let items = match applications::catalogue(root) {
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
    let host = if let Some(machine) = item["machine_id"].as_i64() {
        Host::Device(machine)
    } else {
        Host::Remote(
            item["remote_host_id"]
                .as_i64()
                .ok_or("Missing application target")?,
        )
    };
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
    let current = match host.target(&tx)? {
        Some(Target::Machine { action, .. }) => item["machine_action_id"] == action,
        Some(Target::Remote(_)) => tx.query_row(
            "SELECT r.fingerprint=a.remote_fingerprint FROM application_installs a
             JOIN remote_hosts r ON r.id=a.remote_host_id WHERE a.id=?1",
            [id],
            |row| row.get::<_, bool>(0),
        )?,
        None => false,
    };
    if !current || setting(&tx, "ansible_enabled")? != "on" || !Path::new(CATALOGUE).try_exists()? {
        return Ok(conflict(
            "La cible ou le module Applications est indisponible.",
        ));
    }
    if matches!(operation, "restore" | "remove") && command.confirm.as_deref() != Some(application)
    {
        return Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_confirmation",
            "Saisissez le nom de l’application pour confirmer.",
            Some("confirm"),
        ));
    }
    let version = if operation == "update" {
        let Some(version) = applications::update_version(Path::new(CATALOGUE), application, None)?
        else {
            return Ok(conflict("Cette application ne figure plus au catalogue."));
        };
        Some(version)
    } else {
        None
    };
    access::record(&tx, account, &format!("application.{operation}"), &target)?;
    // Les identifiants positifs désignent les demandes de l’API v1.
    let request = -tx.last_insert_rowid();
    let queued = if operation == "retry" {
        applications::retry(&tx, id)?
    } else {
        applications::queue_operation(&tx, id, operation, request, version.as_deref())?
    };
    if !queued {
        return Ok(conflict(
            "Cette opération est indisponible dans l’état actuel de l’application.",
        ));
    }
    tx.commit()?;
    json_reply(StatusCode::ACCEPTED, json!({}))
}
