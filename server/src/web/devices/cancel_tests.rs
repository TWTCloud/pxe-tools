// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::{
    install,
    web::{access, testing::database},
};

const MAC: &str = "02:00:00:00:00:07";

fn installed_device() -> Connection {
    let db = database();
    db.execute_batch(
        r#"INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
           INSERT INTO presets(id,name,distro,codename,admin_user_login) VALUES(1,'Ancien','debian','trixie','technique'),(2,'Nouveau','debian','trixie','technique');
           INSERT INTO machines(id,mac,hostname,status,boot_arch,preset_id,local_boot_source,install_config_json)
           VALUES(7,'02:00:00:00:00:07','srv-actuel','installed','amd64',1,'pxe','{"ansible_role":"web.yml"}');"#,
    )
    .unwrap();
    db
}

fn plan() -> Value {
    json!({
        "hostname": "srv-futur", "distro": "debian", "codename": "trixie", "version_full": "13.2.0",
        "system_disk_path": "/dev/sda",
        "system_disk_identity": {"kind": "serial", "value": "DEMO-01"}
    })
}

fn schedule_install(db: &mut Connection) -> i64 {
    let tx = db.transaction().unwrap();
    let action = record_plan(&tx, 7, "operator", Some(2), plan(), None, false).unwrap();
    tx.commit().unwrap();
    action
}

fn schedule_reinstall(db: &mut Connection) -> i64 {
    let tx = db.transaction().unwrap();
    let wipe = [json!({"name": "/dev/sda", "mode": "full"})];
    let action = record_reinstall(&tx, 7, "operator", Some(2), plan(), "installed", &wipe).unwrap();
    tx.commit().unwrap();
    action
}

type Row = (String, String, i64, String, String);

fn row(db: &Connection) -> Row {
    db.query_row(
        "SELECT status,hostname,preset_id,local_boot_source,install_config_json FROM machines WHERE id=7",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    )
    .unwrap()
}

