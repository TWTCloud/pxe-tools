// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT,
};
use crate::web::{access::Permission, testing::RoutingReply};
use serde_json::{json, Value};

const API: &str = "/admin/api";

// Une installation en échec, un inventaire sans action et une tâche du serveur.
const HISTORY: &str = "
    INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','failed');
    INSERT INTO actions(id,machine_id,type,status,token,created_by,ended_at)
      VALUES(3,7,'install_only','failed','jeton','racine','2026-12-17 14:40:00');
    INSERT INTO installations(id,machine_id,action_id,install_status,install_log)
      VALUES(5,7,3,'failed','miroir injoignable');
    INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint)
      VALUES(7,3,'info','Démarrage','dhcp_request_install'),
            (7,3,'error','Le miroir n’a pas répondu',NULL);
    INSERT INTO discoveries(id,machine_id,started_at,ended_at,discovery_status)
      VALUES(4,7,'2026-12-17 10:00:00','2026-12-17 10:02:00','success');
    INSERT INTO init_jobs(job_type,status) VALUES('bootstrap:refresh_catalog_v2','success');";

fn bench(sql: &str) -> Bench {
    let bench = Bench::new();
    bench.database.open().execute_batch(sql).unwrap();
    bench
}

async fn post(bench: &Bench, user: &str, path: &str, body: Value) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench
        .send("POST", &format!("{API}{path}"), &headers, &body.to_string())
        .await
}

fn answer(reply: &RoutingReply) -> Value {
    assert_eq!(reply.status, 200, "{}", reply.body);
    serde_json::from_str(&reply.body).unwrap()
}

#[tokio::test]
async fn activite_contient_les_inventaires() {
    let bench = bench(HISTORY);
    let list = get(&bench, ROOT, "/admin/api/activity").await;
    assert_same_keys(&list, include_str!("../../../../../console/contract/activity.json"));
    let sources: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["source"].as_str().unwrap())
        .collect();
    assert_eq!(sources, ["action", "inventory"]);

    let inventories = get(&bench, ROOT, "/admin/api/activity?type=inventory").await;
    assert_eq!(inventories["items"].as_array().unwrap().len(), 1);
    assert_eq!(inventories["items"][0]["kind"], "inventory");

    let failed = get(&bench, ROOT, "/admin/api/activity?status=failed&device=7&q=demo").await;
    assert_eq!(failed["items"][0]["id"], "3");
}

#[tokio::test]
async fn le_suivi_explique_l_echec() {
    let bench = bench(HISTORY);
    let action = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_same_keys(&action, include_str!("../../../../../console/contract/action.json"));
    assert_eq!(action["failure"]["step"], "grub_config_served_install");
    assert_eq!(action["failure"]["reported"], "Le miroir n’a pas répondu");
    assert_eq!(action["failure"]["partitioning_reported"], false);
    assert_eq!(action["failure"]["disk_erased"], false);
    assert_eq!(action["downloads"], json!(["install"]));
    assert_eq!(action["actions"]["reschedule"], "install");

    let reply = bench.send("GET", "/admin/api/actions/99", &bench.cookie(ROOT), "").await;
    assert_error(&reply, 404, "not_found");
}

