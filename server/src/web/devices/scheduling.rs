// SPDX-License-Identifier: AGPL-3.0-only

//! Ce que l’API de la nouvelle console demande à l’installation Debian : les mêmes vérifications
//! que les pages, avec une phrase là où la page montre ses blocages.

use super::{
    active_disk_diagnostic, advanced, install_blockers, inventory, manual, model, network,
    overrides, plan_installation, Device, ErrorBox, Refusal, Saved, DEBIAN_IMAGES,
};
use crate::{connect, dhcp_server, setting, web::presets::GUIDED};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::path::Path;

pub(in crate::web) fn debian(
    path: &Path,
    id: i64,
    form: &[u8],
    username: &str,
    can_ansible: bool,
    applications: bool,
    attach: impl FnOnce(&Transaction<'_>, i64) -> Result<Option<Refusal>, ErrorBox>,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    match plan_installation(&tx, id, &device, form, username, can_ansible, applications)? {
        Ok(action) => {
            if let Some(refusal) = attach(&tx, action)? {
                return Ok(Err(refusal));
            }
            tx.commit()?;
            Ok(Ok(action))
        }
        Err(refusal) => Ok(Err(refusal)),
    }
}

/// Le formulaire du partitionnement manuel : le serveur ajoute lui-même le champ qui le désigne.
fn manual_form(form: &[u8]) -> Vec<u8> {
    [form, b"&manual=yes"].concat()
}

/// La vérification d’un partitionnement manuel : ce qui sera partitionné, effacé et conservé.
pub(in crate::web) fn partition_review(
    path: &Path,
    id: i64,
    form: &[u8],
    can_ansible: bool,
) -> Result<Result<Value, Refusal>, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    let examined = match advanced::examine(
        &advanced::Route::Review,
        &tx,
        id,
        &device,
        &manual_form(form),
        can_ansible,
    )? {
        Ok(examined) => examined,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let snapshot = &examined.snapshot;
    let recipe = manual::summary(&device, snapshot, &examined.erased);
    let targets: Vec<_> = examined
        .targets
        .iter()
        .map(|(path, serial, size_mb)| json!({"path": path, "serial": serial, "size_mb": size_mb}))
        .collect();
    let erase: Vec<_> = examined
        .wipe
        .iter()
        .map(|target| {
            let name = target["name"].as_str().unwrap_or_default();
            json!({
                "path": format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name)),
                "serial": target["identity"]["value"],
                "mode": target["mode"],
            })
        })
        .collect();
    Ok(Ok(json!({
        "fingerprint": examined.fingerprint,
        "version": examined.version,
        "series": examined.series,
        "architecture": examined.architecture,
        "hostname": examined.hostname,
        "account": snapshot["admin_user_login"].as_str().unwrap_or_default(),
        "partitions": recipe.partitions,
        "targets": targets,
        "preserved": recipe.preserved,
        "bootloader": recipe.bootloader,
        "erase": erase,
        "network": advanced::network_lines(&snapshot["network"]),
        "network_notes": examined.network_notes(),
        "password_required": examined.password_due,
        "root_password_required": snapshot["root_login_mode"] != "disabled",
        "playbook": snapshot["ansible_role"].as_str().filter(|role| !role.is_empty()),
        "ansible_source": examined.source,
    })))
}

/// La confirmation d’un partitionnement manuel déjà vérifié.
pub(in crate::web) fn partition(
    path: &Path,
    id: i64,
    form: &[u8],
    username: &str,
    can_ansible: bool,
    applications: bool,
    attach: impl FnOnce(&Transaction<'_>, i64) -> Result<Option<Refusal>, ErrorBox>,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    let examined = match advanced::examine(
        &advanced::Route::Form,
        &tx,
        id,
        &device,
        &manual_form(form),
        can_ansible,
    )? {
        Ok(examined) => examined,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if let Some(refusal) = examined.stale() {
        return Ok(Err(refusal));
    }
    if applications {
        if let Some(reason) = crate::applications::unavailable("debian", &examined.version) {
            return Ok(Err(Refusal::invalid("applications", reason)));
        }
    }
    let outcome = advanced::record(&tx, id, &device, username, &examined)?;
    if let Ok(action) = outcome {
        if let Some(refusal) = attach(&tx, action)? {
            return Ok(Err(refusal));
        }
        tx.commit()?;
    }
    Ok(outcome)
}

/// La raison qui empêche d’enregistrer un modèle depuis la fiche.
pub(in crate::web) fn model_refusal(db: &Connection, id: i64) -> rusqlite::Result<Option<&'static str>> {
    Ok((!model::reusable(&inventory::planned(db, id)?)).then_some(model::NOTHING))
}

