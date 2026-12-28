// SPDX-License-Identifier: LGPL-3.0-only

mod agent;
pub(crate) mod boot_events;
pub(crate) mod disk_test;
pub(crate) mod neighbor;
pub(crate) mod wipe;

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr};

pub fn menu_label(menu: &str) -> Option<&'static str> {
    match menu {
        "discovery" => Some("Discovery"),
        "wipe" => Some("Effacement des disques"),
        "install" => Some("Installation"),
        "disktest" => Some("Tests de disques"),
        "rescue" => Some("Mode de récupération"),
        "local" => Some("Démarrage sur le disque local"),
        "other" => Some("Autres options de démarrage"),
        _ => None,
    }
}

pub fn parse_subnet(subnet: &str) -> Option<(u32, u32)> {
    let (network, prefix) = subnet.split_once('/')?;
    let network: Ipv4Addr = network.parse().ok()?;
    let prefix_len: u32 = prefix.parse().ok()?;
    if prefix_len > 32 || prefix != prefix_len.to_string() {
        return None;
    }
    let mask = u32::MAX.checked_shl(32 - prefix_len).unwrap_or(0);
    Some((u32::from(network) & mask, mask))
}

pub fn client_in_subnet(ip: Ipv4Addr, subnet: &str) -> bool {
    parse_subnet(super::php_trim(subnet))
        .is_some_and(|(network, mask)| u32::from(ip) & mask == network)
}

/// GRUB's `source` returns 0 and discards the HTTP 404 error, so an entry
/// cannot test it: only the accepted reply sets the variable the entry tests.
pub fn boot_selection_reply(accepted: bool) -> (u16, &'static str) {
    if accepted {
        (200, "# boot selection recorded\nset pxe_boot_selected=1\n")
    } else {
        (404, "# boot selection rejected\n")
    }
}

pub fn record_boot_selection(
    db: &mut Connection,
    id: &str,
    token: &str,
    menu: &str,
    peer: Option<IpAddr>,
) -> rusqlite::Result<bool> {
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let accepted = record_boot_selection_in_transaction(&transaction, id, token, menu, peer, "GRUB")?;
    transaction.commit()?;
    Ok(accepted)
}

pub(crate) fn record_boot_selection_in_transaction(
    transaction: &Transaction<'_>,
    id: &str,
    token: &str,
    menu: &str,
    peer: Option<IpAddr>,
    loader: &str,
) -> rusqlite::Result<bool> {
    let Some(label) = menu_label(menu) else {
        return Ok(false);
    };
    if id.is_empty()
        || !id.bytes().all(|byte| byte.is_ascii_digit())
        || token.len() != 32
        || !token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Ok(false);
    }
    let id = id.parse::<i64>().unwrap_or(i64::MAX);
    if id == 0 {
        return Ok(false);
    }

    if menu == "install" {
        let client = peer.map(|peer| peer.to_string());
        let session = transaction.query_row(
            "SELECT machine_id,action_id FROM boot_sessions
             WHERE id=?1 AND token=?2 AND client_ip=?3 AND default_menu='install'
             AND selected_menu IS NULL",
            params![id, token, client],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
        ).optional()?;
        let Some((machine, Some(action))) = session else {
            return Ok(false);
        };
        if !crate::install::boot_action_available(transaction, machine, action)? {
            return Ok(false);
        }
    }
    let boot = transaction
        .query_row(
            "UPDATE boot_sessions SET selected_menu = ?, selected_at = CURRENT_TIMESTAMP
             WHERE id = ? AND token = ? AND selected_menu IS NULL
             RETURNING machine_id, action_id",
            params![menu, id, token],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
        )
        .optional()?;
    let accepted = if let Some((machine, action)) = boot {
        transaction.execute(
            "INSERT INTO machine_events (machine_id, level, message, action_id)
             VALUES (?, 'action', ?, ?)",
            params![machine, format!("Entrée {loader} lancée : {label}"), action],
        )?;
        if menu == "local" {
            transaction.execute(
                "INSERT INTO machine_events (machine_id, level, message, checkpoint, action_id)
                 SELECT ?, 'info', 'checkpoint:install_reboot_done', 'install_reboot_done', id
                 FROM actions WHERE id = ? AND type IN ('reinstall', 'install_only')
                   AND NOT EXISTS (SELECT 1 FROM machine_events
                                   WHERE action_id = actions.id AND checkpoint = 'install_reboot_done')",
                params![machine, action],
            )?;
        }
        true
    } else {
        let previous = transaction
            .query_row(
                "SELECT selected_menu FROM boot_sessions WHERE id = ? AND token = ?",
                params![id, token],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        previous.as_deref() == Some(menu)
    };
    Ok(accepted)
}