#[tokio::test]
async fn le_journal_anaconda_arrive_dans_le_suivi_et_le_telechargement_existants() {
    let bench = bench(HISTORY);
    let token = "b".repeat(64);
    let mut db = bench.database.open();
    db.execute_batch(r#"
        UPDATE machines SET status='installing',install_config_json='{"linux_deployment":{"source":{"Rpm":{"distro":"rocky","version":"9"}}}}' WHERE id=7;
        UPDATE installations SET install_log=NULL,install_status='in_progress' WHERE id=5;
        UPDATE actions SET status='running' WHERE id=3;"#).unwrap();
    db.execute("UPDATE actions SET token=? WHERE id=3", [&token])
        .unwrap();
    let mac: String = db
        .query_row("SELECT mac FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap();
    let (status, _) = crate::install::end(&mut db, true, &mac, &token, crate::install::EndReport {
        status: "failed",
        anaconda_log: Some("[anaconda.log]\nERROR Dépôt indisponible\x1b\npassword: exemple\n$6$essai$empreinte"),
        ..Default::default()
    }).unwrap();
    assert_eq!(status, 200);
    crate::install::recompute(&db, 3).unwrap();
    let action = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_eq!(action["outcome"], "failed");
    assert_eq!(action["downloads"], json!(["install"]));
    let journal = bench
        .send("GET", "/actions/3/log/install", &bench.cookie(ROOT), "")
        .await;
    assert_eq!(journal.status, 200);
    assert_eq!(journal.body, "[anaconda.log]\nERROR Dépôt indisponible");
}

#[tokio::test]
async fn un_jalon_se_lit_par_son_seul_motif() {
    let bench = bench(HISTORY);
    for (message, motif) in [
        (r#"checkpoint:ansible_finished {"error":"rôle introuvable","returncode":-1}"#, json!("rôle introuvable")),
        (r#"checkpoint:ansible_finished {"returncode":2}"#, Value::Null),
        ("checkpoint:wipe_disks_done", Value::Null),
    ] {
        bench
            .database
            .open()
            .execute(
                "INSERT INTO machine_events(machine_id,action_id,level,message) VALUES(7,3,'error',?1)",
                [message],
            )
            .unwrap();
        let action = get(&bench, ROOT, "/admin/api/actions/3").await;
        assert_eq!(action["failure"]["reported"], motif, "{message}");
        let list = get(&bench, ROOT, "/admin/api/activity").await;
        assert_eq!(list["items"][0]["message"], motif, "{message}");
    }
}

#[tokio::test]
async fn annuler_une_installation_programmee_une_seule_fois() {
    let bench = bench(
        "INSERT INTO machines(id,mac,status) VALUES(7,'02:00:00:00:00:07','configured');
         INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'install_only','pending','jeton');",
    );
    account(&bench, "lecture", &[Permission::ActivityRead]);
    let refused = post(&bench, "lecture", "/actions/3/cancel", json!({})).await;
    assert_error(&refused, 403, "forbidden");

    let scheduled = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_eq!(scheduled["actions"]["cancel"], true);
    assert_eq!(scheduled["actions"]["close"], false);

    let cancelled = answer(&post(&bench, ROOT, "/actions/3/cancel", json!({})).await);
    assert_same_keys(&cancelled, include_str!("../../../../../console/contract/action-cancel.json"));
    assert_eq!(cancelled["device_status"], "discovered");

    let again = post(&bench, ROOT, "/actions/3/cancel", json!({})).await;
    assert_error(&again, 409, "refused");
}

#[tokio::test]
async fn cloturer_demande_une_confirmation_et_le_droit() {
    let bench = bench(
        "INSERT INTO machines(id,mac,status,install_config_json) VALUES(7,'02:00:00:00:00:07','installing','{}');
         INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'install_only','running','jeton');
         INSERT INTO installations(id,machine_id,action_id,install_status) VALUES(5,7,3,'in_progress');",
    );
    account(&bench, "lecture", &[Permission::ActivityRead, Permission::Deploy]);
    let refused = post(&bench, "lecture", "/actions/3/close", json!({"confirm": true})).await;
    assert_error(&refused, 403, "forbidden");
    let unconfirmed = post(&bench, ROOT, "/actions/3/close", json!({})).await;
    assert_error(&unconfirmed, 422, "confirmation_required");

    let closed = answer(&post(&bench, ROOT, "/actions/3/close", json!({"confirm": true})).await);
    assert_same_keys(&closed, include_str!("../../../../../console/contract/action-close.json"));
    assert_eq!(closed["outcome_unknown"], true);

    let tracked = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_eq!(tracked["outcome"], "closed");
    let listed = get(&bench, ROOT, "/admin/api/activity?status=closed").await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    let again = post(&bench, ROOT, "/actions/3/close", json!({"confirm": true})).await;
    assert_error(&again, 409, "refused");
}

#[tokio::test]
async fn un_effacement_dit_ou_en_est_chaque_disque() {
    let bench = bench(
        r#"INSERT INTO machines(id,mac,hostname,status) VALUES(5,'02:00:00:00:00:05','atelier-05','wiping');
           INSERT INTO actions(id,machine_id,type,status,token) VALUES(14,5,'wipe_only','running','jeton');
           INSERT INTO wipes(id,machine_id,action_id,disks_json,wipe_mode,wipe_status)
             VALUES(2,5,14,'[{"name":"/dev/sda","mode":"full"},{"name":"/dev/sdb","mode":"partial"},{"name":"/dev/sdc","mode":"full"}]','mixed','running');"#,
    );
    let shown = |tracked: &Value| -> Vec<Value> {
        let disks = tracked["disks"].as_array().unwrap();
        disks.iter().map(|disk| json!([disk["disk"], disk["mode"], disk["percent"]])).collect()
    };
    let waiting = get(&bench, ROOT, "/admin/api/actions/14").await;
    assert_eq!(
        shown(&waiting),
        [
            json!(["/dev/sda", "Effacement complet", null]),
            json!(["/dev/sdb", "Effacement rapide", null]),
            json!(["/dev/sdc", "Effacement complet", null]),
        ]
    );

    // Le deuxième disque a changé de nom depuis l’inventaire.
    let log = "[10:00:00] Wipe job #2 démarré (3 disque(s))
[10:00:01] Disque /dev/sda (mode=full) : 1000 MB
[10:00:02]   Type : HDD
[10:00:12]     full (/dev/sda) : 500 / 1000 MB (50%)
[10:00:22]   ✓ Wipe complet terminé sur /dev/sda
[10:00:23] Disque /dev/sdd (mode=partial) : 64000 MB
[10:00:33]     partial-start (/dev/sdd) : 10240 / 10240 MB (100%)
[10:00:43]     partial-end (/dev/sdd) : 2048 / 4096 MB (50%)
";
    bench.database.open().execute("UPDATE wipes SET log=?1 WHERE id=2", [log]).unwrap();
    let running = get(&bench, ROOT, "/admin/api/actions/14").await;
    let percents: Vec<_> = shown(&running).iter().map(|disk| disk[2].clone()).collect();
    assert_eq!(percents, [json!(100), json!(85), json!(null)]);

    let log = "[10:00:00] Disque /dev/sda (mode=full) : 0 MB
[10:00:01] [BLOCKED] /dev/sda : taille illisible
[10:00:02] [SKIP] /dev/sdb : block device introuvable
[10:00:03] Disque /dev/sdd (mode=full) : 1000 MB
[10:00:13]     full (/dev/sdd) : 500 / 1000 MB (50%)
";
    bench.database.open().execute("UPDATE wipes SET log=?1 WHERE id=2", [log]).unwrap();
    let running = get(&bench, ROOT, "/admin/api/actions/14").await;
    assert_eq!(
        shown(&running),
        [
            json!(["/dev/sda", "Effacement complet", null]),
            json!(["/dev/sdb", "Effacement rapide", null]),
            json!(["/dev/sdc", "Effacement complet", 50]),
        ]
    );
}

#[tokio::test]
async fn les_notifications_menent_a_la_nouvelle_console() {
    let bench = bench(
        "INSERT INTO machines(id,mac,hostname,status) VALUES(5,'02:00:00:00:00:05','atelier-05','discovered');
         INSERT INTO actions(id,machine_id,type,status,token,ended_at)
           VALUES(14,5,'wipe_only','cancelled','jeton',CURRENT_TIMESTAMP);
         INSERT INTO wipes(id,machine_id,action_id,disks_json,wipe_mode,wipe_status,ended_at)
           VALUES(2,5,14,'[\"sda\"]','full','failed',CURRENT_TIMESTAMP);",
    );
    let html = get(&bench, ROOT, "/admin/notifications").await;
    assert_eq!(html, serde_json::json!([]));
    let notices = get(&bench, ROOT, "/admin/notifications?app").await;
    assert_same_keys(&notices, include_str!("../../../../../console/contract/notifications.json"));
    let shown: Vec<_> = notices
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| (notice["title"].as_str().unwrap(), notice["app"].as_str().unwrap()))
        .collect();
    for title in ["Opération annulée", "Échec de l’effacement"] {
        assert!(
            shown.contains(&(title, "/appareils/5/suivi?action=14")),
            "{title} : {shown:?}"
        );
    }
}

#[tokio::test]
async fn la_fin_d_un_refus_avant_partitionnement_cloture_le_suivi() {
    const MAC: &str = "02:00:00:00:00:07";
    const MOTIF: &str = "Aucun disque ne porte l’identifiant prévu pour /dev/sdb";
    const SUIVI: &str = "/admin/api/actions/3";
    let token = "b".repeat(64);
    let bench = bench(&format!(
        "INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24');
         INSERT INTO machines(id,mac,status) VALUES(7,'{MAC}','installing');
         INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'install_only','running','{token}');
         INSERT INTO installations(id,machine_id,action_id,install_status) VALUES(5,7,3,'in_progress');",
    ));
    let catalog = serde_json::from_str(include_str!("../../../checkpoints.json")).unwrap();
    let report = |uri: &str, bearer: &str, mut body: &[u8]| {
        let mut request = crate::PxeRequest {
            uri: uri.to_owned(),
            method: tiny_http::Method::Post,
            headers: vec![("Authorization".to_owned(), format!("Bearer {bearer}"))],
            body: &mut body,
            network: None,
        };
        crate::handle_request(
            &mut request,
            &crate::Routes::Full(&bench.database.0),
            &catalog,
            Some(std::net::Ipv4Addr::new(192, 0, 2, 7).into()),
        )
    };
    let reply = report(
        &format!("/api/internal/checkpoint?mac={MAC}&code=partitioning_started&level=error"),
        &token,
        json!({"raison": MOTIF}).to_string().as_bytes(),
    );
    assert_eq!(reply.status_code().0, 200);

    let action = get(&bench, ROOT, SUIVI).await;
    assert_eq!(action["outcome"], "running");
    assert!(action["ended_at"].is_null());
    assert!(action["failure"].is_null());
    assert!(action["steps"].as_array().unwrap().iter().any(|entry| {
        entry["code"] == "partitioning_started" && entry["state"] == "failed"
    }));

    let end = format!("/api/install-end?mac={MAC}&status=failed");
    assert_eq!(report(&end, &"c".repeat(64), b"").status_code().0, 404);
    assert_eq!(get(&bench, ROOT, SUIVI).await, action);
    let reply = report(&end, &token, b"");
    assert_eq!(reply.status_code().0, 200);
    let receipt: Value = serde_json::from_reader(reply.into_reader()).unwrap();
    assert_eq!(receipt["machine_status"], "failed");

    let failed = get(&bench, ROOT, SUIVI).await;
    assert_eq!(failed["outcome"], "failed");
    assert!(failed["ended_at"].is_string());
    assert_eq!(failed["failure"]["step"], "partitioning_started");
    assert_eq!(failed["failure"]["reported"], MOTIF);
    assert_eq!(failed["failure"]["partitioning_reported"], false);
    assert_eq!(failed["failure"]["disk_erased"], false);
    assert_eq!(failed["actions"]["close"], false);
    assert_eq!(failed["actions"]["reschedule"], "install");

    assert_eq!(report(&end, &token, b"").status_code().0, 409);
    assert_eq!(get(&bench, ROOT, SUIVI).await, failed);
}

