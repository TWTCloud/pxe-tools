// SPDX-License-Identifier: LGPL-3.0-only

use super::{client_in_subnet, normalize_mac};
use crate::{
    boot_networks::Network, header, images, install, linux_install, preseed, response, setting,
    HttpResponse, TEXT,
};
use ring::hmac;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use subtle::ConstantTimeEq;

const SESSION: &str = "bios_install";

fn inventory(db: &Connection, machine: i64) -> rusqlite::Result<(Value, bool)> {
    db.query_row(
        "SELECT inventory_json,rescue_mode FROM machines WHERE id=?",
        [machine],
        |row| {
            let raw: Option<String> = row.get(0)?;
            let data = raw
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            Ok((data, row.get(1)?))
        },
    )
}

fn observed_client(data: &Value, mac: &str, peer: Ipv4Addr) -> bool {
    data["inventory"]["boot_mode"] == "BIOS"
        && data["boot_mac"].as_str().and_then(normalize_mac).as_deref() == Some(mac)
        && data["discovery_ip"].as_str().and_then(|ip| ip.parse().ok()) == Some(peer)
}

fn ticket_for(key: &str, nonce: &str, snapshot: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let mut tag = hmac::Context::with_key(&key);
    tag.update(b"pxe-tools-bios-preseed-v1");
    tag.update(nonce.as_bytes());
    tag.update(snapshot.as_bytes());
    let signature: String = tag
        .sign()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{nonce}{signature}")
}

fn fragment(body: impl Into<String>) -> HttpResponse {
    response(200, TEXT, body).with_header(header("Cache-Control", "no-store"))
}

pub(crate) fn serve(
    db: &mut Connection,
    peer: Option<IpAddr>,
    raw_mac: &str,
    link: Option<&Network>,
) -> rusqlite::Result<HttpResponse> {
    let fallback = || fragment("# Keep the local PXELINUX default\n");
    let (Some(IpAddr::V4(peer)), Some(mac)) = (peer, normalize_mac(raw_mac)) else {
        return Ok(fallback());
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let subnet = link.map_or_else(
        || setting(&tx, "pxe_subnet"),
        |link| Ok(link.subnet.clone()),
    )?;
    if !client_in_subnet(peer, &subnet) || setting(&tx, "pxe_enabled")? != "on" {
        return Ok(fallback());
    }
    let Some(machine) = install::machine(&tx, &mac, false)? else {
        return Ok(fallback());
    };
    let (data, rescue) = inventory(&tx, machine.id)?;
    if rescue || machine.status != "configured" || !observed_client(&data, &mac, peer) {
        return Ok(fallback());
    }
    let Some((action, key)) = install::latest_action(&tx, machine.id)? else {
        return Ok(fallback());
    };
    let Some(raw) = machine.config.as_deref() else {
        return Ok(fallback());
    };
    let Ok(snapshot) = serde_json::from_str::<Value>(raw) else {
        return Ok(fallback());
    };
    let Some(version) = snapshot["version_full"].as_str().filter(|version| {
        version.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && images::safe_netboot_component(version)
    }) else {
        return Ok(fallback());
    };
    if snapshot.get("linux_deployment").is_some()
        || snapshot["_pending_action_id"].as_i64() != Some(action)
        || !install::valid_token(&key)
        || install::other_active_install(&tx, machine.id, Some(action))?
        || preseed::validate_plan(&tx, &machine, &snapshot)?.is_err()
    {
        return Ok(fallback());
    }
    let used: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM boot_sessions WHERE action_id=?1 AND selected_menu='install')
             OR EXISTS(SELECT 1 FROM installations WHERE action_id=?1)",
        [action],
        |row| row.get(0),
    )?;
    if used {
        return Ok(fallback());
    }
    let server = link.map_or_else(
        || setting(&tx, "pxe_ip"),
        |link| Ok(link.address.to_string()),
    )?;
    let Ok(server) = server.parse::<Ipv4Addr>() else {
        return Ok(fallback());
    };
    let port = std::env::var("PXE_HTTP_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(80);
    let kernel = std::env::var("KERNEL_OPTS").unwrap_or_else(|_| {
        "language=fr country=FR locale=fr_FR.UTF-8 keymap=fr ipv6.disable=1".to_owned()
    });
    if kernel.contains(['\n', '\r', '\0']) {
        return Ok(fallback());
    }
    let Ok(nonce) = crate::random_token() else {
        return Ok(fallback());
    };
    let ticket = ticket_for(&key, &nonce, raw);
    let authority = linux_install::authority(server, port);
    let media = format!("http://{authority}/netboot/debian/{version}/amd64");
    tx.execute(
        "INSERT INTO boot_sessions(machine_id,action_id,mac,default_menu,selected_menu,token,client_ip,selected_at)
         VALUES (?1,?2,?3,?4,'install',?5,?6,CURRENT_TIMESTAMP)",
        params![machine.id, action, mac, SESSION, ticket, peer.to_string()],
    )?;
    tx.commit()?;
    Ok(fragment(format!(
        "DEFAULT install\nLABEL install\n  KERNEL {media}/linux\n  APPEND vga=788 initrd={media}/initrd.gz {kernel} auto=true priority=critical url=http://{authority}/pxe/preseed.cfg?mac={mac}&bios_token={ticket} interface={mac} netcfg/dhcp_timeout=30\n  IPAPPEND 2\n"
    )))
}

pub(crate) fn preseed_allowed(
    db: &Connection,
    machine: &install::Machine,
    peer: Option<Ipv4Addr>,
    ticket: Option<&str>,
    action: Option<&(i64, String)>,
) -> rusqlite::Result<bool> {
    let (data, rescue) = inventory(db, machine.id)?;
    let Some(ticket) = ticket else {
        if data["inventory"]["boot_mode"] == "BIOS" {
            return Ok(false);
        }
        // A BIOS claim still requires its ticket if inventory changes mid-install.
        return match action {
            Some((action, _)) => db.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM boot_sessions WHERE action_id=?1 AND default_menu=?2)",
                params![action, SESSION],
                |row| row.get(0),
            ),
            None => Ok(true),
        };
    };
    let (Some(peer), Some((action, key)), Some(raw)) = (peer, action, machine.config.as_deref())
    else {
        return Ok(false);
    };
    if rescue
        || setting(db, "pxe_enabled")? != "on"
        || !observed_client(&data, &machine.mac, peer)
        || !install::valid_token(key)
        || ticket.len() != 96
        || !ticket.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !bool::from(
            ticket_for(key, &ticket[..32], raw)
                .as_bytes()
                .ct_eq(ticket.as_bytes()),
        )
    {
        return Ok(false);
    }
    let granted = db
        .query_row(
            "SELECT 1 FROM boot_sessions WHERE token=?1 AND machine_id=?2 AND action_id=?3
         AND mac=?4 AND client_ip=?5 AND default_menu=?6 AND selected_menu='install'",
            params![
                ticket,
                machine.id,
                action,
                machine.mac,
                peer.to_string(),
                SESSION
            ],
            |_| Ok(()),
        )
        .optional()?;
    Ok(granted.is_some())
}
