// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{account, assert_same_keys, get, Bench, ROOT};
use crate::web::{
    access::Permission,
    testing::{debian_media, DatabaseFile, INSTALLABLE},
};
use serde_json::{json, Value};

#[tokio::test]
async fn accueil_selon_les_droits() {
    debian_media();
    let bench = Bench::new();
    let db = bench.database.open();
    db.execute_batch(INSTALLABLE).unwrap();
    db.execute_batch(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('pxe_interface','eth0'),('wizard_completed','1');
         INSERT INTO init_jobs(job_type,status,created_at)
           VALUES('bootstrap:refresh_catalog_v2','pending',datetime('now','-1 hour'));",
    )
    .unwrap();

    let home = get(&bench, ROOT, "/admin/api/home").await;
    assert_same_keys(&home, include_str!("../../../../../console/contract/home.json"));
    assert_eq!(home["setup"]["page"], "/reglages/demarrage-reseau");

    account(&bench, "appareils", &[Permission::DevicesRead]);
    let limited = get(&bench, "appareils", "/admin/api/home").await;
    for part in ["network", "worker", "setup", "images"] {
        assert_eq!(limited[part], Value::Null, "{part}");
    }
}

#[test]
fn la_preparation_apres_l_assistant() {
    let database = DatabaseFile::new("");
    let db = database.open();
    let state = || super::preparation(&db).unwrap();
    assert_eq!(state(), Value::Null);

    db.execute_batch(&format!(
        "INSERT INTO settings(key,value) VALUES('{}','{{}}');
         INSERT INTO init_jobs(id,job_type,status) VALUES(8,'{}','pending');
         INSERT INTO init_jobs(id,job_type,status,progress_percent) VALUES(7,'{}','running',42);",
        crate::web::DEFERRED_NETWORK,
        crate::web::ACTIVATE_PXE,
        crate::alpine::JOB,
    ))
    .unwrap();
    assert_eq!(state(), json!({"step": "alpine", "failed": false, "progress": 42, "job": 7}));
    db.execute("UPDATE init_jobs SET status='failed' WHERE id=7", []).unwrap();
    assert_eq!(state()["failed"], true);
    db.execute("UPDATE init_jobs SET status='success' WHERE id=7", []).unwrap();
    assert_eq!(state(), json!({"step": "activation", "failed": false, "progress": null, "job": 8}));
    db.execute("UPDATE init_jobs SET status='failed' WHERE id=8", []).unwrap();
    assert_eq!(state()["failed"], true);
}
