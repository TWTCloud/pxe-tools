// SPDX-License-Identifier: LGPL-3.0-only

use super::{render_menus, setup, Scratch, A, B, CLIENT};
use crate::{handle, install, PxeRequest, Routes, BIOS_CONFIG};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{fs, io, net::Ipv4Addr, path::Path, sync::Barrier, thread};
use tiny_http::Method;

const CLIENT_B: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 11);

fn request(config: &Path, uri: &str, peer: Ipv4Addr, method: Method) -> (u16, String) {
    let mut body = io::empty();
    let mut request = PxeRequest {
        uri: uri.to_owned(),
        method,
        headers: Vec::new(),
        body: &mut body,
        network: None,
    };
    let response = handle(
        &mut request,
        &Routes::Guided(config),
        &Default::default(),
        Some(peer.into()),
    )
    .unwrap();
    let code = response.status_code().0;
    if uri.starts_with(BIOS_CONFIG) && code == 200 {
        assert!(response.headers().iter().any(|header| header
            .field
            .as_str()
            .as_str()
            .eq_ignore_ascii_case("Cache-Control")
            && header.value.as_str() == "no-store"));
    }
    (
        code,
        String::from_utf8(response.into_reader().into_inner()).unwrap(),
    )
}

fn local_path(url: &str) -> String {
    let (_, route) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    format!("/{route}")
}

fn boot_default(menu: &str, fragment: &str) -> String {
    // This is the parser rule we rely on for lpxelinux INCLUDE, not a firmware run.
    menu.lines()
        .chain(fragment.lines())
        .filter_map(|line| line.strip_prefix("DEFAULT "))
        .last()
        .unwrap()
        .to_owned()
}

