// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT,
};
use crate::{web::access::Permission, worker::bootstrap::APPLY_NETWORK};

fn bench() -> Bench {
    let bench = Bench::new();
    let db = bench.database.open();
    db.execute(
        "INSERT INTO init_jobs(id,job_type,status,progress_percent,message,log,started_at,ended_at,updated_at)
         VALUES(9,?1,'failed',40,'La configuration n’a pas été appliquée.',
                'Échec de l’application du réseau PXE · interface absente',
                '2026-12-17 09:00:00','2026-12-17 09:01:00','2026-12-17 09:01:00')",
        [APPLY_NETWORK],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO init_jobs(id,job_type,status,created_at)
           VALUES(12,'bootstrap:refresh_catalog_v2','pending',datetime('now','-1 hour'));
         INSERT INTO init_jobs(id,job_type,status) VALUES(13,'bootstrap:build_grub','failed');",
    )
    .unwrap();
    bench
}

async fn retry(bench: &Bench, user: &str, job: i64) -> crate::web::testing::RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench
        .send("POST", &format!("/admin/api/jobs/{job}/retry"), &headers, "{}")
        .await
}

#[tokio::test]
async fn les_taches_suivent_leurs_droits() {
    let bench = bench();
    let list = get(&bench, ROOT, "/admin/api/jobs").await;
    assert_same_keys(&list, include_str!("../../../../../console/contract/jobs.json"));
    assert_eq!(list["items"][0]["id"], "12");
    let failed = get(&bench, ROOT, "/admin/api/jobs?filter=failed").await;
    assert_eq!(failed["items"].as_array().unwrap().len(), 2);

    let detail = get(&bench, ROOT, "/admin/api/jobs/9").await;
    assert_same_keys(&detail, include_str!("../../../../../console/contract/job.json"));
    assert_eq!(detail["network"]["failure"], "interface absente");
    assert_eq!(detail["retryable"], false);

    account(&bench, "lecture", &[Permission::JobsRead]);
    let refused = bench.send("GET", "/admin/api/jobs/9", &bench.cookie("lecture"), "").await;
    assert_error(&refused, 403, "forbidden");
    assert_error(&retry(&bench, "lecture", 13).await, 403, "forbidden");
}

#[tokio::test]
async fn qui_gere_les_images_suit_l_import_d_un_media() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO init_jobs(id,job_type,status) VALUES
               (20,'media:prepare:rhel','running'),(21,'media:prepare','failed'),(22,'media:prepare','failed');
             INSERT INTO settings(key,value) VALUES('windows_media_job_21','{\"kind\":\"winpe\",\"source\":\"Server\"}');",
        )
        .unwrap();
    account(&bench, "images", &[Permission::ImagesRead, Permission::ImagesEdit]);
    account(&bench, "lecture", &[Permission::ImagesRead, Permission::JobsRead]);
    for (user, job, status) in [
        ("images", 20, 200),
        ("images", 21, 200),
        ("images", 22, 403),
        ("images", 9, 403),
        ("lecture", 20, 403),
    ] {
        let path = format!("/admin/api/jobs/{job}");
        let reply = bench.send("GET", &path, &bench.cookie(user), "").await;
        assert_eq!(reply.status, status, "{user} {job}: {}", reply.body);
    }
    assert_error(&retry(&bench, "images", 20).await, 403, "forbidden");
}

#[tokio::test]
async fn seule_une_tache_relancable_repart() {
    let bench = bench();
    assert_error(&retry(&bench, ROOT, 9).await, 409, "refused");
    assert_error(&retry(&bench, ROOT, 99).await, 404, "not_found");
    let reply = retry(&bench, ROOT, 13).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let status: String = bench
        .database
        .open()
        .query_row("SELECT status FROM init_jobs WHERE id=13", [], |row| row.get(0))
        .unwrap();
    assert_eq!(status, "pending");
}

#[tokio::test]
async fn un_conflit_git_mene_au_modele() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO init_jobs(id,job_type,status) VALUES(14,'preset:push_github:3','needs_confirmation');",
        )
        .unwrap();
    assert_eq!(get(&bench, ROOT, "/admin/api/jobs/14").await["preset"], "3");
    account(&bench, "journaux", &[Permission::Logs]);
    let detail = get(&bench, "journaux", "/admin/api/jobs/14").await;
    assert_eq!(detail["preset"], serde_json::Value::Null);
}
