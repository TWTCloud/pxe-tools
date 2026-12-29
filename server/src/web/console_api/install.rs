// SPDX-License-Identifier: AGPL-3.0-only

//! Programmer une installation depuis la nouvelle console. Chaque corps reprend les noms des champs
//! du formulaire correspondant : les mêmes lecteurs le vérifient, avec les mêmes phrases.

#[cfg(test)]
mod tests;

use super::{
    applications::{self, Selection as Application},
    device_actions::{created, done, read, refused, Nothing},
    devices::device_id,
    error, method_not_allowed, not_found,
};
use crate::{
    setting,
    web::{
        access::{Account, Permission},
        devices::{self, bulk, linux, scheduling, systems::Library, windows, Device, Refusal},
        jobs::json_reply,
        preset_ansible::Choices,
        ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, net::Ipv4Addr, path::Path};

pub(in crate::web) enum Route {
    Options(i64),
    Assignment(i64),
    Debian(i64, Option<(Vec<u8>, Vec<Application>)>),
    /// La vérification puis la confirmation d’un partitionnement manuel.
    Review(i64, Option<(Vec<u8>, Vec<Application>)>),
    Partition(i64, Option<(Vec<u8>, Vec<Application>)>),
    Model(i64),
    SaveModel(i64, Option<NewModel>),
    Linux(i64, Option<(Vec<u8>, Vec<Application>)>),
    Windows(i64, Option<(Vec<u8>, Vec<Application>)>),
    Unassign(i64, Option<Nothing>),
    Unreserve(i64, Option<Nothing>),
    BulkModels,
    Preflight(Option<Selection>),
    BulkInstall(Option<Selection>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct NewModel {
    name: String,
    #[serde(default)]
    admin_user_pubkeys: String,
}

/// La sélection de l’installation groupée.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Selection {
    preset_id: String,
    machine_ids: Vec<String>,
    #[serde(default)]
    fingerprints: BTreeMap<String, String>,
    #[serde(default)]
    wake_now: bool,
    #[serde(default)]
    erase: String,
}

impl Selection {
    fn form(&self) -> Option<(i64, Vec<u8>)> {
        let preset = device_id(&self.preset_id)?;
        let ids: Vec<_> = self
            .machine_ids
            .iter()
            .map(|id| device_id(id))
            .collect::<Option<_>>()?;
        if !(1..=100).contains(&ids.len()) {
            return None;
        }
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("preset_id", &preset.to_string());
        for id in ids {
            form.append_pair("machine_ids", &id.to_string());
        }
        for (id, fingerprint) in &self.fingerprints {
            form.append_pair(&format!("fingerprints[{}]", device_id(id)?), fingerprint);
        }
        if self.wake_now {
            form.append_pair("wake_now", "yes");
        }
        if self.erase == "EFFACER" {
            form.append_pair("erase", "EFFACER");
        }
        Some((preset, form.finish().into_bytes()))
    }
}

/// Le corps d’une installation sous la forme d’un formulaire : une case cochée vaut `yes`, une case
/// décochée est absente. Les champs inconnus sont refusés par le lecteur du formulaire.
fn form(body: &Value) -> Option<Vec<u8>> {
    let mut form = form_urlencoded::Serializer::new(String::new());
    for (key, value) in body.as_object()? {
        match value {
            Value::String(value) => {
                form.append_pair(key, value);
            }
            Value::Bool(true) => {
                form.append_pair(key, "yes");
            }
            Value::Bool(false) => {}
            _ => return None,
        }
    }
    Some(form.finish().into_bytes())
}

fn with_applications(body: &Value) -> Option<(Vec<u8>, Vec<Application>)> {
    let mut fields = body.clone();
    let applications = match fields.as_object_mut()?.remove("applications") {
        Some(value) => serde_json::from_value(value).ok()?,
        None => Vec::new(),
    };
    Some((form(&fields)?, applications))
}

fn kickstart(form: &[u8]) -> bool {
    form_urlencoded::parse(form)
        .any(|(key, value)| key == "system" && crate::deployment_model::kickstart(&value))
}

impl Route {
    /// `None` : l’adresse n’est pas une adresse d’installation.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let device = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let (expected, route) = match segments[..] {
            ["devices", id, "install-options"] => (Method::GET, Self::Options(device(id)?)),
            ["devices", id, "install", system] => {
                let id = device(id)?;
                let route = match system {
                    "debian" => Self::Debian(id, with_applications(body)),
                    "partition" => Self::Partition(id, with_applications(body)),
                    "linux" => Self::Linux(id, with_applications(body)),
                    "windows" => Self::Windows(id, with_applications(body)),
                    _ => return Err(not_found()),
                };
                (Method::POST, route)
            }
            ["devices", id, "partition-review"] => {
                let request = form(body)
                    .map(|form| (form, Vec::new()))
                    .or_else(|| with_applications(body).filter(|(form, _)| kickstart(form)));
                (Method::POST, Self::Review(device(id)?, request))
            }
            ["devices", id, "model"] if readable => (Method::GET, Self::Model(device(id)?)),
            ["devices", id, "model"] => (Method::POST, Self::SaveModel(device(id)?, read(body))),
            ["devices", id, "windows-assignment"] if readable => {
                (Method::GET, Self::Assignment(device(id)?))
            }
            ["devices", id, "windows-assignment"] => {
                (Method::DELETE, Self::Unassign(device(id)?, read(body)))
            }
            ["devices", id, "reservation"] => {
                (Method::DELETE, Self::Unreserve(device(id)?, read(body)))
            }
            ["bulk", "models"] => (Method::GET, Self::BulkModels),
            ["bulk", "preflight"] => (Method::POST, Self::Preflight(read(body))),
            ["bulk", "install"] => (Method::POST, Self::BulkInstall(read(body))),
            _ => return Ok(None),
        };
        if *method == expected || (expected == Method::GET && readable) {
            Ok(Some(route))
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::Model(_) | Self::SaveModel(..) => Permission::PresetsEdit,
            _ => Permission::Deploy,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        library: &Library,
        client: Option<Ipv4Addr>,
    ) -> Result<Reply, ErrorBox> {
        let can_ansible = account.allows(Permission::Ansible);
        let username = &account.username;
        // Les lectures et les suppressions n’ont rien à dire d’un appareil absent sans cette question.
        let exists = |id| Device::get(db, id).map(|device| device.is_some());
        let attach = |tx: &rusqlite::Transaction<'_>, id, action, selections: &[Application]| {
            for selection in selections {
                if let Some(refusal) = applications::enqueue(tx, crate::applications::Target::Machine { id, action }, selection, account)? {
                    return Ok(Some(refusal));
                }
            }
            Ok(None)
        };
        match self {
            Self::Options(id) => match Device::get(db, *id)? {
                Some(device) => {
                    let mut options = scheduling::options(db, *id, &device)?;
                    options["linux"] =
                        linux::options(db, &library.root, &library.repositories, &device)?
                            .unwrap_or_default();
                    options["windows"] =
                        windows::options(db, &library.editions, client, *id, &device)?
                            .unwrap_or_default();
                    options["ansible"] = ansible(db, can_ansible)?;
                    if account.allows(Permission::ApplicationsRead)
                        && account.allows(Permission::ApplicationsWrite)
                    {
                        let mut catalogue =
                            applications::catalogue(db, applications::CatalogueUse::Installer)?;
                        if let Some(reason) = catalogue.get_mut("unavailable") {
                            options["applications_error"] = reason.take();
                        } else if catalogue["items"]
                            .as_array()
                            .is_some_and(|items| !items.is_empty())
                        {
                            options["applications"] = catalogue["items"].take();
                        }
                    }
                    json_reply(StatusCode::OK, options)
                }
                None => Ok(not_found()),
            },
            Self::Assignment(id) if exists(*id)? => json_reply(
                StatusCode::OK,
                windows::assignment(db, &library.editions, *id)?,
            ),
            Self::Debian(id, Some((form, selections))) | Self::Partition(id, Some((form, selections))) => {
                if !selections.is_empty() && !account.allows(Permission::ApplicationsWrite) {
                    return Ok(crate::web::access::denied());
                }
                let attach = |tx: &rusqlite::Transaction<'_>, action| attach(tx, *id, action, selections);
                let outcome = if matches!(self, Self::Debian(..)) {
                    scheduling::debian(path, *id, form, username, can_ansible, !selections.is_empty(), attach)?
                } else if kickstart(form) {
                    linux::schedule_with(
                        path,
                        *id,
                        (&library.root, &library.repositories),
                        form,
                        username,
                        Some((can_ansible, !selections.is_empty())),
                        attach,
                    )?
                } else {
                    scheduling::partition(path, *id, form, username, can_ansible, !selections.is_empty(), attach)?
                };
                programmed(db, *id, outcome)
            }
            Self::Review(id, Some((form, selections))) => {
                if !selections.is_empty() && !account.allows(Permission::ApplicationsWrite) {
                    return Ok(crate::web::access::denied());
                }
                let review = if kickstart(form) {
                    linux::partition_review(
                        path,
                        *id,
                        (&library.root, &library.repositories),
                        form,
                        can_ansible,
                        !selections.is_empty(),
                    )?
                } else {
                    scheduling::partition_review(path, *id, form, can_ansible)?
                };
                match review {
                    Ok(review) => json_reply(StatusCode::OK, review),
                    Err(refusal) => Ok(refused(&scheduling::explain(db, *id, refusal)?)),
                }
            }
            Self::Model(id) => match scheduling::model_proposal(db, *id)? {
                Ok(proposal) => json_reply(StatusCode::OK, proposal),
                Err(refusal) => Ok(refused(&refusal)),
            },
            Self::SaveModel(id, Some(model)) => {
                match scheduling::save_model(path, *id, &model.name, &model.admin_user_pubkeys)? {
                    Ok(preset) => json_reply(StatusCode::CREATED, json!({"id": preset.to_string()})),
                    Err(refusal) => Ok(refused(&refusal)),
                }
            }
            Self::Linux(id, Some((form, selections))) if exists(*id)? => {
                if !selections.is_empty() && !account.allows(Permission::ApplicationsWrite) {
                    return Ok(crate::web::access::denied());
                }
                let outcome = linux::schedule_with(
                    path,
                    *id,
                    (&library.root, &library.repositories),
                    form,
                    username,
                    Some((can_ansible, !selections.is_empty())),
                    |tx, action| attach(tx, *id, action, selections),
                )?;
                programmed(db, *id, outcome)
            }
            Self::Windows(id, Some((form, selections))) => {
                if !selections.is_empty() {
                    return Ok(refused(&Refusal::invalid(
                        "applications",
                        "Le module Applications ne prend pas en charge Windows.",
                    )));
                }
                match windows::assign(path, *id, &library.editions, client, can_ansible, form)? {
                    Ok(()) => json_reply(StatusCode::CREATED, json!({})),
                    Err(refusal) => Ok(refused(&refusal)),
                }
            }
            Self::Unassign(id, Some(_)) if exists(*id)? => {
                match windows::assign(
                    path,
                    *id,
                    &library.editions,
                    client,
                    can_ansible,
                    b"preset=clear",
                )? {
                    Ok(()) => Ok(done()),
                    Err(refusal) => Ok(refused(&refusal)),
                }
            }
            Self::Unreserve(id, Some(_)) if exists(*id)? => {
                Ok(match devices::release_reservation(path, *id)? {
                    Some(message) => refused(&Refusal::conflict("", message.trim_end())),
                    None => done(),
                })
            }
            Self::BulkModels => json_reply(StatusCode::OK, json!({"models": bulk::models(db)?})),
            Self::Preflight(Some(selection)) => {
                grouped(db, path, bulk::Route::Preview, selection, username)
            }
            Self::BulkInstall(Some(selection)) => {
                grouped(db, path, bulk::Route::Install, selection, username)
            }
            Self::Assignment(_)
            | Self::Linux(_, Some(_))
            | Self::Unassign(_, Some(_))
            | Self::Unreserve(_, Some(_)) => Ok(not_found()),
            _ => Ok(refused(&Refusal::invalid(
                "",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
            ))),
        }
    }
}