#[test]
#[ignore = "renders with the production shell generator, needs sqlite3 and Python 3"]
fn bios_routes_claim_once_and_allow_the_winning_preseed_retry() {
    let scratch = Scratch::new();
    let path = scratch.0.join("fixture.sqlite");
    let config = scratch.0.join("db.conf");
    let db = Connection::open(&path).unwrap();
    fs::write(&config, json!({"driver":"sqlite","path":path}).to_string()).unwrap();
    setup(&db);
    db.execute(
        "INSERT INTO settings(key,value) VALUES('pxe_enabled','on')",
        [],
    )
    .unwrap();
    for (mac, peer) in [(A, CLIENT), (B, CLIENT_B)] {
        let inventory = json!({
            "boot_mac":mac,"discovery_ip":peer.to_string(),"inventory":{"boot_mode":"BIOS"}
        });
        db.execute(
            "UPDATE machines SET inventory_json=? WHERE mac=?",
            params![inventory.to_string(), mac],
        )
        .unwrap();
    }
    let (initial_a, initial_b) = render_menus(&scratch, "guided_initial", true, "lpxelinux.0");
    assert_eq!(boot_default(&initial_a, ""), "localboot");
    assert_eq!(boot_default(&initial_b, ""), "localboot");
    assert!(initial_a.contains("COM32 chain.c32"));

    let mut snapshot = json!({
        "distro":"debian","codename":"trixie","version_full":"13.7.0",
        "system_disk_path":"/dev/sda",
        "system_disk_identity":{"kind":"serial","value":"FIXTURE-A-ONLY","status":"valid"}
    });
    let configure = |mac, snapshot: &Value| {
        db.execute(
            "UPDATE machines SET status='configured',install_config_json=? WHERE mac=?",
            params![snapshot.to_string(), mac],
        )
        .unwrap();
    };
    configure(A, &snapshot);
    let (armed_a, _) = render_menus(&scratch, "guided_configured", true, "lpxelinux.0");
    let include = armed_a
        .lines()
        .find_map(|line| line.strip_prefix("INCLUDE "))
        .unwrap();
    let route_a = local_path(include);
    assert_eq!(route_a, format!("{BIOS_CONFIG}?mac={A}"));
    let get = |uri: &str, peer| request(&config, uri, peer, Method::Get);
    assert_eq!(
        boot_default(&armed_a, &get(&route_a, CLIENT).1),
        "localboot"
    );
    let unbound = format!("/pxe/preseed.cfg?mac={A}");
    assert_eq!(get(&unbound, CLIENT).0, 404);
    let (legacy_loader_a, _) = render_menus(&scratch, "legacy_loader", true, "pxelinux.0");
    assert_eq!(boot_default(&legacy_loader_a, ""), "localboot");
    assert!(!legacy_loader_a.contains("INCLUDE "));
    println!("Actual BIOS menu: disk without an action, including on the non-HTTP loader");

    let secret = "a".repeat(64);
    db.execute(
        "INSERT INTO actions(machine_id,type,status,token)
         SELECT id,'install_only','pending',?1 FROM machines WHERE mac=?2",
        params![secret, A],
    )
    .unwrap();
    let action = db.last_insert_rowid();
    snapshot["_pending_action_id"] = json!(action);
    let mut no_disk = snapshot.clone();
    no_disk["system_disk_identity"] = Value::Null;
    configure(A, &no_disk);
    assert_eq!(
        boot_default(&armed_a, &get(&route_a, CLIENT).1),
        "localboot"
    );
    configure(A, &snapshot);
    configure(B, &snapshot);
    let (_, armed_b) = render_menus(&scratch, "guided_two_configured", true, "lpxelinux.0");
    let route_b = format!("{BIOS_CONFIG}?mac={B}");
    assert_eq!(
        boot_default(&armed_b, &get(&route_b, CLIENT_B).1),
        "localboot"
    );
    assert_eq!(
        boot_default(&armed_a, &get(&route_a, CLIENT_B).1),
        "localboot"
    );
    assert_eq!(request(&config, &route_a, CLIENT, Method::Head).0, 404);

    let barrier = Barrier::new(2);
    let request_a = || {
        barrier.wait();
        get(&route_a, CLIENT)
    };
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(request_a);
        let second = scope.spawn(request_a);
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!((first.0, second.0), (200, 200));
    let (winner, loser) = if boot_default(&armed_a, &first.1) == "install" {
        (first.1, second.1)
    } else {
        (second.1, first.1)
    };
    assert_eq!(boot_default(&armed_a, &winner), "install");
    assert_eq!(boot_default(&armed_a, &loser), "localboot");
    assert_eq!(
        boot_default(&armed_a, &get(&route_a, CLIENT).1),
        "localboot"
    );
    let preseed = local_path(
        winner
            .split_whitespace()
            .find_map(|part| part.strip_prefix("url="))
            .unwrap(),
    );
    assert!(preseed.starts_with(&format!("/pxe/preseed.cfg?mac={A}&bios_token=")));
    assert!(!preseed.contains(&secret));
    assert_eq!(get(&unbound, CLIENT).0, 404);
    assert_eq!(get(&preseed, CLIENT_B).0, 404);
    let sessions: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM boot_sessions WHERE action_id=? AND selected_menu='install'",
            [action],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sessions, 1);
    println!("Actual HTTP handler: one out of two requests claims the installer; the other keeps the disk");

    let mut changed = snapshot.clone();
    changed["system_disk_identity"]["value"] = json!("FIXTURE-SWAPPED");
    configure(A, &changed);
    assert_eq!(get(&preseed, CLIENT).0, 404);
    configure(A, &snapshot);
    for _ in 0..2 {
        let (code, data) = get(&preseed, CLIENT);
        assert_eq!(code, 200);
        assert!(data.contains(&format!("'/dev/sda:{}'", STANDARD.encode("FIXTURE-A-ONLY"))));
    }
    let rows: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM installations WHERE action_id=?",
            [action],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 1);
    let (running, _) = render_menus(&scratch, "guided_installing", true, "lpxelinux.0");
    assert_eq!(
        boot_default(&running, &get(&route_a, CLIENT).1),
        "discovery"
    );
    println!("Only the winning token can fetch the same preseed again; new boots keep discovery during install");

    let mut callback = Connection::open(&path).unwrap();
    assert_eq!(
        install::end(&mut callback, true, A, &secret, "success", false, None)
            .unwrap()
            .0,
        200
    );
    let (done_a, done_b) = render_menus(&scratch, "guided_completed", true, "lpxelinux.0");
    assert_eq!(boot_default(&done_a, &get(&route_a, CLIENT).1), "localboot");
    assert_eq!(
        boot_default(&done_b, &get(&route_b, CLIENT_B).1),
        "localboot"
    );
    assert_eq!(get(&preseed, CLIENT).0, 404);
    println!("After success both machines use the disk and the old preseed is closed");

    // A separate UEFI action keeps its existing guided routes and retry behavior.
    let uefi_inventory = json!({
        "boot_mac":B,"discovery_ip":CLIENT_B.to_string(),"inventory":{"boot_mode":"UEFI"}
    });
    db.execute(
        "UPDATE machines SET inventory_json=? WHERE mac=?",
        params![uefi_inventory.to_string(), B],
    )
    .unwrap();
    db.execute(
        "INSERT INTO actions(machine_id,type,status,token)
         SELECT id,'install_only','pending',?1 FROM machines WHERE mac=?2",
        params!["b".repeat(64), B],
    )
    .unwrap();
    snapshot["_pending_action_id"] = json!(db.last_insert_rowid());
    snapshot["system_disk_identity"]["value"] = json!("FIXTURE-B-ONLY");
    configure(B, &snapshot);
    assert_eq!(
        boot_default(&done_b, &get(&route_b, CLIENT_B).1),
        "localboot"
    );
    let (code, grub) = get(&format!("/pxe/grub.cfg?mac={B}&arch=amd64"), CLIENT_B);
    assert_eq!(code, 200);
    let (_, args) = grub.split_once("/api/boot-selected?").unwrap();
    let args = args.split('"').next().unwrap();
    assert_eq!(get(&format!("/api/boot-selected?{args}"), CLIENT_B).0, 200);
    let uefi_preseed = format!("/pxe/preseed.cfg?mac={B}");
    for _ in 0..2 {
        assert_eq!(get(&uefi_preseed, CLIENT_B).0, 200);
    }
    println!("UEFI still records its GRUB choice and retries its existing guided preseed route");
}
