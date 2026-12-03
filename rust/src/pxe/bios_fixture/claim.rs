// SPDX-License-Identifier: LGPL-3.0-only

//! Executable design for a future BIOS transport. This module is test-only:
//! it registers no routes and adds no schema to the application.

use super::{setup, Scratch, A, B, CLIENT};
use crate::{install, preseed};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{net::Ipv4Addr, sync::Barrier, thread, time::Duration};

const CLIENT_B: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 11);

#[derive(Debug, PartialEq, Eq)]
struct Plan {
    machine: i64,
    action: i64,
    snapshot_digest: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
enum Choice {
    Disk,
    Discovery,
    Install(Plan),
}

#[derive(Debug)]
struct Attempt {
    id: i64,
    token: String,
}

fn plan(db: &Connection, mac: &str) -> Option<Plan> {
    let machine = install::machine(db, mac, false).unwrap()?;
    let (action, _) = install::latest_action(db, machine.id).unwrap()?;
    let raw = machine.config.as_deref()?;
    let snapshot: Value = serde_json::from_str(raw).ok()?;
    if snapshot["_pending_action_id"].as_i64() != Some(action)
        || !install::eligible(db, &machine, Some(action)).unwrap()
        || install::installation_closed(db, machine.id, Some(action)).unwrap()
        || install::other_active_install(db, machine.id, Some(action)).unwrap()
        || preseed::validate_plan(db, &machine, &snapshot)
            .unwrap()
            .is_err()
    {
        return None;
    }
    Some(Plan {
        machine: machine.id,
        action,
        snapshot_digest: Sha256::digest(raw.as_bytes()).to_vec(),
    })
}

fn choice(db: &Connection, mac: &str) -> Choice {
    let (status, local): (String, String) = db
        .query_row(
            "SELECT status,local_boot_source FROM machines WHERE mac=?",
            [mac],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    if status == "configured" {
        if let Some(plan) = plan(db, mac) {
            let used: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM boot_sessions WHERE action_id=? AND selected_menu='install')
                     OR EXISTS(SELECT 1 FROM installations WHERE action_id=?1)",
                [plan.action],
                |row| row.get(0),
            ).unwrap();
            if !used {
                return Choice::Install(plan);
            }
        }
    }
    if matches!(local.as_str(), "manual" | "pxe") {
        Choice::Disk
    } else {
        Choice::Discovery
    }
}

fn offer(db: &mut Connection, mac: &str, peer: Ipv4Addr) -> Option<Attempt> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let Choice::Install(plan) = choice(&tx, mac) else {
        return None;
    };
    let token = crate::random_token().unwrap();
    tx.execute(
        "INSERT INTO boot_sessions(machine_id,action_id,mac,default_menu,token,client_ip)
         VALUES (?1,?2,?3,'fixture_bios_install',?4,?5)",
        params![plan.machine, plan.action, mac, token, peer.to_string()],
    )
    .unwrap();
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO fixture_bios_attempts(boot_id,snapshot_digest) VALUES (?,?)",
        params![id, plan.snapshot_digest],
    )
    .unwrap();
    tx.commit().unwrap();
    Some(Attempt { id, token })
}

fn binding(db: &Connection, attempt: &Attempt, mac: &str, peer: Ipv4Addr) -> Option<(Plan, bool)> {
    let actual = plan(db, mac)?;
    let (saved, selected) = db
        .query_row(
            "SELECT b.machine_id,b.action_id,f.snapshot_digest,b.selected_menu='install'
         FROM boot_sessions b JOIN fixture_bios_attempts f ON f.boot_id=b.id
         WHERE b.id=?1 AND b.token=?2 AND b.mac=?3 AND b.client_ip=?4
           AND b.default_menu='fixture_bios_install'",
            params![attempt.id, attempt.token, mac, peer.to_string()],
            |row| {
                let saved = Plan {
                    machine: row.get(0)?,
                    action: row.get(1)?,
                    snapshot_digest: row.get(2)?,
                };
                Ok((saved, row.get::<_, Option<bool>>(3)?.unwrap_or(false)))
            },
        )
        .optional()
        .unwrap()?;
    (saved == actual).then_some((saved, selected))
}

fn claim(db: &mut Connection, attempt: &Attempt, mac: &str, peer: Ipv4Addr) -> bool {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let Some((saved, false)) = binding(&tx, attempt, mac, peer) else {
        return false;
    };
    if choice(&tx, mac) != Choice::Install(saved) {
        return false;
    }
    let changed = tx
        .execute(
            "UPDATE boot_sessions SET selected_menu='install',selected_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND selected_menu IS NULL",
            [attempt.id],
        )
        .unwrap();
    tx.commit().unwrap();
    changed == 1
}

fn preseed_authorized(db: &Connection, attempt: &Attempt, mac: &str, peer: Ipv4Addr) -> bool {
    binding(db, attempt, mac, peer).is_some_and(|(_, selected)| selected)
}

