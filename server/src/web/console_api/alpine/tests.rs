// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{account, assert_error, get, Bench, JSON, ORIGIN, ROOT};
use crate::{
    alpine::{testing::image, version, versions, JOB, REMOVE},
    web::{access::Permission, testing::RoutingReply},
};
use serde_json::{json, Value};

const SERVICE: &str = "/admin/api/systems/service";
const PREPARE: &str = "/admin/api/systems/service/prepare";
const CONFIRMED: &str = r#"{"confirm":"Alpine"}"#;

fn bench() -> Bench {
    let bench = Bench::new();
    set_pxe(&bench, "off");
    bench
}

fn set_pxe(bench: &Bench, value: &str) {
    bench
        .database
        .open()
        .execute(
            "INSERT INTO settings(key,value) VALUES('pxe_enabled',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [value],
        )
        .unwrap();
}

fn job(bench: &Bench, kind: &str, status: &str, progress: i64, message: &str) {
    let db = bench.database.open();
    db.execute("DELETE FROM init_jobs", []).unwrap();
    db.execute(
        "INSERT INTO init_jobs(id,job_type,status,progress_percent,message) VALUES(5,?1,?2,?3,?4)",
        rusqlite::params![kind, status, progress, message],
    )
    .unwrap();
}

fn jobs(bench: &Bench, kind: &str) -> i64 {
    bench
        .database
        .open()
        .query_row(
            "SELECT COUNT(*) FROM init_jobs WHERE job_type=?1 AND status='pending'",
            [kind],
            |row| row.get(0),
        )
        .unwrap()
}

async fn send(bench: &Bench, user: &str, method: &str, path: &str, body: &str) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, path, &headers, body).await
}

#[tokio::test]
async fn letat_suit_la_tache_et_les_fichiers() {
    let bench = bench();
    let absent = get(&bench, ROOT, SERVICE).await;
    assert_eq!(
        absent,
        json!({
            "name": "Alpine",
            "version": version(),
            "previous_versions": [],
            "stored": false,
            "state": "absent",
            "progress": null,
            "message": null,
            "job": null,
            "operation": null,
            "size_bytes": 0,
            "actions": {
                "download": {"allowed": true, "reason": null},
                "delete": {"allowed": false, "reason": "Alpine n’est pas présente sur ce serveur."},
            },
        })
    );

    job(&bench, JOB, "running", 42, "Téléchargement d’Alpine");
    let running = get(&bench, ROOT, SERVICE).await;
    assert_eq!(running["state"], "preparing");
    assert_eq!(running["progress"], 42);
    assert_eq!(running["message"], "Téléchargement d’Alpine");
    assert_eq!(running["job"], "5");
    assert_eq!(running["operation"], "prepare");
    assert_eq!(running["actions"]["download"]["allowed"], false);

    job(&bench, JOB, "failed", 0, "Le réseau a coupé.");
    let failed = get(&bench, ROOT, SERVICE).await;
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["message"], "Le réseau a coupé.");
    assert_eq!(failed["actions"]["download"]["allowed"], true);

    job(&bench, REMOVE, "failed", 0, "Le retrait a été interrompu.");
    let failed = get(&bench, ROOT, SERVICE).await;
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["operation"], "remove");

    job(&bench, REMOVE, "success", 100, "Alpine est retirée.");
    assert_eq!(get(&bench, ROOT, SERVICE).await["state"], "absent");
}

#[tokio::test]
async fn une_image_verifiee_dit_si_elle_peut_partir() {
    let bench = bench();
    image(&bench.http_root(), version(), true);
    image(&bench.http_root(), "3.19.7", true);
    let ready = get(&bench, ROOT, SERVICE).await;
    assert_eq!(ready["state"], "ready");
    assert_eq!(ready["previous_versions"], json!(["3.19.7"]));
    assert_eq!(ready["stored"], true);
    assert!(ready["size_bytes"].as_u64().unwrap() > 0);
    assert_eq!(ready["actions"]["delete"], json!({"allowed": true, "reason": null}));

    set_pxe(&bench, "on");
    let retained = get(&bench, ROOT, SERVICE).await;
    let reason = retained["actions"]["delete"]["reason"].as_str().unwrap();
    assert!(reason.contains("Désactivez-le"), "{reason}");

    account(&bench, "lecture", &[Permission::ImagesRead]);
    let read = get(&bench, "lecture", SERVICE).await;
    assert_eq!(read["actions"], json!({"download": Value::Null, "delete": Value::Null}));

    // Un fichier laissé par un téléchargement interrompu ne vaut pas une image.
    std::fs::remove_file(versions(&bench.http_root()).join(version()).join("arm64/.alpine-ready")).unwrap();
    assert_eq!(get(&bench, ROOT, SERVICE).await["state"], "absent");
}