fn programmed(db: &Connection, id: i64, outcome: Result<i64, Refusal>) -> Result<Reply, ErrorBox> {
    let outcome = match outcome {
        Ok(action) => Ok(action),
        Err(refusal) => Err(scheduling::explain(db, id, refusal)?),
    };
    Ok(created(outcome)?.unwrap_or_else(|refusal| refused(&refusal)))
}

fn grouped(
    db: &Connection,
    path: &Path,
    route: bulk::Route,
    selection: &Selection,
    username: &str,
) -> Result<Reply, ErrorBox> {
    let refuse = |field, message| {
        Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_request",
            message,
            Some(field),
        ))
    };
    let Some((preset, form)) = selection.form() else {
        return refuse("machine_ids", "Sélectionnez un modèle et de 1 à 100 appareils.");
    };
    if bulk::model(db, preset)?.is_none() {
        return refuse("preset_id", "Ce modèle ne permet pas l’installation groupée.");
    }
    route.serve(db, path, Some(&form), username, 1, "")
}

/// Les playbooks qu’on peut choisir ; nul sans le droit ou sans le module.
fn ansible(db: &Connection, allowed: bool) -> Result<Value, ErrorBox> {
    if !allowed || setting(db, "ansible_enabled")? != "on" {
        return Ok(Value::Null);
    }
    Ok(match Choices::read(db)? {
        Choices::Local => json!({"mode": "local", "playbooks": []}),
        Choices::Pending => json!({"mode": "pending", "playbooks": []}),
        Choices::Profile(playbooks) => json!({"mode": "profile", "playbooks": playbooks}),
    })
}
