// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::web::testing::{database, html, DatabaseFile};

const READY: &str = r#"
    INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
    INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64',
      '{"disks":[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#;

fn device_with(change: &str) -> Connection {
    let db = database();
    db.execute_batch(READY).unwrap();
    db.execute_batch(change).unwrap();
    db
}

fn reasons(db: &Connection) -> Vec<&'static str> {
    let device = Device::get(db, 7).unwrap().unwrap();
    readiness::device(db, 7, &device, None)
        .unwrap()
        .into_iter()
        .map(|blocker| blocker.reason)
        .collect()
}

#[test]
fn a_ready_device_has_no_blocker() {
    assert!(reasons(&device_with("")).is_empty());
}

#[test]
fn each_cause_has_its_own_message() {
    for (change, expected) in [
        (
            "UPDATE settings SET value='off' WHERE key='pxe_enabled'",
            "Le démarrage réseau est désactivé",
        ),
        (
            "INSERT INTO init_jobs(job_type,status) VALUES('bootstrap:auto_refresh_catalog_v2','running')",
            "Le catalogue des images est en cours d’actualisation",
        ),
        (
            "UPDATE machines SET rescue_mode=1",
            "L’appareil est en mode récupération",
        ),
        (
            "INSERT INTO actions(machine_id,type,status,token) VALUES(7,'install_only','pending','jeton')",
            "Une opération est déjà programmée ou en cours",
        ),
        (
            "UPDATE machines SET status='unknown'",
            "L’inventaire de l’appareil n’est pas terminé",
        ),
        (
            "UPDATE machines SET status='failed'",
            "La dernière opération a échoué",
        ),
        (
            "UPDATE machines SET status='configured'",
            "L’état de l’appareil indique une opération",
        ),
    ] {
        let reasons = reasons(&device_with(change));
        assert_eq!(reasons.len(), 1, "{change}: {reasons:?}");
        assert!(reasons[0].starts_with(expected), "{reasons:?}");
    }
}

#[test]
fn several_causes_are_all_reported() {
    let db = device_with(
        "UPDATE settings SET value='off' WHERE key='pxe_enabled'; UPDATE machines SET rescue_mode=1;",
    );
    assert_eq!(reasons(&db).len(), 2);
}

#[test]
fn the_form_explains_what_is_missing_and_cannot_be_sent() {
    let db = device_with("UPDATE settings SET value='off' WHERE key='pxe_enabled'");
    let device = Device::get(&db, 7).unwrap().unwrap();

    let page = html(install_form(&db, 7, &device, false, &Draft::default()).unwrap());

    assert!(page.contains("Le démarrage réseau est désactivé"));
    assert!(page.contains(r#"href="/settings/network">Activer le réseau PXE</a>"#));
    assert!(page.contains("Aucune image Debian amd64 n’est prête"));
    assert!(page.contains("Aucun modèle Debian guidé"));
    assert!(page.contains(r#"<button class="button--danger" disabled>Programmer l’installation"#));
}

#[test]
fn a_device_without_architecture_gets_a_page_of_the_console() {
    let db = device_with("UPDATE machines SET boot_arch=NULL");
    let device = Device::get(&db, 7).unwrap().unwrap();
    for reply in [
        install_form(&db, 7, &device, false, &Draft::default()).unwrap(),
        advanced::form(&db, 7, &device, false).unwrap(),
    ] {
        let page = html(reply);
        assert!(page.contains("<!doctype html>") || page.contains("<!DOCTYPE html>"));
        assert!(page.contains("L’architecture de l’appareil est inconnue"));
        assert!(page.contains(r##"href="/admin/inventaire/7#operations""##));
    }
}

#[test]
fn a_diagnostic_in_progress_still_allows_a_deferred_installation() {
    let db = device_with(
        "UPDATE machines SET status='testing';
         INSERT INTO actions(id,machine_id,type,status,token) VALUES(4,7,'disktest','running','jeton');
         INSERT INTO disk_tests(id,machine_id,action_id,job_status,jobs_json) VALUES(5,7,4,'running','[]');",
    );
    let device = Device::get(&db, 7).unwrap().unwrap();
    let page = html(install_form(&db, 7, &device, false, &Draft::default()).unwrap());
    assert!(page.contains("after_diagnostic"));
    assert!(!page.contains("Une opération est déjà programmée"));
}

#[test]
fn sending_the_form_reports_the_exact_cause() {
    let file = DatabaseFile::new(READY);
    file.open()
        .execute_batch("UPDATE settings SET value='off' WHERE key='pxe_enabled'")
        .unwrap();
    let form = b"hostname=srv-demo&disk=/dev/sda:DEMO-01&image=1&preset=1&confirm=yes";

    let reply = schedule(&file.0, 7, form, "operator", false).unwrap();

    assert_eq!(reply.status(), StatusCode::CONFLICT);
    let page = html(reply);
    assert!(page.contains("Le démarrage réseau est désactivé"));
    assert!(!page.contains("diagnostic actif"));
}