#[tokio::test]
async fn le_telechargement_se_demande_sans_pxe_et_une_seule_fois() {
    let bench = bench();
    for _ in 0..2 {
        let reply = send(&bench, ROOT, "POST", PREPARE, "{}").await;
        assert_eq!(reply.status, 202, "{}", reply.body);
    }
    assert_eq!(jobs(&bench, JOB), 1);
    assert_eq!(get(&bench, ROOT, SERVICE).await["state"], "pending");

    job(&bench, JOB, "failed", 0, "Le réseau a coupé.");
    assert_eq!(send(&bench, ROOT, "POST", PREPARE, "{}").await.status, 202);
    assert_eq!(jobs(&bench, JOB), 1);

    job(&bench, REMOVE, "pending", 0, "");
    assert_error(&send(&bench, ROOT, "POST", PREPARE, "{}").await, 409, "image_deleting");
    assert_eq!(jobs(&bench, JOB), 0);
}

#[tokio::test]
async fn le_retrait_exige_le_nom_et_pxe_desactive() {
    let bench = bench();
    assert_error(&send(&bench, ROOT, "DELETE", SERVICE, CONFIRMED).await, 409, "image_absent");
    image(&bench.http_root(), version(), true);
    for body in ["{}", r#"{"confirm":"alpine"}"#, r#"{"confirm":true}"#] {
        let reply = send(&bench, ROOT, "DELETE", SERVICE, body).await;
        assert_error(&reply, 422, "confirmation_required");
    }
    let unknown = send(&bench, ROOT, "DELETE", SERVICE, r#"{"confirm":"Alpine","force":true}"#).await;
    assert_error(&unknown, 422, "invalid_request");
    set_pxe(&bench, "on");
    assert_error(&send(&bench, ROOT, "DELETE", SERVICE, CONFIRMED).await, 409, "image_in_use");
    assert_eq!(jobs(&bench, REMOVE), 0);

    set_pxe(&bench, "off");
    for _ in 0..2 {
        let reply = send(&bench, ROOT, "DELETE", SERVICE, CONFIRMED).await;
        assert_eq!(reply.status, 202, "{}", reply.body);
    }
    assert_eq!(jobs(&bench, REMOVE), 1);
    let state = get(&bench, ROOT, SERVICE).await;
    assert_eq!(state["state"], "deleting");
    assert_eq!(state["actions"]["delete"]["allowed"], false);
}

#[tokio::test]
async fn les_actions_suivent_les_droits_sur_les_images() {
    let bench = bench();
    image(&bench.http_root(), version(), true);
    account(&bench, "lecture", &[Permission::ImagesRead]);
    account(&bench, "autre", &[Permission::DevicesRead]);
    account(&bench, "images", &[Permission::ImagesRead, Permission::ImagesEdit]);
    let refused = bench.send("GET", SERVICE, &bench.cookie("autre"), "").await;
    assert_error(&refused, 403, "forbidden");
    assert_error(&send(&bench, "lecture", "POST", PREPARE, "{}").await, 403, "forbidden");
    assert_error(&send(&bench, "lecture", "DELETE", SERVICE, CONFIRMED).await, 403, "forbidden");
    assert_eq!(send(&bench, "images", "DELETE", SERVICE, CONFIRMED).await.status, 202);
    assert_error(&send(&bench, ROOT, "PUT", SERVICE, "{}").await, 405, "method_not_allowed");
}