pub fn discovery_phase(db: &mut Connection, phase: &str, mac: &str) -> rusqlite::Result<Value> {
    if let Some(mac) = normalize_mac(mac) {
        let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(machine) = machine_for_mac(&transaction, &mac)? {
            let level = if phase.starts_with("post_0_")
                || phase.contains("fail")
                || phase.contains("error")
            {
                "warning"
            } else {
                "info"
            };
            transaction.execute(
                "INSERT INTO machine_events (machine_id, level, message) VALUES (?, ?, ?)",
                params![machine, level, format!("discover.sh phase: {phase}")],
            )?;
            if matches!(phase, "action_poweroff" | "action_timeout_poweroff") {
                transaction.execute(
                    "UPDATE machines SET awaiting_action_until = CURRENT_TIMESTAMP
                     WHERE id = ? AND awaiting_action_until NOT IN ('', '0')",
                    [machine],
                )?;
            }
        }
        transaction.commit()?;
    }
    Ok(json!({"status": "phase_ack", "phase": phase}))
}

pub fn normalize_mac(raw: &str) -> Option<String> {
    let raw = super::php_trim(raw).to_ascii_lowercase();
    let raw = raw
        .strip_prefix("01-")
        .or_else(|| raw.strip_prefix("01:"))
        .unwrap_or(&raw);
    let hex: String = raw.chars().filter(|ch| ch.is_ascii_hexdigit()).collect();
    (hex.len() == 12).then(|| {
        (0..12)
            .step_by(2)
            .map(|start| &hex[start..start + 2])
            .collect::<Vec<_>>()
            .join(":")
    })
}

pub fn machine_for_mac(db: &Connection, mac: &str) -> rusqlite::Result<Option<i64>> {
    let primary = db
        .query_row("SELECT id FROM machines WHERE mac = ?", [mac], |row| {
            row.get(0)
        })
        .optional()?;
    if primary.is_some() {
        return Ok(primary);
    }
    let mut stmt = db.prepare("SELECT id, inventory_json FROM machines ORDER BY id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(raw) = row.get::<_, Option<String>>(1)? else {
            continue;
        };
        let Ok(inventory) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if interface_macs(&inventory["interfaces"]).any(|address| address == mac) {
            return row.get(0).map(Some);
        }
    }
    Ok(None)
}

/// Les appareils qui portent cette MAC, sur leur fiche ou parmi les cartes de leur inventaire.
/// Plusieurs : le démarrage n’en désigne aucun, ni secret ni action ne doivent partir.
pub fn owners_of_mac(db: &Connection, mac: &str) -> rusqlite::Result<Vec<i64>> {
    let mut statement = db.prepare("SELECT id, mac, inventory_json FROM machines ORDER BY id")?;
    let mut rows = statement.query([])?;
    let mut owners = Vec::new();
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(1)?.eq_ignore_ascii_case(mac)
            || card_macs(row.get::<_, Option<String>>(2)?.as_deref())
                .iter()
                .any(|card| card == mac)
        {
            owners.push(row.get(0)?);
        }
    }
    Ok(owners)
}

/// Une carte commune à plusieurs appareils n’en désigne aucun : le noter sur chaque fiche.
pub fn shared_card(db: &Connection, mac: &str) -> rusqlite::Result<bool> {
    let Some(mac) = normalize_mac(mac) else {
        return Ok(false);
    };
    let owners = owners_of_mac(db, &mac)?;
    if owners.len() < 2 {
        return Ok(false);
    }
    for owner in owners {
        // Un appareil en attente redemande toutes les quelques secondes.
        db.execute(
            "INSERT INTO machine_events(machine_id, level, message)
             SELECT ?1, 'warning', ?2 WHERE NOT EXISTS (
                 SELECT 1 FROM machine_events WHERE machine_id = ?1 AND message = ?2
                 AND created_at >= datetime('now','-10 minutes'))",
            params![owner, SHARED_CARD],
        )?;
    }
    Ok(true)
}

/// Un appareil annoncé par le réseau, que personne n’a encore nommé ni utilisé.
const UNREVIEWED: &str = "COALESCE(hostname,'') = '' AND preset_id IS NULL
    AND status IN ('unknown','inventorying','discovered')
    AND NOT EXISTS (SELECT 1 FROM actions WHERE machine_id = machines.id)";