#[test]
fn bios_design_separates_a_new_boot_from_a_preseed_retry() {
    let scratch = Scratch::new();
    let path = scratch.0.join("design.sqlite");
    let mut db = Connection::open(&path).unwrap();
    setup(&db);
    db.execute_batch(
        "CREATE TABLE fixture_bios_attempts(
            boot_id INTEGER PRIMARY KEY REFERENCES boot_sessions(id),
            snapshot_digest BLOB NOT NULL
         );",
    )
    .unwrap();

    assert_eq!(choice(&db, A), Choice::Disk);
    assert_eq!(choice(&db, B), Choice::Disk);
    let mut snapshot = json!({
        "distro": "debian", "codename": "trixie", "version_full": "13.7.0",
        "system_disk_path": "/dev/sda",
        "system_disk_identity": {"kind":"serial","value":"FIXTURE-A-ONLY","status":"valid"}
    });
    let write = |db: &Connection, mac, snapshot: &Value| {
        db.execute(
            "UPDATE machines SET status='configured',install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), mac],
        )
        .unwrap();
    };
    write(&db, A, &snapshot);
    assert!(offer(&mut db, A, CLIENT).is_none());
    assert_eq!(choice(&db, A), Choice::Disk);
    db.execute(
        "UPDATE machines SET local_boot_source='none' WHERE mac=?",
        [A],
    )
    .unwrap();
    assert_eq!(choice(&db, A), Choice::Discovery);
    db.execute(
        "UPDATE machines SET local_boot_source='manual' WHERE mac=?",
        [A],
    )
    .unwrap();
    println!("No explicit action: disk with local proof, discovery without it");

    let action_token = "a".repeat(64);
    db.execute(
        "INSERT INTO actions(machine_id,type,status,token)
         SELECT id,'install_only','pending',?1 FROM machines WHERE mac=?2",
        params![action_token, A],
    )
    .unwrap();
    let action = db.last_insert_rowid();
    snapshot["_pending_action_id"] = json!(action);
    let mut unproven = snapshot.clone();
    unproven["system_disk_identity"] = Value::Null;
    write(&db, A, &unproven);
    assert!(offer(&mut db, A, CLIENT).is_none());
    write(&db, B, &snapshot);
    assert!(offer(&mut db, B, CLIENT_B).is_none());
    assert_eq!(choice(&db, B), Choice::Disk);
    write(&db, A, &snapshot);
    let stale = offer(&mut db, A, CLIENT).unwrap();
    let mut changed_disk = snapshot.clone();
    changed_disk["system_disk_identity"]["value"] = json!("FIXTURE-SWAPPED");
    write(&db, A, &changed_disk);
    assert!(!claim(&mut db, &stale, A, CLIENT));
    write(&db, A, &snapshot);
    println!("Missing disk identity, a changed disk, and another target cannot claim A's action");

    let one = offer(&mut db, A, CLIENT).unwrap();
    let two = offer(&mut db, A, CLIENT).unwrap();
    assert!(!claim(&mut db, &one, B, CLIENT_B));
    assert!(!claim(&mut db, &one, A, CLIENT_B));
    assert!(!preseed_authorized(&db, &one, A, CLIENT));
    let start = Barrier::new(2);
    let compete = |attempt: &Attempt| {
        let mut connection = Connection::open(&path).unwrap();
        connection.busy_timeout(Duration::from_secs(3)).unwrap();
        start.wait();
        claim(&mut connection, attempt, A, CLIENT)
    };
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| compete(&one));
        let second = scope.spawn(|| compete(&two));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_ne!(first, second, "exactly one concurrent claim must win");
    let (winner, loser) = if first { (&one, &two) } else { (&two, &one) };
    assert!(!claim(&mut db, winner, A, CLIENT));
    assert!(offer(&mut db, A, CLIENT).is_none());
    assert_eq!(choice(&db, A), Choice::Disk);
    assert_eq!(choice(&db, B), Choice::Disk);
    println!("Concurrent boots: one claim accepted; a later boot returns to disk");

    assert!(!preseed_authorized(&db, loser, A, CLIENT));
    let foreign_token = Attempt {
        id: winner.id,
        token: loser.token.clone(),
    };
    assert!(!preseed_authorized(&db, &foreign_token, A, CLIENT));
    assert!(!preseed_authorized(&db, winner, A, CLIENT_B));
    assert!(!preseed_authorized(&db, winner, B, CLIENT_B));
    write(&db, A, &changed_disk);
    assert!(!preseed_authorized(&db, winner, A, CLIENT));
    write(&db, A, &snapshot);
    let fetch = |db: &mut Connection| {
        // A production implementation must check this binding inside the
        // preseed transaction, before opening or reusing an installation row.
        assert!(preseed_authorized(db, winner, A, CLIENT));
        let response = preseed::serve(db, Some(CLIENT), A, None).unwrap();
        assert_eq!(response.status_code().0, 200);
        let body = String::from_utf8(response.into_reader().into_inner()).unwrap();
        assert!(body.contains(&format!("'/dev/sda:{}'", STANDARD.encode("FIXTURE-A-ONLY"))));
        db.query_row(
            "SELECT id FROM installations WHERE action_id=?",
            [action],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
    };
    let installation = fetch(&mut db);
    assert_eq!(choice(&db, A), Choice::Discovery);
    assert!(offer(&mut db, A, CLIENT).is_none());
    assert_eq!(fetch(&mut db), installation);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM installations", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    println!(
        "Same claim: preseed retry uses the same installation, while a new boot chooses discovery"
    );

    assert_eq!(
        install::end(&mut db, true, A, &action_token, "success", false, None)
            .unwrap()
            .0,
        200
    );
    assert!(!preseed_authorized(&db, winner, A, CLIENT));
    assert_eq!(choice(&db, A), Choice::Disk);
    assert_eq!(choice(&db, B), Choice::Disk);
    println!("After success: both disks selected, and the previous preseed claim is closed");
}