/// Ce qu’« Enregistrer comme modèle » reprendrait.
pub(in crate::web) fn model_proposal(
    db: &Connection,
    id: i64,
) -> Result<Result<Value, Refusal>, ErrorBox> {
    let Some(device) = Device::get(db, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    let Some(proposal) = model::proposal(db, id, &device)? else {
        return Ok(Err(Refusal::conflict("", model::NOTHING)));
    };
    Ok(Ok(json!({
        "series": proposal.series,
        "layout": proposal.layout,
        "account": proposal.account,
        "network": proposal.network,
        "playbook": proposal.playbook,
        "playbook_dropped": proposal.playbook_dropped,
        "settings": proposal.settings,
        "admin_user_pubkeys": proposal.keys,
    })))
}

pub(in crate::web) fn save_model(
    path: &Path,
    id: i64,
    name: &str,
    keys: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    let outcome = model::record(&tx, id, &device, name, keys)?;
    if outcome.is_ok() {
        tx.commit()?;
    }
    Ok(outcome)
}

/// Un modèle qui n’apporte ni mot de passe ni clé SSH : le mot de passe est demandé à l’installation.
const HAS_ACCESS: &str = "TRIM(COALESCE(admin_user_pwhash,''),char(9,10,13,32))<>''
     OR TRIM(COALESCE(admin_user_pubkeys,''),char(9,10,13,32))<>''";

/// Les points de départ d’un partitionnement manuel, avec la recette et l’effacement qu’ils proposent.
fn starting_models(db: &Connection) -> Result<Vec<Value>, ErrorBox> {
    let mut statement = db.prepare(&format!(
        "SELECT id,name,COALESCE(codename,''),COALESCE(version_full,''),COALESCE(admin_user_login,''),
                COALESCE(hostname_pattern,''),COALESCE(root_login_mode,'enabled')<>'disabled',{HAS_ACCESS}
         FROM presets WHERE {} ORDER BY name,id",
        advanced::MODELS
    ))?;
    let mut rows = statement.query([])?;
    let mut models = Vec::new();
    while let Some(row) = rows.next()? {
        let preset: i64 = row.get(0)?;
        let (plan, wipes) = manual::proposal(db, preset)?;
        models.push(json!({
            "id": preset.to_string(),
            "name": row.get::<_, String>(1)?,
            "series": row.get::<_, String>(2)?,
            "version": row.get::<_, String>(3)?,
            "account": row.get::<_, String>(4)?,
            "hostname_pattern": row.get::<_, String>(5)?,
            "root_login": row.get::<_, bool>(6)?,
            "has_access": row.get::<_, bool>(7)?,
            "partition_plan": plan,
            "wipes": wipes,
        }));
    }
    Ok(models)
}

/// Un refus sans phrase vient des blocages que la page affiche à côté de son formulaire.
pub(in crate::web) fn explain(db: &Connection, id: i64, refusal: Refusal) -> Result<Refusal, ErrorBox> {
    if !refusal.message.is_empty() {
        return Ok(refusal);
    }
    let reasons = match Device::get(db, id)? {
        Some(device) => install_blockers(db, id, &device)?
            .iter()
            .map(|blocker| blocker.reason)
            .collect::<Vec<_>>()
            .join(" "),
        None => String::new(),
    };
    Ok(Refusal {
        message: if reasons.is_empty() {
            "L’installation n’est pas possible pour le moment.".into()
        } else {
            reasons.into()
        },
        ..refusal
    })
}

/// Les images, les modèles guidés, la dernière configuration, les disques et le réseau proposés à
/// un appareil.
pub(in crate::web) fn options(db: &Connection, id: i64, device: &Device) -> Result<Value, ErrorBox> {
    let arch = device.arch.as_deref().unwrap_or_default();
    let mut images = Vec::new();
    let mut statement = db.prepare(&format!(
        "SELECT id,version_full,codename FROM os_images WHERE arch=?1 AND {DEBIAN_IMAGES}
         ORDER BY codename,id DESC"
    ))?;
    let mut rows = statement.query([arch])?;
    while let Some(row) = rows.next()? {
        let image: i64 = row.get(0)?;
        if crate::images::downloaded_assets_ready(db, image)? {
            let version: String = row.get(1)?;
            images.push(json!({
                "id": image.to_string(),
                "version": version,
                "series": row.get::<_, String>(2)?,
                "applications_unavailable": crate::applications::unavailable("debian", &version),
            }));
        }
    }
    let models = db
        .prepare(&format!(
            "SELECT id,name,COALESCE(codename,''),COALESCE(version_full,''),COALESCE(admin_user_login,''),
                    COALESCE(hostname_pattern,''),COALESCE(root_login_mode,'enabled')<>'disabled',{HAS_ACCESS}
             FROM presets WHERE {GUIDED} ORDER BY name,id"
        ))?
        .query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?.to_string(),
                "name": row.get::<_, String>(1)?,
                "series": row.get::<_, String>(2)?,
                "version": row.get::<_, String>(3)?,
                "account": row.get::<_, String>(4)?,
                "hostname_pattern": row.get::<_, String>(5)?,
                "root_login": row.get::<_, bool>(6)?,
                "has_access": row.get::<_, bool>(7)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut disks = Vec::new();
    let mut tested = Vec::new();
    for (path, serial, identity) in device.disks() {
        let value = format!("{path}:{serial}");
        if device.status == "testing"
            && active_disk_diagnostic(db, id, &path, &serial, &identity)?.is_some()
        {
            tested.push(value.clone());
        }
        disks.push(value);
    }
    let dns = crate::migrations::dns_list(&Value::String(setting(db, "default_dns")?));
    let saved = match Saved::get(db, id)?.filter(Saved::guided) {
        Some(saved) => saved.described(db, device, arch)?,
        None => Value::Null,
    };
    Ok(json!({
        "debian": {
            "images": images,
            "models": models,
            "starting_models": starting_models(db)?,
            "saved": saved,
            "domain": device.domain,
            "settings": overrides::described(),
            "cards": network::listed(device),
        },
        "disks": disks,
        "tested_disks": (device.status == "testing").then_some(tested),
        "network": {
            "reservations": dhcp_server::configured(db)?.is_some(),
            "reserved_ip": dhcp_server::reserved_address(db, id)?.map(|address| address.to_string()),
            "dns": dns,
        },
    }))
}
