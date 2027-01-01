// SPDX-License-Identifier: AGPL-3.0-only

#[cfg(test)]
mod tests;

use super::{devices::device_id, error, method_not_allowed, not_found};
use crate::{
    connect, discovery,
    menu_store::Menus,
    pxe::log_event,
    web::{
        access::Permission,
        device_operations::{running, Operation, Queue},
        device_settings::{self, Changes, UNKNOWN_STATUS},
        devices::{
            command_status::{self, Phase},
            diagnostics, removal, wipe, Device, Refusal,
        },
        jobs::json_reply,
        plain, ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::{de::Error, Deserialize, Deserializer};
use serde_json::{json, Value};
use std::{io, path::Path};

/// Chaque demande garde son corps lu, ou `None` s’il est illisible : le contrôle du droit et
/// l’exécution voient ainsi la même chose.
pub(in crate::web) enum Route {
    Settings(i64, Option<Settings>),
    Status(i64, Option<Correction>),
    Delete(Option<Deletion>),
    Power(i64, Operation, Option<Nothing>),
    Identify(i64, Option<Nothing>),
    CancelCommand(i64, Option<Nothing>),
    Test(i64, Option<DiskTest>),
    CancelTest(i64, Option<Nothing>),
    Wipe(i64, Option<Wipe>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Settings {
    #[serde(default, deserialize_with = "present")]
    notes: Option<String>,
    #[serde(default, deserialize_with = "present")]
    boot_mode: Option<String>,
    #[serde(default, deserialize_with = "present")]
    local_boot_source: Option<String>,
}

// Une `Value` laisse nommer le champ en cause, même absent ou du mauvais type.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Correction {
    #[serde(default)]
    status: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Deletion {
    #[serde(default)]
    ids: Value,
    #[serde(default)]
    confirm: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct DiskTest {
    #[serde(default, deserialize_with = "choices")]
    disks: Vec<Choice>,
    #[serde(default)]
    parallel: bool,
    #[serde(default, deserialize_with = "present")]
    post_action: Option<String>,
    #[serde(default)]
    confirm: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Wipe {
    #[serde(default, deserialize_with = "choices")]
    targets: Vec<Choice>,
    #[serde(default, deserialize_with = "present")]
    post_action: Option<String>,
    #[serde(default)]
    confirm: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    disk: String,
    mode: String,
}

impl Choice {
    fn pairs(choices: &[Self]) -> Vec<(&str, &str)> {
        choices
            .iter()
            .map(|choice| (choice.disk.as_str(), choice.mode.as_str()))
            .collect()
    }
}

/// Un tableau JSON se lirait sinon comme la suite des champs.
pub(super) fn read<'de, T: Deserialize<'de>>(body: &'de Value) -> Option<T> {
    Some(body)
        .filter(|body| body.is_object())
        .and_then(|body| T::deserialize(body).ok())
}

/// Refuse `null`, que serde prendrait pour un champ absent.
fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

fn choices<'de, D: Deserializer<'de>>(value: D) -> Result<Vec<Choice>, D::Error> {
    Vec::<Value>::deserialize(value)?
        .iter()
        .map(|choice| read(choice).ok_or_else(|| D::Error::custom("invalid disk choice")))
        .collect()
}

impl Route {
    /// `None` : l’adresse n’est pas celle d’une action. `body` est absent d’une lecture.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let device = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let (expected, route) = match segments[..] {
            ["devices", "delete"] => (Method::POST, Self::Delete(read(body))),
            ["devices", id] if *method == Method::PATCH => {
                (Method::PATCH, Self::Settings(device(id)?, read(body)))
            }
            ["devices", id, "status"] => (Method::POST, Self::Status(device(id)?, read(body))),
            ["devices", id, "actions", "identify"] => {
                (Method::POST, Self::Identify(device(id)?, read(body)))
            }
            ["devices", id, "actions", name] => {
                let operation = match name {
                    "reboot" => Operation::Reboot,
                    "shutdown" => Operation::Shutdown,
                    "rediscover" => Operation::Rediscover,
                    "rescue" => Operation::Rescue,
                    "rescue-exit" => Operation::ExitRescue,
                    _ => return Err(not_found()),
                };
                (Method::POST, Self::Power(device(id)?, operation, read(body)))
            }
            ["devices", id, "pending-command"] => {
                (Method::DELETE, Self::CancelCommand(device(id)?, read(body)))
            }
            ["devices", id, "disktests"] => (Method::POST, Self::Test(device(id)?, read(body))),
            ["devices", id, "disktests", "current"] => {
                (Method::DELETE, Self::CancelTest(device(id)?, read(body)))
            }
            ["devices", id, "wipes"] => (Method::POST, Self::Wipe(device(id)?, read(body))),
            _ => return Ok(None),
        };
        if *method == expected {
            Ok(Some(route))
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::Settings(..) | Self::Status(..) => Permission::DevicesEdit,
            Self::Delete(_) => Permission::DevicesDelete,
            Self::Power(_, Operation::Rescue | Operation::ExitRescue, _) => Permission::Admin,
            Self::Power(..) | Self::CancelCommand(..) | Self::Identify(..) => Permission::Power,
            Self::Test(_, Some(test)) if test.disks.iter().any(|disk| disk.mode.ends_with("_rw")) => {
                Permission::Wipe
            }
            Self::Test(..) | Self::CancelTest(..) => Permission::Disks,
            Self::Wipe(..) => Permission::Wipe,
        }
    }

    pub(in crate::web) fn serve(&self, path: &Path, username: &str) -> Result<Reply, ErrorBox> {
        let outcome = match self {
            Self::Settings(id, Some(settings)) => change(path, *id, settings)?.map(|()| done()),
            Self::Status(id, Some(correction)) => {
                correct(path, *id, &correction.status)?.map(|()| done())
            }
            Self::Delete(Some(deletion)) => delete(path, deletion, Menus::lock_configured)?,
            Self::Power(id, operation, Some(_)) => power(path, *id, operation)?,
            Self::Identify(id, Some(_)) => identify(path, *id)?.map(|()| done()),
            Self::CancelCommand(id, Some(_)) => cancel_command(path, *id)?.map(|()| done()),
            Self::Test(id, Some(test)) => created(start_test(path, *id, test, username)?)?,
            Self::CancelTest(id, Some(_)) => cancel_test(path, *id)?.map(|()| done()),
            Self::Wipe(id, Some(wipe)) => created(start_wipe(path, *id, wipe, username)?)?,
            _ => Err(Refusal::invalid(
                "",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
            )),
        };
        Ok(outcome.unwrap_or_else(|refusal| refused(&refusal)))
    }
}

pub(super) fn refused(refusal: &Refusal) -> Reply {
    if refusal.status == StatusCode::NOT_FOUND {
        return not_found();
    }
    error(
        refusal.status,
        refusal.code,
        refusal.message.trim_end(),
        Some(refusal.field.as_ref()).filter(|field| !field.is_empty()),
    )
}

pub(super) fn done() -> Reply {
    plain(StatusCode::NO_CONTENT, "")
}

pub(super) fn created(outcome: Result<i64, Refusal>) -> Result<Result<Reply, Refusal>, ErrorBox> {
    Ok(match outcome {
        Ok(action) => Ok(json_reply(
            StatusCode::CREATED,
            json!({"action_id": action.to_string()}),
        )?),
        Err(refusal) => Err(refusal),
    })
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
}

fn change(path: &Path, id: i64, settings: &Settings) -> Result<Result<(), Refusal>, ErrorBox> {
    if !matches!(settings.boot_mode.as_deref(), None | Some("http" | "tftp")) {
        return Ok(Err(Refusal::invalid(
            "boot_mode",
            "Choisissez HTTP ou TFTP comme protocole de démarrage.",
        )));
    }
    let changes = Changes {
        notes: settings.notes.clone(),
        boot: settings.boot_mode.clone(),
        local: settings.local_boot_source.clone(),
        ..Changes::default()
    };
    device_settings::apply(path, id, changes, false)
}

fn correct(path: &Path, id: i64, status: &Value) -> Result<Result<(), Refusal>, ErrorBox> {
    let Some(status @ ("discovered" | "installed" | "failed" | "unknown")) = status.as_str() else {
        return Ok(Err(Refusal::invalid("status", UNKNOWN_STATUS)));
    };
    let changes = Changes {
        status: Some(status.to_owned()),
        ..Changes::default()
    };
    device_settings::apply(path, id, changes, true)
}

fn delete(
    path: &Path,
    deletion: &Deletion,
    lock: fn() -> io::Result<Vec<Menus>>,
) -> Result<Result<Reply, Refusal>, ErrorBox> {
    let ids: Option<Vec<i64>> = deletion
        .ids
        .as_array()
        .and_then(|ids| ids.iter().map(|id| device_id(id.as_str()?)).collect());
    let mut ids = ids.unwrap_or_default();
    ids.sort_unstable();
    ids.dedup();
    if !(1..=100).contains(&ids.len()) {
        return Ok(Err(Refusal::invalid(
            "ids",
            "Sélectionnez de 1 à 100 appareils.",
        )));
    }
    if deletion.confirm != "SUPPRIMER" {
        return Ok(Err(Refusal::unconfirmed(
            "Saisissez SUPPRIMER en majuscules pour confirmer.",
        )));
    }
    let Some(removal) = removal::remove_selected(path, &ids, lock) else {
        return Ok(Err(Refusal::conflict(
            "",
            "La suppression des appareils a été interrompue. Réessayez.",
        )));
    };
    Ok(Ok(json_reply(
        StatusCode::OK,
        json!({
            "deleted": removal.deleted,
            "in_progress": removal.active,
            "missing": ids.len() - removal.deleted,
        }),
    )?))
}

fn power(
    path: &Path,
    id: i64,
    operation: &Operation,
) -> Result<Result<Reply, Refusal>, ErrorBox> {
    let mut db = open(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let queue = match operation.request(&tx, id, None)? {
        Ok(queue) => queue,
        Err(refusal) => return Ok(Err(refusal)),
    };
    tx.commit()?;
    let queued_for = queue.map(|queue| match queue {
        Queue::Device => "device",
        Queue::Server => "server",
    });
    Ok(Ok(json_reply(
        StatusCode::ACCEPTED,
        json!({"queued_for": queued_for}),
    )?))
}

fn identify(path: &Path, id: i64) -> Result<Result<(), Refusal>, ErrorBox> {
    let mut db = open(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if Device::get(&tx, id)?.is_none() {
        return Ok(Err(Refusal::missing()));
    }
    if !device_settings::discovering(&tx, id)? {
        return Ok(Err(Refusal::conflict("", device_settings::NOT_DISCOVERING)));
    }
    log_event(
        &tx,
        id,
        "action",
        "Identification demandée : l’écran de l’appareil affiche un bandeau pendant une minute",
        Some(discovery::IDENTIFY),
        None,
    )?;
    tx.commit()?;
    Ok(Ok(()))
}

fn cancel_command(path: &Path, id: i64) -> Result<Result<(), Refusal>, ErrorBox> {
    let refuse = |message: &'static str| {
        Ok(Err(Refusal {
            code: "not_cancellable",
            ..Refusal::conflict("", message)
        }))
    };
    let mut db = open(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    let phase = command_status::last(&tx, id, &device)?.map(|command| command.phase);
    let Some(phase) = phase.filter(|phase| !matches!(phase, Phase::Failed)) else {
        return refuse("Aucune demande à annuler sur cet appareil.");
    };
    if !command_status::cancellable(phase, &device.status) {
        return refuse(if running(&device.status) {
            "L’opération en cours sur cet appareil ne s’annule pas en retirant son redémarrage."
        } else {
            "Cette demande est déjà partie : elle ne peut plus être annulée."
        });
    }
    // Sans date de fin, la fiche ne montre pas cette annulation comme un échec.
    tx.execute(
        "UPDATE init_jobs SET status='failed',message='Demande annulée par l’administrateur.'
         WHERE status='pending' AND job_type IN ('machine:reboot:'||?1,'machine:shutdown:'||?1)",
        [id],
    )?;
    tx.execute(
        "UPDATE machines SET next_action=NULL WHERE id=?1 AND next_action IN ('reboot','poweroff')",
        [id],
    )?;
    log_event(
        &tx,
        id,
        "action",
        "Action programmée annulée par l’administrateur",
        None,
        None,
    )?;
    tx.commit()?;
    Ok(Ok(()))
}

fn start_test(
    path: &Path,
    id: i64,
    test: &DiskTest,
    username: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let request = diagnostics::Request {
        selected: Choice::pairs(&test.disks),
        parallel: Some(test.parallel),
        after: test.post_action.as_deref(),
        confirmed: test.confirm == "DETRUIRE",
    };
    let outcome = diagnostics::start(&mut open(path)?, id, &request, username)?;
    // La page n’a pas de champ à désigner pour l’ensemble des disques.
    Ok(outcome.map_err(|refusal| match (refusal.status, refusal.field.as_ref()) {
        (StatusCode::UNPROCESSABLE_ENTITY, "") => Refusal {
            field: "disks".into(),
            ..refusal
        },
        _ => refusal,
    }))
}

fn cancel_test(path: &Path, id: i64) -> Result<Result<(), Refusal>, ErrorBox> {
    let mut db = open(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    if !diagnostics::cancel(&tx, id, &device)? {
        return Ok(Err(Refusal::conflict("", diagnostics::NO_TEST)));
    }
    tx.commit()?;
    Ok(Ok(()))
}

fn start_wipe(
    path: &Path,
    id: i64,
    wipe: &Wipe,
    username: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    if wipe.targets.len() > 64 {
        return Ok(Err(Refusal::invalid(
            "targets",
            "Sélectionnez 64 disques au plus.",
        )));
    }
    wipe::start(
        &mut open(path)?,
        id,
        &Choice::pairs(&wipe.targets),
        wipe.confirm == "EFFACER",
        wipe.post_action.as_deref().unwrap_or("poweroff"),
        username,
    )
}
