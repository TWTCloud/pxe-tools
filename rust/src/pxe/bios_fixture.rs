// SPDX-License-Identifier: LGPL-3.0-only

use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection};
use serde_json::json;
use std::{fs, net::Ipv4Addr, path::PathBuf, process::Command};

mod claim;
mod routing;

const A: &str = "02:00:00:00:00:0a";
const B: &str = "02:00:00:00:00:0b";
const CLIENT: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 10);
const RENDERER: &str = include_str!("../../../docker/worker/scripts/render-per-mac-pxelinux.sh");

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "pxe-bios-routing-{}",
            crate::random_token().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn render_menus(
    scratch: &Scratch,
    phase: &str,
    rust_guided: bool,
    loader: &str,
) -> (String, String) {
    // Run the production SQL, row validation and menu generation. The privileged
    // TFTP preparation, lock and publication blocks are outside this fixture.
    let (_, functions) = RENDERER.split_once("\nservice_boot() {").unwrap();
    let (functions, _) = functions.split_once("\n# The TFTP root").unwrap();
    let (_, rows) = RENDERER
        .split_once("\nsqlite3 -cmd '.timeout 5000' -json ")
        .unwrap();
    let (rows, _) = rows.split_once("\n# All rows and generated files").unwrap();
    let program =
        format!("service_boot() {{{functions}\nsqlite3 -cmd '.timeout 5000' -json {rows}");
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../docker/worker/scripts");
    let batch = scratch.0.join(phase);
    fs::create_dir(&batch).unwrap();
    let output = Command::new("/bin/sh")
        .args(["-eu", "-c", &program])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("DB_PATH", scratch.0.join("fixture.sqlite"))
        .env("BOOTSTRAP_SCRIPTS_DIR", worker)
        .env("PXELINUX_DIR", &batch)
        .env("PXE_RUST_GUIDED", if rust_guided { "1" } else { "0" })
        .env("BIOS_BOOTLOADER", loader)
        .env("batch", &batch)
        .env("ORCH_IP", "192.0.2.1")
        .env("PRESEED_ROUTE", "/pxe/preseed.cfg")
        .env("DEBIAN_ARCH", "amd64")
        .env("KERNEL_OPTS", "locale=C")
        .env("ALPINE_BOOT", "")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{phase}: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let read = |mac: &str| {
        fs::read_to_string(batch.join(format!("01-{}", mac.replace(':', "-")))).unwrap()
    };
    (read(A), read(B))
}

fn render(scratch: &Scratch, phase: &str, expected_a: &str) -> String {
    let (menu_a, menu_b) = render_menus(scratch, phase, false, "lpxelinux.0");
    let first = |menu: &str, expected: &str| {
        assert_eq!(
            menu.lines().find(|line| line.starts_with("DEFAULT ")),
            Some(format!("DEFAULT {expected}").as_str()),
            "{phase}"
        );
        if expected == "localboot" {
            assert!(menu.contains("LABEL localboot\n  MENU LABEL Démarrer sur le système installé\n  COM32 chain.c32\n  APPEND hd0"));
        }
    };
    first(&menu_a, expected_a);
    first(&menu_b, "localboot");
    println!("{phase}: A={expected_a}, B=localboot");
    menu_a
}

fn setup(db: &Connection) {
    db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
        .unwrap();
    db.execute_batch(
        "INSERT INTO settings(key,value) VALUES
         ('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');",
    )
    .unwrap();
    for (mac, name) in [(A, "cible-a"), (B, "cible-b")] {
        db.execute(
            "INSERT INTO machines(mac,hostname,status,local_boot_source)
             VALUES (?,?,'installed','manual')",
            params![mac, name],
        )
        .unwrap();
    }
}

