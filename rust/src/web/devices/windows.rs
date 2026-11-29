// SPDX-License-Identifier: LGPL-3.0-only

use super::{schedule_allowed, Device};
use crate::{
    connect, deployment_model, pxe, setting,
    web::{
        admin::escape,
        setup::redirect,
        ui::{page, ConsoleSection},
        winpe::Editions,
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write,
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

const BINDING: &str = "winpe_model_target";

#[derive(Deserialize, Serialize)]
struct Binding {
    device: i64,
    boot_mac: String,
    client: Ipv4Addr,
    edition: String,
    #[serde(default)]
    served: bool,
}

pub(in crate::web) fn route(path: &str) -> Option<i64> {
    path.strip_prefix("/admin/inventaire/")?
        .strip_suffix("/install/windows")?
        .parse()
        .ok()
        .filter(|id| *id > 0)
}

fn target(device: &Device, client: Option<Ipv4Addr>) -> Option<(Ipv4Addr, String)> {
    let client = client?;
    let observed = device.inventory["discovery_ip"]
        .as_str()?
        .parse::<Ipv4Addr>()
        .ok()?;
    let mac = pxe::normalize_mac(device.inventory["boot_mac"].as_str()?)?;
    (device.arch.as_deref() == Some("amd64")
        && device.inventory["inventory"]["boot_mode"] == "UEFI"
        && observed == client)
        .then_some((client, mac))
}

pub(in crate::web) fn selected(
    db: &Connection,
    editions: &Editions,
    raw: &str,
    peer: IpAddr,
    mac: Option<&str>,
    head: bool,
) -> Result<Option<String>, ErrorBox> {
    let Ok(mut binding) = serde_json::from_str::<Binding>(raw) else {
        return Ok(None);
    };
    if binding.served
        || peer != IpAddr::V4(binding.client)
        || mac.and_then(pxe::normalize_mac).as_deref() != Some(binding.boot_mac.as_str())
        || !editions.contains(&binding.edition)
    {
        return Ok(None);
    }
    let Some(device) = Device::get(db, binding.device)? else {
        return Ok(None);
    };
    if target(&device, Some(binding.client)).as_ref()
        != Some(&(binding.client, binding.boot_mac.clone()))
        || !schedule_allowed(db, binding.device, &device, None)?
        || !crate::boot_networks::contains_client(db, binding.client)?
    {
        return Ok(None);
    }
    if !head {
        binding.served = true;
        crate::web::onboarding::store(db, BINDING, &serde_json::to_string(&binding)?)?;
        pxe::log_event(
            db,
            binding.device,
            "info",
            "Démarrage WinPE demandé par la cible",
            None,
            None,
        )?;
    }
    Ok(Some(binding.edition))
}

fn render(id: i64, content: &str, status: StatusCode) -> Reply {
    let html = format!(
        r#"<nav class="page-links"><a href="/admin/inventaire/{id}/deploy">Changer de système</a></nav>{content}"#
    );
    let mut reply = page(ConsoleSection::Devices, "Installation · Windows", &html);
    *reply.status_mut() = status;
    reply
}

pub(in crate::web) fn serve(
    db: &Connection,
    path: &Path,
    id: i64,
    editions: &Editions,
    client: Option<Ipv4Addr>,
    input: Option<&[u8]>,
) -> Result<Reply, ErrorBox> {
    let unavailable = || {
        render(id,
        "<p>L’inventaire doit provenir du client IPv4 autorisé pour WinPE et indiquer un démarrage UEFI amd64.</p>",
        StatusCode::CONFLICT)
    };
    let missing = || render(id, "<p>Cible introuvable.</p>", StatusCode::NOT_FOUND);
    if let Some(form) = input {
        let mut fields = form_urlencoded::parse(form);
        let selection = match (fields.next(), fields.next()) {
            (Some((key, value)), None) if key == "preset" && value == "clear" => None,
            (Some((key, value)), None) if key == "preset" => match value.parse::<i64>() {
                Ok(value) if value > 0 => Some(value),
                _ => {
                    return Ok(render(
                        id,
                        "<p>Modèle Windows invalide.</p>",
                        StatusCode::UNPROCESSABLE_ENTITY,
                    ))
                }
            },
            _ => {
                return Ok(render(
                    id,
                    "<p>Modèle Windows invalide.</p>",
                    StatusCode::UNPROCESSABLE_ENTITY,
                ))
            }
        };
        let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = serde_json::from_str::<Binding>(&setting(&tx, BINDING)?).ok();
        if let Some(preset) = selection {
            let Some(device) = Device::get(&tx, id)? else {
                return Ok(missing());
            };
            let Some((client, boot_mac)) = target(&device, client) else {
                return Ok(unavailable());
            };
            if !schedule_allowed(&tx, id, &device, None)?
                || !crate::boot_networks::contains_client(&tx, client)?
            {
                return Ok(render(
                    id,
                    "<p>La cible ou le réseau PXE est indisponible.</p>",
                    StatusCode::CONFLICT,
                ));
            }
            let edition: Option<String> = tx.query_row(
                "SELECT COALESCE(version_full,'') FROM presets WHERE id=?1 AND distro='windows' AND variant=?2",
                params![preset, deployment_model::VARIANT], |row| row.get(0),
            ).optional()?;
            let Some(edition) = edition.filter(|edition| editions.contains(edition)) else {
                return Ok(render(
                    id,
                    "<p>Le média WinPE de ce modèle est indisponible.</p>",
                    StatusCode::CONFLICT,
                ));
            };
            let binding = Binding {
                device: id,
                boot_mac,
                client,
                edition,
                served: false,
            };
            crate::web::onboarding::store(&tx, BINDING, &serde_json::to_string(&binding)?)?;
        } else if current.is_some_and(|binding| binding.device == id) {
            revoke(&tx, id)?;
        }
        tx.commit()?;
        return Ok(redirect(
            StatusCode::SEE_OTHER,
            format!("/admin/inventaire/{id}/install/windows"),
        ));
    }

    let Some(device) = Device::get(db, id)? else {
        return Ok(missing());
    };
    let mut html = String::new();
    if let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) {
        if binding.device == id {
            html.push_str(if binding.served {
                "<p>Dernière édition WinPE servie · <strong>"
            } else {
                "<p>Édition WinPE affectée à cette cible · <strong>"
            });

            escape(&mut html, &binding.edition);
            html.push_str("</strong></p>");
            if !binding.served {
                write!(
                    html,
                    r#"<form method="post" action="/admin/inventaire/{id}/install/windows">
<button class="button--quiet" name="preset" value="clear">Retirer l’affectation</button></form>"#
                )?;
            }
        }
    }
    if target(&device, client).is_none() {
        if html.is_empty() {
            return Ok(unavailable());
        }
        return Ok(render(id, &html, StatusCode::OK));
    }
    let mut statement = db.prepare(
        "SELECT id,name,COALESCE(version_full,'') FROM presets
         WHERE distro='windows' AND variant=?1 ORDER BY name,id",
    )?;
    let mut rows = statement.query([deployment_model::VARIANT])?;
    let mut options = String::new();
    while let Some(row) = rows.next()? {
        let edition: String = row.get(2)?;
        if editions.contains(&edition) {
            write!(options, r#"<option value="{}">"#, row.get::<_, i64>(0)?)?;
            escape(&mut options, &row.get::<_, String>(1)?);
            options.push_str("</option>");
        }
    }
    if options.is_empty() {
        html.push_str(r#"<p>Aucun modèle Windows ne dispose d’un média WinPE prêt.</p><a class="button" href="/presets/new/windows">Créer un modèle Windows</a>"#);
    } else {
        write!(
            html,
            r#"<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/install/windows">
<label>Modèle d’installation <select name="preset" required><option value="">Choisir un modèle</option>{options}</select></label>
<p>Au prochain démarrage iPXE compatible, cette cible recevra le média préparé pour le modèle choisi.</p>
<button>Affecter le modèle à cette cible</button></form>"#
        )?;
    }
    Ok(render(id, &html, StatusCode::OK))
}

pub(in crate::web) fn binding(db: &Connection) -> rusqlite::Result<String> {
    setting(db, BINDING)
}

pub(in crate::web) fn clear(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM settings WHERE key=?1", [BINDING])?;
    Ok(())
}

pub(super) fn revoke(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE settings SET value='revoked',updated_at=CURRENT_TIMESTAMP
         WHERE key=?1 AND CASE WHEN json_valid(value) THEN json_extract(value,'$.device')=?2 ELSE 0 END",
        params![BINDING, id],
    )?;
    Ok(())
}
