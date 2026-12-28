// SPDX-License-Identifier: LGPL-3.0-only

use super::{log_event, machine_for_mac, normalize_mac, owners_of_mac, room_for_device};
use crate::monitoring::Catalog;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::net::Ipv4Addr;

pub(crate) const PXELINUX: &str = "lpxelinux.0";

pub(crate) fn dhcp(
    db: &mut Connection,
    catalog: &Catalog,
    raw_mac: &str,
    ip: Option<Ipv4Addr>,
    proxy: bool,
) -> rusqlite::Result<()> {
    let Some(mac) = normalize_mac(raw_mac) else {
        return Ok(());
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let known = machine_for_mac(&tx, &mac)?;
    let machine = if let Some(id) = known {
        id
    } else {
        if !room_for_device(&tx)? {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO machines(mac,last_seen_at)
             VALUES (?1,CURRENT_TIMESTAMP)",
            [&mac],
        )?;
        let id = tx.last_insert_rowid();
        let source = if proxy { "DHCP proxy" } else { "DHCP" };
        let address = ip.map(|ip| format!(" (IP {ip})")).unwrap_or_default();
        log_event(
            &tx,
            id,
            "info",
            &format!("Appareil détecté en {source}{address} — en attente de discover.sh"),
            None,
            None,
        )?;
        id
    };
    if let Some(ip) = ip {
        if crate::boot_networks::contains_client(&tx, ip)? {
            // Preserve the PHP observation format for databases shared across editions.
            let message = format!(r#"PXE DHCP observed {{"mac":"{mac}","ip":"{ip}"}}"#);
            log_event(
                &tx,
                machine,
                "info",
                &message,
                Some("pxe_boot_observed"),
                None,
            )?;
        }
    }

    if known.is_some() {
        if let Some((action, kind)) = open_action(&tx, machine)? {
            if let Some(phase) = phase(&tx, action, &kind)? {
                // En UEFI, GRUB redemande une adresse : seul le BIOS s’en tient à une étape.
                let once = proxy || bios_install(&tx, action)?;
                let mut code = format!("dhcp_request_{phase}");
                if once && phase == "install" && installation_succeeded(&tx, action)? {
                    code = "install_reboot_done".to_owned();
                }
                if valid(catalog, &kind, &code) && (!once || !seen(&tx, action, &code)?) {
                    let mut data = if proxy {
                        json!({"mac": mac,"src":"dnsmasq-tail"})
                    } else {
                        json!({"dhcp_ip":""})
                    };
                    if let Some(ip) = ip {
                        data["dhcp_ip"] = json!(ip);
                    }
                    let message = format!("checkpoint:{code} {data}");
                    log_event(&tx, machine, "info", &message, Some(&code), Some(action))?;
                }
            }
        }
    }
    tx.commit()
}

pub(crate) fn tftp(
    db: &mut Connection,
    catalog: &Catalog,
    ip: Ipv4Addr,
    file: &str,
) -> rusqlite::Result<()> {
    if file.starts_with("01-") {
        return local_menu(db, file);
    }
    if !matches!(
        file,
        PXELINUX | "grubnetx64.efi" | "grubnetaa64.efi" | "grubx64.efi"
    ) {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let pattern = format!(r#"%"dhcp_ip":"{ip}"%"#);
    let action = tx
        .query_row(
            "SELECT e.machine_id, a.id, a.type
         FROM machine_events e JOIN actions a ON a.id = e.action_id AND a.machine_id = e.machine_id
         WHERE e.checkpoint IN ('dhcp_request_wipe','dhcp_request_install','dhcp_request_disktest')
           AND e.message LIKE ?1 AND e.created_at >= datetime('now','-5 minutes')
         ORDER BY e.id DESC LIMIT 1",
            [pattern],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    if let Some((machine, action, kind)) = action {
        if let Some(phase) = phase(&tx, action, &kind)? {
            let code = format!("grub_config_served_{phase}");
            if valid(catalog, &kind, &code) && !(file == PXELINUX && seen(&tx, action, &code)?) {
                let data = json!({"bootloader":file,"ip":ip,"src":"dnsmasq-tail"});
                tx.execute(
                    "INSERT INTO machine_events(machine_id, level, message, checkpoint, action_id)
                     SELECT ?1,'info',?2,?3,?4 WHERE NOT EXISTS (
                        SELECT 1 FROM machine_events WHERE action_id=?4 AND checkpoint=?3
                        AND created_at >= datetime('now','-10 seconds'))",
                    params![machine, format!("checkpoint:{code} {data}"), code, action],
                )?;
            }
        }
    }
    tx.commit()
}

/// Un appareil installé en BIOS lit son menu local en TFTP, sans passer par bios.cfg.
fn local_menu(db: &mut Connection, file: &str) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mac = normalize_mac(file).unwrap_or_default();
    if let [machine] = owners_of_mac(&tx, &mac)?.as_slice() {
        if let Some((action, _)) = open_action(&tx, *machine)? {
            bios_reboot(&tx, *machine, action, "dnsmasq-tail")?;
        }
    }
    tx.commit()
}

/// Le démarrage qui suit une installation réussie en BIOS, par le réseau ou sur le disque.
pub(crate) fn bios_reboot(
    db: &Connection,
    machine: i64,
    action: i64,
    source: &str,
) -> rusqlite::Result<()> {
    if !bios_install(db, action)? || !installation_succeeded(db, action)? {
        return Ok(());
    }
    let data = json!({"src": source});
    log_once(db, machine, action, "install_reboot_done", &data)
}

/// Étape d’un démarrage en BIOS, notée une seule fois par opération.
pub(crate) fn log_once(
    db: &Connection,
    machine: i64,
    action: i64,
    code: &str,
    data: &Value,
) -> rusqlite::Result<()> {
    if seen(db, action, code)? {
        return Ok(());
    }
    let message = format!("checkpoint:{code} {data}");
    log_event(db, machine, "info", &message, Some(code), Some(action))
}

/// PXELINUX a chargé l’installation de cette opération.
fn bios_install(db: &Connection, action: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id=?1
         AND checkpoint='grub_config_served_install' AND message LIKE ?2)",
        params![action, format!(r#"%"bootloader":"{PXELINUX}"%"#)],
        |row| row.get(0),
    )
}

fn open_action(db: &Connection, machine: i64) -> rusqlite::Result<Option<(i64, String)>> {
    db.query_row(
        "SELECT id, type FROM actions WHERE machine_id=?1 AND status IN ('pending','running')
         ORDER BY id DESC LIMIT 1",
        [machine],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

fn phase(db: &Connection, action: i64, kind: &str) -> rusqlite::Result<Option<&'static str>> {
    Ok(match kind {
        "install_only" => Some("install"),
        "wipe_only" => Some("wipe"),
        "disktest" => Some("disktest"),
        "reinstall" => {
            let wiped = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id=?1
                 AND checkpoint IN ('wipe_reboot_signaled','wipe_poweroff'))",
                [action],
                |row| row.get::<_, bool>(0),
            )?;
            Some(if wiped { "install" } else { "wipe" })
        }
        _ => None,
    })
}

fn valid(catalog: &Catalog, kind: &str, code: &str) -> bool {
    catalog
        .get(kind)
        .is_some_and(|steps| steps.iter().any(|step| step.has_code(code)))
}

fn installation_succeeded(db: &Connection, action: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM installations WHERE action_id=?1 AND install_status='success')",
        [action], |row| row.get(0),
    )
}

fn seen(db: &Connection, action: i64, code: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id=?1 AND checkpoint=?2)",
        params![action, code],
        |row| row.get(0),
    )
}