#[tokio::test]
async fn le_signal_de_partitionnement_indique_un_risque_sans_confirmer_un_effacement() {
    let bench = bench(HISTORY);
    bench
        .database
        .open()
        .execute(
            "INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint)
             VALUES(7,3,'info','checkpoint:partitioning_started','partitioning_started'),
                   (7,3,'error','checkpoint:partitioning_started','partitioning_started')",
            [],
        )
        .unwrap();
    let action = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_eq!(action["failure"]["partitioning_reported"], true);
    assert_eq!(action["failure"]["disk_erased"], false);
}

#[tokio::test]
async fn seul_un_effacement_reussi_est_confirme() {
    let bench = bench(HISTORY);
    let db = bench.database.open();
    db.execute(
        "INSERT INTO wipes(machine_id,action_id,disks_json,wipe_mode,wipe_status)
         VALUES(7,3,'[]','full','failed')",
        [],
    )
    .unwrap();
    let action = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_eq!(action["failure"]["partitioning_reported"], false);
    assert_eq!(action["failure"]["disk_erased"], false);

    db.execute("UPDATE wipes SET wipe_status='success' WHERE action_id=3", []).unwrap();
    let action = get(&bench, ROOT, "/admin/api/actions/3").await;
    assert_eq!(action["failure"]["partitioning_reported"], false);
    assert_eq!(action["failure"]["disk_erased"], true);
}
