// SPDX-License-Identifier: LGPL-3.0-only

//! Ce que l’API de la nouvelle console demande à l’installation Debian : les mêmes vérifications
//! que les pages, avec une phrase là où la page montre ses blocages.

use super::{
    active_disk_diagnostic, install_blockers, overrides, plan_installation, Device, ErrorBox,
    Refusal, Saved, DEBIAN_IMAGES,
};
use crate::{connect, dhcp_server, setting, web::presets::GUIDED};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::path::Path;

pub(in crate::web) fn debian(
    path: &Path,
    id: i64,
    form: &[u8],
    username: &str,
    can_ansible: bool,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    match plan_installation(&tx, id, &device, form, username, can_ansible)? {
        Ok(action) => {
            tx.commit()?;
            Ok(Ok(action))
        }
        Err(refusal) => Ok(Err(refusal)),
    }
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
            images.push(json!({
                "id": image.to_string(),
                "version": row.get::<_, String>(1)?,
                "series": row.get::<_, String>(2)?,
            }));
        }
    }
    let models = db
        .prepare(&format!(
            "SELECT id,name,COALESCE(codename,''),COALESCE(version_full,''),COALESCE(admin_user_login,''),
                    COALESCE(hostname_pattern,''),COALESCE(root_login_mode,'enabled')<>'disabled'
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
            "saved": saved,
            "domain": device.domain,
            "settings": overrides::described(),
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