#[test]
#[ignore = "fixture against the production shell renderer, needs sqlite3 and Python 3"]
fn bios_pxelinux_keeps_install_default_until_success() {
    let scratch = Scratch::new();
    let mut db = Connection::open(scratch.0.join("fixture.sqlite")).unwrap();
    setup(&db);
    render(&scratch, "initial", "localboot");

    let mut snapshot = json!({
        "distro": "debian", "codename": "trixie", "version_full": "13.7.0",
        "system_disk_path": "/dev/sda"
    });
    db.execute(
        "UPDATE machines SET status='configured',install_config_json=?1 WHERE mac=?2",
        params![snapshot.to_string(), A],
    )
    .unwrap();
    render(
        &scratch,
        "configured_without_action_or_disk_proof",
        "install",
    );
    let rejected = crate::preseed::serve(&mut db, Some(CLIENT), A, None).unwrap();
    assert_eq!(rejected.status_code().0, 422);
    println!("Preseed without disk identity: HTTP 422");

    let token = "a".repeat(64);
    db.execute(
        "INSERT INTO actions(machine_id,type,status,token)
         SELECT id,'install_only','pending',?1 FROM machines WHERE mac=?2",
        params![token, A],
    )
    .unwrap();
    let action = db.last_insert_rowid();
    snapshot["_pending_action_id"] = json!(action);
    snapshot["system_disk_identity"] =
        json!({"kind":"serial", "value":"FIXTURE-A-ONLY", "status":"valid"});
    db.execute(
        "UPDATE machines SET install_config_json=?1 WHERE mac=?2",
        params![snapshot.to_string(), A],
    )
    .unwrap();
    let armed = render(&scratch, "armed_for_a", "install");
    assert!(armed.contains(&format!("url=http://192.0.2.1/pxe/preseed.cfg?mac={A}")));
    assert!(!armed.contains(B));
    assert!(!armed.contains("/api/boot-selected"));

    let preseed = |db: &mut Connection| {
        let response = crate::preseed::serve(db, Some(CLIENT), A, None).unwrap();
        assert_eq!(response.status_code().0, 200);
        let body = String::from_utf8(response.into_reader().into_inner()).unwrap();
        assert!(body.contains(&format!("'/dev/sda:{}'", STANDARD.encode("FIXTURE-A-ONLY"))));
        db.query_row(
            "SELECT id, action_id, install_status FROM installations",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .unwrap()
    };
    let first_install = preseed(&mut db);
    assert_eq!(
        (first_install.1, first_install.2.as_str()),
        (action, "in_progress")
    );
    let machine = db
        .query_row(
            "SELECT status,local_boot_source FROM machines WHERE mac=?1",
            [A],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .unwrap();
    assert_eq!(
        (machine.0.as_str(), machine.1.as_str()),
        ("installing", "none")
    );
    let rerendered = render(&scratch, "after_first_preseed", "install");
    assert_eq!(armed, rerendered);
    assert_eq!(preseed(&mut db), first_install);
    let rows: i64 = db
        .query_row("SELECT COUNT(*) FROM installations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    println!("Repeated preseed: HTTP 200 on the same installation row");

    let (status, _) =
        crate::install::end(&mut db, true, A, &token, "success", false, None).unwrap();
    assert_eq!(status, 200);
    render(&scratch, "after_install_success", "localboot");
    let closed = crate::preseed::serve(&mut db, Some(CLIENT), A, None).unwrap();
    assert_eq!(closed.status_code().0, 404);
    println!("Preseed after success: HTTP 404");

    let mut legacy = Connection::open_in_memory().unwrap();
    setup(&legacy);
    snapshot
        .as_object_mut()
        .unwrap()
        .remove("_pending_action_id");
    legacy
        .execute(
            "UPDATE machines SET status='configured',install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), A],
        )
        .unwrap();
    let legacy_seed = crate::preseed::serve(&mut legacy, Some(CLIENT), A, None).unwrap();
    assert_eq!(legacy_seed.status_code().0, 200);
    let linked_action: Option<i64> = legacy
        .query_row("SELECT action_id FROM installations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(linked_action, None);
    println!("Legacy configured snapshot with disk proof: HTTP 200 without an explicit action");
}
