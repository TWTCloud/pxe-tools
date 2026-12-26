// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{account, assert_same_keys, get, Bench, ROOT};
use crate::web::{
    access::Permission,
    testing::{debian_media, INSTALLABLE},
};
use serde_json::Value;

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