const MAX_UNREVIEWED: i64 = 5_000;
const MAX_UNREVIEWED_BYTES: i64 = 128 << 20;

/// Le réseau ajoute des fiches sans compte : leur nombre reste limité tant qu’elles attendent.
pub fn room_for_device(db: &Connection) -> rusqlite::Result<bool> {
    let waiting: i64 = db.query_row(
        &format!("SELECT COUNT(*) FROM machines WHERE {UNREVIEWED}"),
        [],
        |row| row.get(0),
    )?;
    if waiting >= MAX_UNREVIEWED {
        eprintln!("{waiting} devices await review: new ones are not recorded");
    }
    Ok(waiting < MAX_UNREVIEWED)
}

/// Même limite pour la place que prennent leurs inventaires et les relevés gardés, ceux de
/// `machine` compris.
pub fn room_for_inventory(db: &Connection, machine: i64) -> rusqlite::Result<bool> {
    let full: bool = db.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM machines WHERE id = ?1 AND {UNREVIEWED})
             AND (SELECT TOTAL(octet_length(inventory_json)) FROM machines WHERE {UNREVIEWED})
               + (SELECT TOTAL(octet_length(inventory_snapshot_json)) FROM discoveries
                  WHERE machine_id IN (SELECT id FROM machines WHERE {UNREVIEWED})) > ?2"
        ),
        [machine, MAX_UNREVIEWED_BYTES],
        |row| row.get(0),
    )?;
    if full {
        eprintln!("Inventories awaiting review take too much space: a new one was not recorded");
    }
    Ok(!full)
}

/// Les cartes relevées par l’inventaire d’un appareil.
pub fn card_macs(inventory: Option<&str>) -> Vec<String> {
    let inventory: Value = inventory
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    interface_macs(&inventory["interfaces"]).collect()
}

pub const SHARED_CARD: &str =
    "Démarrage refusé : la carte réseau utilisée est commune à plusieurs appareils. Vérifiez leurs inventaires.";

pub fn array_values(value: &Value) -> Box<dyn Iterator<Item = &Value> + '_> {
    match value {
        Value::Array(items) => Box::new(items.iter()),
        Value::Object(items) => Box::new(items.values()),
        _ => Box::new(std::iter::empty()),
    }
}

pub fn interface_macs(value: &Value) -> impl Iterator<Item = String> + '_ {
    array_values(value).filter_map(|item| normalize_mac(&super::php_string(&item["mac"])))
}

pub fn is_php_array(value: &Value) -> bool {
    value.is_array() || value.is_object()
}

pub fn log_event(
    db: &Connection,
    machine: i64,
    level: &str,
    message: &str,
    checkpoint: Option<&str>,
    action: Option<i64>,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO machine_events (machine_id, level, message, checkpoint, action_id)
         VALUES (?, ?, ?, ?, ?)",
        params![machine, level, message, checkpoint, action],
    )?;
    Ok(())
}

pub fn set_machine_status(
    db: &Connection,
    machine: i64,
    old: &str,
    new: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE machines SET status = ? WHERE id = ?",
        params![new, machine],
    )?;
    // A start request is met once the system is being installed. Left behind, it would reboot
    // the device again at its next discovery.
    if matches!(new, "installing" | "installed") {
        db.execute(
            "UPDATE machines SET next_action=NULL WHERE id=? AND next_action='reboot'",
            [machine],
        )?;
    }
    let clear = matches!(new, "installing" | "wiping" | "wiped") &&
        db.execute(
            "UPDATE machines SET local_boot_source = 'none' WHERE id = ? AND local_boot_source != 'none'",
            [machine],
        )? != 0;
    if clear {
        log_event(
            db,
            machine,
            "info",
            "Démarrage local désactivé au début de l’opération",
            None,
            None,
        )?;
    }
    if old != new {
        log_event(
            db,
            machine,
            "info",
            &format!("Status: {old} → {new}"),
            None,
            None,
        )?;
    }
    if old != new || clear {
        enqueue_menus(db)?;
    }
    Ok(())
}

pub fn enqueue_menus(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO init_jobs (job_type, status, message)
         SELECT 'bootstrap:render_templates', 'pending', 'Régénération des menus PXE par machine'
         WHERE NOT EXISTS (SELECT 1 FROM init_jobs WHERE job_type = 'bootstrap:render_templates' AND status = 'pending')",
        [],
    )?;
    Ok(())
}
