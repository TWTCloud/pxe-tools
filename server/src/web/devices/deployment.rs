// SPDX-License-Identifier: LGPL-3.0-only

//! Les installations demandées par l’API : les contrôles et les refus sont ceux de la console. S’y
//! ajoutent un disque désigné par son identité et une clé qui empêche de lancer deux fois la même
//! demande.

use super::{
    image_matches, install_blockers, plan_installation, readiness, review_fingerprint, scheduling,
    Device, ErrorBox, Refusal,
};
use crate::{
    disk_identity, install, pxe,
    web::access::{Bearer, Permission},
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Les opérations qui installent un système, parmi toutes celles d’un appareil.
pub(in crate::web) const INSTALLS: &str = "type IN ('install','install_only','reinstall')";

const ERASE: &str = "EFFACER";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Disk {
    path: String,
    kind: String,
    value: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Request {
    device_id: i64,
    preset_id: i64,
    image_id: i64,
    hostname: String,
    disk: Disk,
    #[serde(default)]
    start_now: bool,
    #[serde(default)]
    confirm: String,
}

pub(in crate::web) struct Launched {
    pub(in crate::web) id: i64,
    /// La clé avait déjà servi pour cette demande : rien de nouveau n’a été lancé.
    pub(in crate::web) replayed: bool,
}

/// Une installation seule, sans effacement préalable du disque.
pub(in crate::web) fn is_plain(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row("SELECT type='install_only' FROM actions WHERE id=?1", [id], |row| row.get(0))
}

/// L’appelant enregistre la transaction, sauf après un refus.
pub(in crate::web) fn launch(
    tx: &Transaction<'_>,
    bearer: &Bearer,
    key: &str,
    request: &Request,
) -> Result<Result<Launched, Refusal>, ErrorBox> {
    if request.confirm != ERASE {
        return Ok(Err(Refusal::unconfirmed(
            "Cette installation efface le disque choisi. Envoyez « EFFACER » dans « confirm » pour la lancer.",
        )));
    }
    let owner = bearer.account.id.ok_or("API token without an account")?;
    let fingerprint = review_fingerprint(serde_json::to_value(request)?)?;
    let known: Option<(String, i64)> = tx
        .query_row(
            "SELECT fingerprint,action_id FROM api_requests WHERE user_id=?1 AND request_key=?2",
            params![owner, key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((known, id)) = known {
        return Ok(if known == fingerprint {
            Ok(Launched { id, replayed: true })
        } else {
            Err(Refusal {
                code: "idempotency_key_reused",
                ..Refusal::invalid("", "Cette clé d’unicité a déjà servi pour une autre demande. Envoyez une nouvelle clé.")
            })
        });
    }
    let Some(device) = Device::get(tx, request.device_id)? else {
        return Ok(Err(Refusal::missing()));
    };
    // Dans le formulaire de la console, zéro reprend la dernière configuration de l’appareil.
    if request.preset_id < 1 {
        return Ok(Err(Refusal::invalid("preset_id", "Choisissez un modèle Debian.")));
    }
    let disk = match target(&device, &request.disk) {
        Ok(disk) => disk,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.append_pair("hostname", &request.hostname)
        .append_pair("disk", &disk)
        .append_pair("preset", &request.preset_id.to_string())
        .append_pair("image", &request.image_id.to_string())
        .append_pair("confirm", "yes");
    if request.start_now {
        form.append_pair("start_now", "yes");
    }
    let id = match plan_installation(
        tx,
        request.device_id,
        &device,
        form.finish().as_bytes(),
        &bearer.account.username,
        bearer.account.allows(Permission::Ansible),
    )? {
        Ok(id) => id,
        Err(refusal) => {
            let refusal = translate(tx, request.device_id, &device, refusal)?;
            return Ok(Err(refusal));
        }
    };
    tx.execute(
        "INSERT INTO api_requests(user_id,request_key,fingerprint,action_id) VALUES(?1,?2,?3,?4)",
        params![owner, key, fingerprint, id],
    )?;
    trace(tx, bearer, "api.deployment_create", "Installation demandée", request.device_id, id)?;
    Ok(Ok(Launched { id, replayed: false }))
}

/// L’appelant enregistre la transaction, sauf après un refus.
pub(in crate::web) fn cancel(
    tx: &Transaction<'_>,
    bearer: &Bearer,
    id: i64,
) -> Result<Result<(), Refusal>, ErrorBox> {
    let device: Option<i64> = tx
        .query_row(
            &format!("SELECT machine_id FROM actions WHERE id=?1 AND {INSTALLS}"),
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(device) = device else {
        return Ok(Err(Refusal {
            message: "Installation introuvable.".into(),
            ..Refusal::missing()
        }));
    };
    let refuse = |message: &'static str| {
        Ok(Err(Refusal {
            code: "not_cancellable",
            ..Refusal::conflict("", message)
        }))
    };
    // L’effacement a pu se terminer : « annulée avant de commencer » serait faux.
    if !is_plain(tx, id)? {
        return refuse("Cette réinstallation efface d’abord les disques : annulez-la depuis la console. Rien n’a été annulé.");
    }
    if !install::cancel_scheduled(tx, id)? {
        return refuse("Cette installation a déjà commencé ou n’est plus en attente. Rien n’a été annulé.");
    }
    trace(tx, bearer, "api.deployment_cancel", "Annulation demandée", device, id)?;
    Ok(Ok(()))
}

// Le nom du jeton reste dans le journal des accès : le suivi se lit avec moins de droits.
fn trace(
    tx: &Connection,
    bearer: &Bearer,
    operation: &str,
    event: &str,
    device: i64,
    id: i64,
) -> rusqlite::Result<()> {
    bearer.record(tx, operation, &format!("installation n° {id}, appareil n° {device}"))?;
    let event = format!("{event} par l’API, jeton n° {}.", bearer.token);
    pxe::log_event(tx, device, "action", &event, None, Some(id))
}

/// Le disque demandé, comme le formulaire de la console le désigne, s’il est encore celui de
/// l’inventaire.
fn target(device: &Device, wanted: &Disk) -> Result<String, Refusal> {
    let refuse = |code, message: &'static str| {
        Err(Refusal {
            code,
            ..Refusal::conflict("disk", message)
        })
    };
    let missing = || refuse("disk_not_found", "Ce disque ne figure pas parmi les disques utilisables de l’appareil.");
    let same_path = |disk: &Value| {
        let name = disk["name"].as_str().unwrap_or_default();
        wanted.path.strip_prefix("/dev/") == Some(name.strip_prefix("/dev/").unwrap_or(name))
    };
    let known = disk_identity::normalize_inventory(&device.inventory["disks"]);
    let identified: Vec<_> = known
        .iter()
        .filter(|disk| {
            let identity = &disk["identity"];
            identity["status"] != "missing"
                && identity["kind"] == wanted.kind
                && identity["value"] == wanted.value
        })
        .collect();
    let at_path = known.iter().filter(|disk| same_path(disk)).count();
    if at_path > 1 || identified.iter().any(|disk| disk["identity"]["status"] == "ambiguous") {
        return refuse("disk_ambiguous", "Plusieurs disques de l’appareil répondent à cette désignation. Rien n’a été programmé.");
    }
    match identified.first() {
        Some(disk) if same_path(disk) => device
            .disks()
            .find(|(path, value, proof)| {
                *path == wanted.path && *value == wanted.value && proof["kind"] == wanted.kind
            })
            .map_or_else(missing, |(path, value, _)| Ok(format!("{path}:{value}"))),
        None if at_path == 0 => missing(),
        _ => refuse("disk_changed", "Ce chemin et cette identité ne désignent plus le même disque. Relisez l’inventaire de l’appareil."),
    }
}

/// Les refus de la console avec les champs de l’API.
fn translate(
    db: &Connection,
    id: i64,
    device: &Device,
    refusal: Refusal,
) -> rusqlite::Result<Refusal> {
    // Ce refus n’a pas de phrase : la page montre les blocages à côté de son formulaire.
    if refusal.message.is_empty() {
        let reasons: Vec<_> = blockers(db, id, device)?
            .iter()
            .map(|blocker| blocker.reason)
            .collect();
        return Ok(Refusal {
            code: "device_not_ready",
            message: if reasons.is_empty() {
                "L’installation n’est pas possible pour le moment.".into()
            } else {
                reasons.join(" ").into()
            },
            ..refusal
        });
    }
    Ok(match refusal.field {
        "admin_user_password" | "root_password" | "root_password_confirm" => Refusal {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "preset_needs_password",
            field: "preset_id",
            message: "Ce modèle demande un mot de passe à chaque installation : lancez-la depuis la console, ou choisissez un modèle qui porte son accès et n’autorise pas root.".into(),
        },
        "preset" => Refusal { field: "preset_id", ..refusal },
        "image" => Refusal { field: "image_id", ..refusal },
        "hostname" | "disk" => refusal,
        _ => Refusal { field: "", ..refusal },
    })
}

/// La console peut attendre la fin d’un test de disque, l’API non : un test en cours bloque.
fn blockers(
    db: &Connection,
    id: i64,
    device: &Device,
) -> rusqlite::Result<Vec<readiness::Blocker>> {
    let found = install_blockers(db, id, device)?;
    if found.is_empty() {
        readiness::device(db, id, device, None)
    } else {
        Ok(found)
    }
}

/// Ce que l’appareil peut recevoir par l’API : `None` s’il n’existe pas.
pub(in crate::web) fn options(db: &Connection, id: i64) -> Result<Option<Value>, ErrorBox> {
    let Some(device) = Device::get(db, id)? else {
        return Ok(None);
    };
    let arch = device.arch.as_deref().unwrap_or_default();
    let offered = scheduling::options(db, id, &device)?;
    let number = |value: &Value| value.as_str().and_then(|id| id.parse::<i64>().ok());
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let images: Vec<_> = pxe::array_values(&offered["debian"]["images"])
        .filter_map(|image| Some((number(&image["id"])?, text(&image["series"]), text(&image["version"]))))
        .collect();
    let mut presets = Vec::new();
    for model in pxe::array_values(&offered["debian"]["models"]) {
        if model["has_access"] != true || model["root_login"] != false {
            continue;
        }
        let (series, version) = (text(&model["series"]), text(&model["version"]));
        let mut image_ids = Vec::new();
        for (image, found_series, found_version) in &images {
            if image_matches(db, (&series, &version), (found_series, found_version), arch, false)? {
                image_ids.push(image);
            }
        }
        presets.push(json!({
            "id": number(&model["id"]),
            "name": model["name"],
            "hostname_pattern": model["hostname_pattern"],
            "image_ids": image_ids,
        }));
    }
    let blockers = blockers(db, id, &device)?;
    Ok(Some(json!({
        "device_id": id,
        "ready": blockers.is_empty(),
        "blockers": blockers.iter()
            .map(|blocker| json!({"code": blocker.code, "message": blocker.reason}))
            .collect::<Vec<_>>(),
        "images": images.iter()
            .map(|(id, series, version)| json!({"id": id, "distribution": "debian", "codename": series, "version": version}))
            .collect::<Vec<_>>(),
        "presets": presets,
        "disks": disks(&device),
    })))
}

fn disks(device: &Device) -> Vec<Value> {
    device
        .disks()
        .map(|(path, value, proof)| {
            let report = pxe::array_values(&device.inventory["disks"]).find(|disk| {
                disk["name"].as_str().is_some_and(|name| {
                    path.strip_prefix("/dev/") == Some(name.strip_prefix("/dev/").unwrap_or(name))
                })
            });
            json!({
                "path": path,
                "kind": proof["kind"],
                "value": value,
                "size_bytes": report.and_then(|disk| disk["size_bytes"].as_u64()),
                "model": report.and_then(|disk| disk["model"].as_str()),
            })
        })
        .collect()
}