fn next_boot(db: &mut Connection) -> String {
    let client = Some(Ipv4Addr::new(192, 0, 2, 27).into());
    crate::grub::serve(db, client, MAC, "amd64", None).unwrap();
    db.query_row(
        "SELECT default_menu FROM boot_sessions ORDER BY id DESC LIMIT 1",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn action_status(db: &Connection, action: i64) -> String {
    db.query_row("SELECT status FROM actions WHERE id=?1", [action], |row| {
        row.get(0)
    })
    .unwrap()
}

#[test]
fn cancelling_stops_the_next_boot_and_gives_the_device_back_as_it_was() {
    let mut db = installed_device();
    let before = row(&db);
    let action = schedule_install(&mut db);
    assert_eq!(next_boot(&mut db), "install");

    assert!(install::cancel_scheduled(&db, action).unwrap());

    assert_eq!(row(&db), before);
    assert_eq!(action_status(&db, action), "cancelled");
    assert_eq!(next_boot(&mut db), "local");
    let device = Device::get(&db, 7).unwrap().unwrap();
    assert!(schedule_allowed(&db, 7, &device, None).unwrap());
}

#[test]
fn cancelling_a_second_plan_restores_the_state_before_that_plan() {
    let mut db = installed_device();
    let before = row(&db);
    for _ in 0..2 {
        let action = schedule_install(&mut db);
        assert!(install::cancel_scheduled(&db, action).unwrap());
        assert_eq!(row(&db), before);
    }
}

#[test]
fn a_started_installation_is_no_longer_cancellable() {
    let mut db = installed_device();
    let action = schedule_install(&mut db);
    let machine = install::machine(&db, MAC, false).unwrap().unwrap();
    install::start_row(&db, &machine, Some(action)).unwrap();

    assert!(!install::cancel_scheduled(&db, action).unwrap());

    assert_eq!(row(&db).0, "installing");
    assert_eq!(action_status(&db, action), "pending");
}

#[test]
fn cancelling_before_the_preliminary_wipe_keeps_the_local_boot() {
    let mut db = installed_device();
    let before = row(&db);
    let action = schedule_reinstall(&mut db);
    assert_eq!(next_boot(&mut db), "wipe");

    assert!(install::cancel_scheduled(&db, action).unwrap());

    assert_eq!(row(&db), before);
    assert_eq!(next_boot(&mut db), "local");
}

#[test]
fn a_running_preliminary_wipe_is_no_longer_cancellable() {
    let mut db = installed_device();
    let action = schedule_reinstall(&mut db);
    db.execute("UPDATE wipes SET wipe_status='running'", [])
        .unwrap();

    assert!(!install::cancel_scheduled(&db, action).unwrap());
    assert_eq!(row(&db).0, "wiping");
}

#[test]
fn cancelling_a_deferred_installation_leaves_the_diagnostic_running() {
    let mut db = installed_device();
    db.execute("UPDATE machines SET status='testing'", [])
        .unwrap();
    let before = row(&db);
    let action = schedule_install(&mut db);
    db.execute("UPDATE machines SET status='testing'", [])
        .unwrap();

    assert!(install::cancel_scheduled(&db, action).unwrap());
    assert_eq!(row(&db), before);
}

#[test]
fn cancelling_after_the_diagnostic_does_not_bring_it_back() {
    let mut db = installed_device();
    db.execute("UPDATE machines SET status='testing'", [])
        .unwrap();
    let action = schedule_install(&mut db);

    assert!(install::cancel_scheduled(&db, action).unwrap());
    assert_eq!(row(&db).0, "tested");
}

#[test]
fn cancelling_after_the_preliminary_wipe_keeps_the_device_wiped() {
    let mut db = installed_device();
    let action = schedule_reinstall(&mut db);
    db.execute_batch(
        "UPDATE wipes SET wipe_status='success';
         UPDATE actions SET status='running';
         UPDATE machines SET status='configured',hostname='srv-futur',install_config_json=
           (SELECT json_extract(chain_install_config_json,'$.install_config') FROM wipes);",
    )
    .unwrap();

    assert!(install::cancel_scheduled(&db, action).unwrap());

    let (status, hostname, _, boot, _) = row(&db);
    assert_eq!(
        (status.as_str(), hostname.as_str(), boot.as_str()),
        ("wiped", "srv-actuel", "none")
    );
    assert_eq!(action_status(&db, action), "cancelled");
}

#[test]
fn a_plan_scheduled_before_the_update_returns_to_the_inventory() {
    let mut db = installed_device();
    let action = schedule_install(&mut db);
    db.execute(
        "UPDATE machines SET install_config_json=json_remove(install_config_json,'$._previous')",
        [],
    )
    .unwrap();

    assert!(install::cancel_scheduled(&db, action).unwrap());
    assert_eq!(row(&db).0, "discovered");
}

fn live_panel(db: &Connection, account: &Account) -> String {
    let device = Device::get(db, 7).unwrap().unwrap();
    inventory::live(db, 7, &device, account).unwrap().0
}

#[test]
fn the_device_page_offers_to_cancel_only_while_the_installation_waits() {
    let mut db = installed_device();
    let admin = access::account(&db, "operator", true).unwrap().unwrap();
    assert!(!live_panel(&db, &admin).contains("Annuler l’installation programmée"));

    let action = schedule_install(&mut db);

    let panel = live_panel(&db, &admin);
    assert!(panel.contains(&format!(
        r#"<form method="post" action="/actions/{action}/cancel"><button class="button--quiet">Annuler l’installation programmée</button></form>"#
    )));
    assert!(panel.contains(&format!(r#"href="/tasks/{action}">Voir le suivi</a>"#)));

    let machine = install::machine(&db, MAC, false).unwrap().unwrap();
    install::start_row(&db, &machine, Some(action)).unwrap();
    assert!(!live_panel(&db, &admin).contains("Annuler l’installation programmée"));
}

#[test]
fn only_accounts_that_can_deploy_see_the_cancel_button() {
    let mut db = installed_device();
    schedule_install(&mut db);
    // Lecture de l’inventaire (bit 0) et de l’activité (bit 8) seulement.
    db.execute(
        "INSERT INTO users(username,password_hash,is_admin,permissions,external,enabled) VALUES('lecteur','x',0,257,0,1)",
        [],
    )
    .unwrap();
    let reader = access::account(&db, "lecteur", false).unwrap().unwrap();

    let panel = live_panel(&db, &reader);
    assert!(panel.contains("Voir le suivi"));
    assert!(!panel.contains("Annuler l’installation programmée"));
}
