// SPDX-License-Identifier: AGPL-3.0-only

use super::{delete, read};
use super::super::tests::{
    account, assert_error, assert_same_keys, get, submit, Bench, FORM, JSON, LIST, ORIGIN, ROOT,
};
use crate::web::{
    access::Permission,
    testing::{html, RoutingReply},
};
use rusqlite::{types::FromSql, Connection};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::timeout;

const DISK: &str = "/dev/sda:DEMO-DISK-04";
const OTHER_DISK: &str = "/dev/sdb:DEMO-DISK-05";
const RIGHTS: &[Permission] = &[
    Permission::DevicesRead,
    Permission::DevicesEdit,
    Permission::DevicesDelete,
    Permission::Power,
    Permission::Deploy,
    Permission::Disks,
    Permission::Wipe,
    Permission::Ansible,
    Permission::ActivityClose,
    Permission::JobsRead,
];

/// Les appareils 4 et 7 des exemples du contrat, libres, avec les disques visés.
fn bench() -> Bench {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            r#"INSERT INTO settings(key,value) VALUES('pxe_enabled','on');
               INSERT INTO machines(id,mac,hostname,status,boot_mode,local_boot_source,notes,inventory_json) VALUES
                 (4,'02:00:00:00:00:04','atelier-04','discovered','http','none','Baie 2',
                  '{"disks":[{"name":"sda","serial":"DEMO-DISK-04"},{"name":"/dev/sdb","serial":"DEMO-DISK-05"}]}'),
                 (7,'02:00:00:00:00:07','atelier-07','discovered','http','none',NULL,NULL);"#,
        )
        .unwrap();
    bench
}

async fn call(bench: &Bench, user: &str, method: &str, path: &str, body: &Value) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, &format!("{LIST}{path}"), &headers, &body.to_string()).await
}

async fn accepted(bench: &Bench, method: &str, path: &str, body: Value, status: u16) -> Value {
    let reply = call(bench, ROOT, method, path, &body).await;
    assert_eq!(reply.status, status, "{method} {path} {body}: {}", reply.body);
    if status == 204 {
        assert_eq!(reply.body, "");
        return Value::Null;
    }
    serde_json::from_str(&reply.body).unwrap()
}

/// Vérifie un refus, sa phrase éventuelle, et qu’il n’a rien changé.
async fn refused(
    bench: &Bench,
    (method, path): (&str, &str),
    body: Value,
    (status, code, field): (u16, &str, &str),
    message: &str,
) {
    let db = bench.database.open();
    let before = content(&db);
    let reply = call(bench, ROOT, method, path, &body).await;
    assert_error(&reply, status, code);
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"].as_str().unwrap_or_default(), field, "{path} {body}");
    if !message.is_empty() {
        assert_eq!(error["message"], message, "{path} {body}");
    }
    assert_eq!(content(&db), before, "{path} {body}");
}

fn one<T: FromSql>(db: &Connection, sql: &str) -> T {
    db.query_row(sql, [], |row| row.get(0)).unwrap_or_else(|error| panic!("{sql}: {error}"))
}

/// Tout ce qu’une action peut changer.
fn content(db: &Connection) -> Vec<String> {
    let mut rows = Vec::new();
    for table in [
        "machines",
        "actions",
        "init_jobs",
        "wipes",
        "disk_tests",
        "discoveries",
        "machine_events",
        "application_installs",
        "presets",
    ] {
        let mut statement = db
            .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
            .unwrap();
        let columns = statement.column_count();
        let mut found = statement.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let values: Vec<_> = (0..columns).map(|column| row.get_ref(column).unwrap()).collect();
            rows.push(format!("{table} {values:?}"));
        }
    }
    rows
}

fn events(db: &Connection) -> Vec<String> {
    db.prepare("SELECT level||' '||message FROM machine_events ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn safe_test() -> Value {
    json!({"disks": [{"disk": DISK, "mode": "smart_short"}]})
}

fn writing_test() -> Value {
    json!({"disks": [{"disk": OTHER_DISK, "mode": "smart_short"}, {"disk": DISK, "mode": "badblocks_fixed_rw"}],
           "confirm": "DETRUIRE"})
}

fn wipe() -> Value {
    json!({"targets": [{"disk": DISK, "mode": "partial"}], "confirm": "EFFACER"})
}

#[tokio::test]
async fn chaque_route_demande_son_droit() {
    let deletion = json!({"ids": ["4"], "confirm": "SUPPRIMER"});
    for (method, path, body, right) in [
        ("PATCH", "/4", json!({"notes": "Autre"}), Permission::DevicesEdit),
        ("POST", "/4/status", json!({"status": "failed"}), Permission::DevicesEdit),
        ("POST", "/delete", deletion, Permission::DevicesDelete),
        ("POST", "/4/actions/reboot", json!({}), Permission::Power),
        ("POST", "/4/actions/identify", json!({}), Permission::Power),
        ("POST", "/4/actions/shutdown", json!({}), Permission::Power),
        ("POST", "/4/actions/rediscover", json!({}), Permission::Power),
        ("POST", "/4/actions/rescue", json!({}), Permission::Admin),
        ("POST", "/4/actions/rescue-exit", json!({}), Permission::Admin),
        ("DELETE", "/4/pending-command", json!({}), Permission::Power),
        ("POST", "/4/disktests", safe_test(), Permission::Disks),
        ("POST", "/4/disktests", writing_test(), Permission::Wipe),
        ("DELETE", "/4/disktests/current", json!({}), Permission::Disks),
        ("POST", "/4/wipes", wipe(), Permission::Wipe),
    ] {
        let bench = bench();
        let others: Vec<_> = RIGHTS.iter().copied().filter(|other| *other != right).collect();
        account(&bench, "sans-le-droit", &others);
        let db = bench.database.open();
        let before = content(&db);
        let reply = call(&bench, "sans-le-droit", method, path, &body).await;
        assert_error(&reply, 403, "forbidden");
        assert_eq!(content(&db), before, "{method} {path}");
        if right != Permission::Admin {
            account(&bench, "avec-le-droit", &[right]);
            let reply = call(&bench, "avec-le-droit", method, path, &body).await;
            assert_ne!(reply.status, 403, "{method} {path}: {}", reply.body);
        }
    }
}

#[tokio::test]
async fn un_droit_retire_vaut_pour_la_demande_qui_attend() {
    let mut routes_sans_attente = Vec::new();
    for (method, path, format, body) in [
        (
            "POST",
            "/admin/api/devices/4/wipes",
            JSON,
            wipe().to_string(),
        ),
        (
            "POST",
            "/admin/api/devices/4/disktests",
            JSON,
            writing_test().to_string(),
        ),
        (
            "POST",
            "/admin/api/devices/4/ansible/redeploy",
            JSON,
            "{}".into(),
        ),
        (
            "POST",
            "/admin/api/application-installs/1/access",
            JSON,
            "{}".into(),
        ),
        (
            "POST",
            "/admin/api/application-installs/1/remove",
            JSON,
            r#"{"confirm":"nextcloud"}"#.into(),
        ),
        ("POST", LIST, JSON, r#"{"mac":"02:00:00:00:00:08"}"#.into()),
        (
            "POST",
            "/admin/inventaire",
            FORM,
            "mac=02%3A00%3A00%3A00%3A00%3A08".into(),
        ),
        ("DELETE", "/admin/api/presets/1", JSON, "{}".into()),
        ("POST", "/presets/1", FORM, "_method=DELETE".into()),
        (
            "POST",
            "/admin/api/settings/reset-inventory",
            JSON,
            r#"{"confirm":"REINITIALISER"}"#.into(),
        ),
        (
            "POST",
            "/settings/reset",
            FORM,
            "confirm=REINITIALISER".into(),
        ),
        (
            "POST",
            "/settings/factory-reset",
            FORM,
            "confirm=REINITIALISER".into(),
        ),
    ] {
        let bench = bench();
        let admin = path.contains("/settings/");
        let user = if admin { ROOT } else { "operateur" };
        account(
            &bench,
            "operateur",
            &[
                Permission::Wipe,
                Permission::Ansible,
                Permission::DevicesRead,
                Permission::DevicesEdit,
                Permission::ApplicationsAccess,
                Permission::ApplicationsWrite,
                Permission::PresetsEdit,
            ],
        );
        let db = bench.database.open();
        db.execute_batch(
            "INSERT INTO presets(id,name,distro,admin_user_login) VALUES(1,'Atelier','debian','admin');
             UPDATE machines SET preset_id=1,install_config_json='{}' WHERE id=4;
             INSERT INTO settings(key,value) VALUES('ansible_enabled','on');
             INSERT INTO actions(id,machine_id,type,status,token) VALUES(1,4,'install_only','success','jeton-fictif');
             INSERT INTO installations(machine_id,action_id,install_status,ansible_status) VALUES(4,1,'success','no_role');",
        ).unwrap();
        crate::web::testing::master_key();
        let cipher =
            crate::instance_secrets::seal(br#"{"login":"exemple","password":"acces-fictif"}"#)
                .unwrap();
        db.execute(
            "INSERT INTO application_installs(id,machine_id,machine_action_id,application,version,address,
             settings_json,facade_json,status,access_cipher,access_expires_at)
             VALUES(1,4,1,'nextcloud','1','https://fichiers.exemple.test','{}','{}','success',?1,unixepoch()+60)",
            [cipher],
        ).unwrap();
        let before = content(&db);
        let rights = bench.rights();
        let changing = rights.write().unwrap();
        let headers = format!("{}{format}{ORIGIN}", bench.cookie(user));
        let mut waiting = Box::pin(bench.send(method, path, &headers, &body));
        let early = timeout(Duration::from_millis(500), &mut waiting).await;
        if early.is_ok() {
            routes_sans_attente.push(path);
            continue;
        }
        db.execute(
            "UPDATE users SET permissions=0,is_admin=0 WHERE username=?1",
            [user],
        )
        .unwrap();
        drop(changing);
        let reply = waiting.await;
        if path.starts_with("/admin/api/") {
            assert_error(&reply, 403, "forbidden");
        } else {
            assert_eq!(reply.status, 403, "{path}");
        }
        if path.contains("/application-installs/") {
            assert!(serde_json::from_str::<Value>(&reply.body)
                .unwrap()
                .get("password")
                .is_none());
        }
        assert!(!reply.body.contains("acces-fictif"));
        assert_eq!(content(&db), before, "{path}");
    }
    assert!(routes_sans_attente.is_empty(), "{routes_sans_attente:?}");
}

#[tokio::test]
async fn un_changement_de_compte_attend_la_fin_des_actions() {
    let bench = bench();
    let rights = bench.rights();
    for (method, path, format, body) in [
        ("PATCH", "/admin/api/accounts/7", JSON, r#"{"inconnu":1}"#),
        ("POST", "/settings/factory-reset", FORM, "confirm="),
    ] {
        let acting = rights.read().unwrap();
        let headers = format!("{}{format}{ORIGIN}", bench.cookie(ROOT));
        let mut waiting = Box::pin(bench.send(method, path, &headers, body));
        let early = timeout(Duration::from_millis(500), &mut waiting).await;
        drop(acting);
        assert!(early.is_err(), "{path}");
        assert_eq!(waiting.await.status, 422, "{path}");
    }
}

#[tokio::test]
async fn les_adresses_et_les_corps_sont_verifies() {
    let bench = bench();
    let known = [
        ("POST", "/4/status"),
        ("POST", "/delete"),
        ("POST", "/4/actions/reboot"),
        ("POST", "/4/actions/rescue-exit"),
        ("DELETE", "/4/pending-command"),
        ("POST", "/4/disktests"),
        ("DELETE", "/4/disktests/current"),
        ("POST", "/4/wipes"),
    ];
    for (allowed, path) in known {
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            if method != allowed {
                let reply = call(&bench, ROOT, method, path, &json!({})).await;
                assert_error(&reply, 405, "method_not_allowed");
            }
        }
    }
    for path in ["/4/actions/power", "/4/actions", "/4/actions/reboot/1", "/0/wipes", "/un/status", "/-4/disktests", "/4/disktests/1", "/4/wipe"] {
        let reply = call(&bench, ROOT, "POST", path, &json!({})).await;
        assert_error(&reply, 404, "not_found");
    }
    let missing = [
        ("PATCH", "/9", json!({"notes": ""})),
        ("POST", "/9/status", json!({"status": "failed"})),
        ("POST", "/9/actions/reboot", json!({})),
        ("POST", "/9/actions/rescue-exit", json!({})),
        ("DELETE", "/9/pending-command", json!({})),
        ("POST", "/9/disktests", safe_test()),
        ("DELETE", "/9/disktests/current", json!({})),
        ("POST", "/9/wipes", wipe()),
    ];
    for (method, path, body) in missing {
        refused(&bench, (method, path), body, (404, "not_found", ""), "").await;
    }
    for (method, path) in known.into_iter().chain([("PATCH", "/4")]) {
        for body in [json!({"inconnu": 1}), json!([]), json!(["discovered"]), json!("4"), Value::Null] {
            refused(&bench, (method, path), body, (422, "invalid_request", ""), "").await;
        }
    }
    for body in [
        json!({"targets": [[DISK, "partial"]], "confirm": "EFFACER"}),
        json!({"targets": [{"disk": DISK, "mode": "partial", "inconnu": 1}], "confirm": "EFFACER"}),
        json!({"targets": [{"disk": DISK}], "confirm": "EFFACER"}),
        json!({"targets": DISK, "confirm": "EFFACER"}),
        json!({"targets": [{"disk": DISK, "mode": "partial"}], "confirm": "EFFACER", "post_action": null}),
    ] {
        refused(&bench, ("POST", "/4/wipes"), body, (422, "invalid_request", ""), "").await;
    }
}

#[tokio::test]
async fn reglages_partiels() {
    let bench = bench();
    let db = bench.database.open();
    let saved = || one::<String>(&db, "SELECT COALESCE(notes,'∅')||' '||boot_mode||' '||local_boot_source FROM machines WHERE id=4");
    accepted(&bench, "PATCH", "/4", json!({"boot_mode": "tftp"}), 204).await;
    assert_eq!(saved(), "Baie 2 tftp none");
    accepted(&bench, "PATCH", "/4", json!({"notes": ""}), 204).await;
    assert_eq!(saved(), "∅ tftp none");
    accepted(&bench, "PATCH", "/4", json!({}), 204).await;
    assert_eq!(saved(), "∅ tftp none");
    assert!(events(&db).is_empty());

    for body in [json!({"notes": null}), json!({"boot_mode": null}), json!({"local_boot_source": null}), json!({"notes": 4}), json!({"status": "failed"})] {
        refused(&bench, ("PATCH", "/4"), body, (422, "invalid_request", ""), "").await;
    }
    for mode in ["", "HTTP", "nfs"] {
        let body = json!({"notes": "Perdue", "boot_mode": mode});
        refused(&bench, ("PATCH", "/4"), body, (422, "invalid_request", "boot_mode"), "").await;
    }
    let message = "Ce choix de démarrage local n’est plus proposé. Choisissez Désactivé ou Activé manuellement.";
    for source in ["pxe", "", "autre"] {
        let body = json!({"notes": "Perdue", "local_boot_source": source});
        refused(&bench, ("PATCH", "/4"), body, (422, "invalid_request", "local_boot_source"), message).await;
    }
    db.execute_batch("UPDATE machines SET local_boot_source='pxe';").unwrap();
    accepted(&bench, "PATCH", "/4", json!({"local_boot_source": "pxe"}), 204).await;
    assert!(events(&db).is_empty());
}

/// Le même changement laisse la même base, événements et menus compris, que l’ancienne page.
#[tokio::test]
async fn les_reglages_font_comme_l_ancienne_page() {
    // Le déclencheur remettrait l’heure courante dans `updated_at` pendant cet effacement.
    const DATES: &str = "DROP TRIGGER machines_updated; UPDATE machine_events SET created_at=''; UPDATE init_jobs SET created_at=''; UPDATE machines SET created_at='',updated_at='';";
    let (page, api) = (bench(), bench());
    submit(&page, "/admin/inventaire/4", "_method=PUT&boot_mode=tftp&local_boot_source=manual&notes=Baie+3").await;
    accepted(&api, "PATCH", "/4", json!({"boot_mode": "tftp", "local_boot_source": "manual", "notes": "Baie 3"}), 204).await;
    submit(&page, "/admin/inventaire/7/status", "status=installed").await;
    accepted(&api, "POST", "/7/status", json!({"status": "installed"}), 204).await;
    let [page, api] = [page, api].map(|bench| {
        let db = bench.database.open();
        db.execute_batch(DATES).unwrap();
        content(&db)
    });
    assert_eq!(api, page);
    assert!(api.iter().any(|row| row.contains("init_jobs")));
}

#[tokio::test]
async fn correction_limitee_aux_quatre_etats() {
    let bench = bench();
    let db = bench.database.open();
    let message = "Choisissez un état de la liste.";
    for status in [json!("wiped"), json!("installing"), json!("configured"), json!("provisioned"), json!(" failed "), json!(""), json!(1), Value::Null] {
        let body = json!({"status": status});
        refused(&bench, ("POST", "/4/status"), body, (422, "invalid_request", "status"), message).await;
    }
    refused(&bench, ("POST", "/4/status"), json!({}), (422, "invalid_request", "status"), message).await;

    for status in ["discovered", "installed", "failed", "unknown"] {
        db.execute_batch(
            r#"DELETE FROM actions; DELETE FROM machine_events;
               UPDATE machines SET status='installing',next_action='reboot',install_config_json='{"distro":"debian","_closed_action_id":5}' WHERE id=4;
               INSERT INTO actions(id,machine_id,type,status,token) VALUES(5,4,'install_only','running','jeton');"#,
        )
        .unwrap();
        // La seconde fois, l’état demandé est déjà en place.
        for closed in [1, 0] {
            accepted(&bench, "POST", "/4/status", json!({"status": status}), 204).await;
            assert_eq!(one::<String>(&db, "SELECT status FROM machines WHERE id=4"), status);
            let correction = events(&db).pop().unwrap();
            assert!(correction.contains(&format!("→ {status}. {closed} action(s) clôturée(s).")), "{correction}");
            if closed == 0 {
                assert!(correction.contains(&format!("{status} → {status}")), "{correction}");
            }
        }
        assert_eq!(one::<String>(&db, "SELECT install_config_json FROM machines WHERE id=4"), r#"{"distro":"debian"}"#);
        assert_eq!(one::<String>(&db, "SELECT status FROM actions"), "cancelled");
        assert_eq!(one::<Option<String>>(&db, "SELECT next_action FROM machines WHERE id=4"), None);
    }
}

/// Le verrou des menus exige des dossiers appartenant à root : la demande passe ici sans menus.
#[test]
fn suppression_signale_les_operations_en_cours() {
    let bench = bench();
    let db = bench.database.open();
    db.execute_batch(
        "INSERT INTO machines(id,mac,status) VALUES(8,'02:00:00:00:00:08','installed');
         UPDATE machines SET status='wiping' WHERE id=7;",
    )
    .unwrap();
    let send = |body: Value| -> Value {
        let deletion = read(&body).unwrap();
        let reply = delete(&bench.database.0, &deletion, || Ok(Vec::new())).unwrap().unwrap();
        assert_eq!(reply.status(), 200);
        serde_json::from_str(&html(reply)).unwrap()
    };
    let request = example(include_str!("../../../../../console/contract/devices-delete-request.json"));
    let result = send(request);
    assert_eq!(result, json!({"deleted": 2, "in_progress": 1, "missing": 0}));
    assert_same_keys(&result, include_str!("../../../../../console/contract/devices-delete.json"));
    assert_eq!(one::<i64>(&db, "SELECT SUM(id) FROM machines"), 8);
    let result = send(json!({"ids": ["8", "7", "8", "08"], "confirm": "SUPPRIMER"}));
    assert_eq!(result, json!({"deleted": 1, "in_progress": 0, "missing": 1}));
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM machines"), 0);
}

#[tokio::test]
async fn suppression_refusee() {
    let bench = bench();
    let hundred_and_one: Vec<_> = (1..=101).map(|id: i64| id.to_string()).collect();
    for ids in [json!([]), json!(["0"]), json!(["-4"]), json!(["un"]), json!([4]), json!("4"), Value::Null, json!(hundred_and_one)] {
        let body = json!({"ids": ids, "confirm": "SUPPRIMER"});
        refused(&bench, ("POST", "/delete"), body, (422, "invalid_request", "ids"), "").await;
    }
    for confirm in [json!("supprimer"), json!(""), json!(true), Value::Null] {
        let body = json!({"ids": ["4"], "confirm": confirm});
        refused(&bench, ("POST", "/delete"), body, (422, "confirmation_required", "confirm"), "").await;
    }
    refused(&bench, ("POST", "/delete"), json!({"ids": ["4"]}), (422, "confirmation_required", "confirm"), "").await;
    // Sans dossier de menus appartenant à root, la suppression s’arrête avant de toucher à la base.
    let message = "La suppression des appareils a été interrompue. Réessayez.";
    refused(&bench, ("POST", "/delete"), json!({"ids": ["4"], "confirm": "SUPPRIMER"}), (409, "refused", ""), message).await;
}

#[tokio::test]
async fn actions_d_alimentation() {
    for (action, awaiting, queued_for, next, job, event) in [
        ("reboot", true, "device", Some("reboot"), None, "action Redémarrage demandé par l’administrateur"),
        ("reboot", false, "server", None, Some("machine:reboot:4"), "action Redémarrage demandé par l’administrateur"),
        ("shutdown", true, "device", Some("poweroff"), None, "action Arrêt demandé par l’administrateur"),
        ("shutdown", false, "server", None, Some("machine:shutdown:4"), "action Arrêt demandé par l’administrateur"),
        ("rediscover", true, "server", Some("reboot"), Some("machine:reboot:4"), "action Nouvel inventaire demandé"),
        ("rescue", true, "server", Some("reboot"), Some("machine:reboot:4"), "action Mode récupération demandé"),
    ] {
        let bench = bench();
        let db = bench.database.open();
        if awaiting {
            db.execute_batch("UPDATE machines SET awaiting_action_until=datetime('now','+30 minutes');").unwrap();
        }
        let path = format!("/4/actions/{action}");
        let reply = accepted(&bench, "POST", &path, json!({}), 202).await;
        assert_eq!(reply, json!({"queued_for": queued_for}), "{action}");
        assert_eq!(one::<Option<String>>(&db, "SELECT next_action FROM machines WHERE id=4").as_deref(), next, "{action}");
        let queued: Option<String> = one(&db, "SELECT MAX(job_type) FROM init_jobs WHERE job_type LIKE 'machine:%' AND status='pending'");
        assert_eq!(queued.as_deref(), job, "{action}");
        assert_eq!(events(&db).last().unwrap(), event);
        assert_eq!(one::<bool>(&db, "SELECT rescue_mode FROM machines WHERE id=4"), action == "rescue");
        let state: String = one(&db, "SELECT status FROM machines WHERE id=4");
        assert_eq!(state, if action == "rediscover" { "inventorying" } else { "discovered" });
    }
}

/// Seule une machine en découverte, qui interroge le serveur, peut afficher le bandeau.
#[tokio::test]
async fn identifier_un_appareil_en_decouverte() {
    let bench = bench();
    let db = bench.database.open();
    let route = ("POST", "/4/actions/identify");
    let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
    assert_eq!(sheet["actions"]["identify"]["allowed"], false);
    refused(&bench, route, json!({}), (409, "refused", ""), crate::web::device_settings::NOT_DISCOVERING).await;
    assert!(events(&db).is_empty());

    db.execute_batch("UPDATE machines SET awaiting_action_until=datetime('now','+30 minutes');").unwrap();
    let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
    assert_eq!(sheet["actions"]["identify"], json!({"allowed": true, "reason": null}));
    accepted(&bench, route.0, route.1, json!({}), 204).await;
    assert_eq!(events(&db), ["action Identification demandée : l’écran de l’appareil affiche un bandeau pendant une minute"]);
    let mut db = bench.database.open();
    assert!(crate::discovery::poll(&mut db, "02:00:00:00:00:04").unwrap().1["identify"].is_i64());
    assert_eq!(crate::discovery::poll(&mut db, "02:00:00:00:00:07").unwrap().1.get("identify"), None);
}

#[tokio::test]
async fn sortie_de_recuperation() {
    let bench = bench();
    let db = bench.database.open();
    let route = ("POST", "/4/actions/rescue-exit");
    let message = "L’appareil n’est pas en mode récupération.";
    refused(&bench, route, json!({}), (409, "refused", ""), message).await;
    db.execute_batch("UPDATE machines SET rescue_mode=1 WHERE id=4;").unwrap();
    assert_eq!(accepted(&bench, route.0, route.1, json!({}), 202).await, json!({"queued_for": null}));
    assert!(!one::<bool>(&db, "SELECT rescue_mode FROM machines WHERE id=4"));
    assert_eq!(events(&db), ["action Mode récupération désactivé"]);
}

/// La fiche annonce la même raison que le refus.
#[tokio::test]
async fn alimentation_refusee_avec_la_raison_de_la_fiche() {
    let bench = bench();
    let db = bench.database.open();
    for seed in ["status='wiping'", "status='discovered',rescue_mode=1"] {
        db.execute_batch(&format!("UPDATE machines SET {seed} WHERE id=4;")).unwrap();
        let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
        let mut refusals = 0;
        for (action, key) in [("reboot", "reboot"), ("shutdown", "shutdown"), ("rediscover", "rediscover"), ("rescue", "rescue"), ("rescue-exit", "rescue_exit")] {
            if let Some(reason) = sheet["actions"][key]["reason"].as_str() {
                refusals += 1;
                let path = format!("/4/actions/{action}");
                refused(&bench, ("POST", &path), json!({}), (409, "refused", ""), reason).await;
            }
        }
        assert!(refusals >= 2, "{seed}");
    }
}

#[tokio::test]
async fn annuler_la_demande_retire_la_tache() {
    let route = ("DELETE", "/4/pending-command");
    for (action, awaiting) in [("reboot", false), ("shutdown", false), ("reboot", true), ("shutdown", true), ("rescue", false)] {
        let bench = bench();
        let db = bench.database.open();
        db.execute_batch("INSERT INTO init_jobs(job_type,status) VALUES('machine:reboot:7','pending');").unwrap();
        if awaiting {
            db.execute_batch("UPDATE machines SET awaiting_action_until=datetime('now','+30 minutes');").unwrap();
        }
        accepted(&bench, "POST", &format!("/4/actions/{action}"), json!({}), 202).await;
        let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
        assert_eq!(sheet["pending_request"]["cancellable"], true, "{action}");

        accepted(&bench, route.0, route.1, json!({}), 204).await;
        assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'machine:%:4' AND status='pending'"), 0);
        let cancelled: i64 = one(
            &db,
            "SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'machine:%:4' AND status='failed'
             AND message='Demande annulée par l’administrateur.' AND ended_at IS NULL",
        );
        assert_eq!(cancelled, i64::from(!awaiting), "{action}");
        assert_eq!(one::<Option<String>>(&db, "SELECT next_action FROM machines WHERE id=4"), None);
        assert_eq!(one::<bool>(&db, "SELECT rescue_mode FROM machines WHERE id=4"), action == "rescue");
        assert_eq!(events(&db).last().unwrap(), "action Action programmée annulée par l’administrateur");
        assert_eq!(one::<String>(&db, "SELECT status FROM init_jobs WHERE job_type='machine:reboot:7'"), "pending");
        let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
        assert_eq!(sheet["pending_request"], Value::Null, "{action}");
    }
}

#[tokio::test]
async fn demande_qui_ne_s_annule_pas() {
    const NOTHING: &str = "Aucune demande à annuler sur cet appareil.";
    const BUSY: &str = "L’opération en cours sur cet appareil ne s’annule pas en retirant son redémarrage.";
    const GONE: &str = "Cette demande est déjà partie : elle ne peut plus être annulée.";
    let job = |status: &str| format!("INSERT INTO init_jobs(job_type,status,ended_at) VALUES('machine:reboot:4','{status}',CURRENT_TIMESTAMP);");
    let busy = |status: &str| format!("UPDATE machines SET status='{status}',next_action='reboot' WHERE id=4;");
    for (seed, message) in [
        (String::new(), NOTHING),
        (job("failed"), NOTHING),
        (job("running"), GONE),
        (job("success"), GONE),
        (busy("wiping"), BUSY),
        (busy("testing"), BUSY),
        (busy("installing"), BUSY),
        (busy("inventorying") + &job("pending"), BUSY),
        (busy("inventorying") + &job("running"), BUSY),
    ] {
        let bench = bench();
        bench.database.open().execute_batch(&seed).unwrap();
        let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
        assert_ne!(sheet["pending_request"]["cancellable"], true, "{seed}");
        refused(&bench, ("DELETE", "/4/pending-command"), json!({}), (409, "not_cancellable", ""), message).await;
    }
}

#[tokio::test]
async fn test_de_disques() {
    for (body, seed, after, parallel, in_session) in [
        (safe_test(), "status='discovered'", "poweroff", false, false),
        (safe_test(), "status='installed'", "reboot", false, false),
        (writing_test(), "status='installed'", "poweroff", false, false),
        (safe_test(), "awaiting_action_until=datetime('now','+30 minutes')", "wait", false, true),
        (
            json!({"disks": [{"disk": DISK, "mode": "smart_long"}, {"disk": OTHER_DISK, "mode": "smart_short"}],
                   "parallel": true, "post_action": "reboot"}),
            "status='discovered'",
            "reboot",
            true,
            false,
        ),
    ] {
        let bench = bench();
        let db = bench.database.open();
        db.execute_batch(&format!("UPDATE machines SET {seed} WHERE id=4;")).unwrap();
        let reply = accepted(&bench, "POST", "/4/disktests", body.clone(), 201).await;
        let action: String = one(&db, "SELECT CAST(id AS TEXT) FROM actions WHERE type='disktest' AND status='pending' AND created_by='racine'");
        assert_eq!(reply, json!({"action_id": action}));
        let (planned, saved): (String, String) = db
            .query_row(
                "SELECT post_action||' '||parallel||' '||in_session||' '||action_id,jobs_json FROM disk_tests WHERE machine_id=4",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(planned, format!("{after} {} {} {action}", i64::from(parallel), i64::from(in_session)), "{body}");
        let saved: Value = serde_json::from_str(&saved).unwrap();
        let modes = |jobs: &Value| jobs.as_array().unwrap().iter().map(|job| job["mode"].clone()).collect::<Vec<_>>();
        assert_eq!(modes(&saved), modes(&body["disks"]));
        assert_eq!(one::<String>(&db, "SELECT status FROM machines WHERE id=4"), "testing");
        assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'action:reboot:%'"), i64::from(!in_session));
    }
}

#[tokio::test]
async fn test_de_disques_refuse() {
    let bench = bench();
    let route = ("POST", "/4/disktests");
    let test = |disk: &str, mode: &str| json!({"disks": [{"disk": disk, "mode": mode}]});
    let with = |mut body: Value, key: &str, value: Value| {
        body[key] = value;
        body
    };
    let changed = "Un disque sélectionné a changé. Vérifiez les disques et choisissez à nouveau les tests.";
    let confirm = "Saisissez DETRUIRE en majuscules pour confirmer l’effacement des disques choisis.";
    for (body, expected, message) in [
        (json!({}), (422, "invalid_request", "disks"), "Choisissez un test pour au moins un disque."),
        (json!({"disks": []}), (422, "invalid_request", "disks"), "Choisissez un test pour au moins un disque."),
        (test(DISK, "format"), (422, "invalid_request", "disks"), "Choisissez un test de la liste."),
        (test(DISK, "format_rw"), (422, "invalid_request", "disks"), "Choisissez un test de la liste."),
        (with(safe_test(), "post_action", json!("")), (422, "invalid_request", "post_action"), "Choisissez une action de la liste."),
        (with(safe_test(), "post_action", json!("sleep")), (422, "invalid_request", "post_action"), "Choisissez une action de la liste."),
        (with(safe_test(), "parallel", json!("1")), (422, "invalid_request", ""), ""),
        (test(DISK, "badblocks_quick_rw"), (422, "confirmation_required", "confirm"), confirm),
        (with(writing_test(), "confirm", json!("EFFACER")), (422, "confirmation_required", "confirm"), confirm),
        (test("/dev/sda:AUTRE", "smart_short"), (409, "disk_changed", ""), changed),
        (
            json!({"disks": [{"disk": DISK, "mode": "smart_short"}, {"disk": DISK, "mode": "smart_long"}]}),
            (422, "invalid_request", "disks"),
            "Un disque ne peut être sélectionné qu’une fois.",
        ),
        (
            with(safe_test(), "post_action", json!("wait")),
            (422, "invalid_request", "post_action"),
            "« Attendre » n’est possible que si l’appareil attend déjà une instruction. Choisissez une autre action.",
        ),
    ] {
        refused(&bench, route, body, expected, message).await;
    }
    bench.database.open().execute_batch("UPDATE machines SET status='wiping';").unwrap();
    // Le refus de l’appareil passe avant l’examen des disques.
    let busy = "Une opération est déjà programmée ou en cours sur cet appareil. Attendez qu’elle se termine.";
    refused(&bench, route, test("/dev/sda:AUTRE", "smart_short"), (409, "refused", ""), busy).await;
}

#[tokio::test]
async fn annulation_du_test() {
    let bench = bench();
    let db = bench.database.open();
    let route = ("DELETE", "/4/disktests/current");
    let message = "Aucun test n’est prévu ou en cours.";
    refused(&bench, route, json!({}), (409, "refused", ""), message).await;
    accepted(&bench, "POST", "/4/disktests", safe_test(), 201).await;
    accepted(&bench, route.0, route.1, json!({}), 204).await;
    assert_eq!(one::<String>(&db, "SELECT job_status FROM disk_tests"), "aborted");
    assert_eq!(one::<String>(&db, "SELECT status FROM actions"), "cancelled");
    assert_eq!(one::<String>(&db, "SELECT status FROM init_jobs"), "failed");
    assert_eq!(one::<String>(&db, "SELECT status FROM machines WHERE id=4"), "discovered");
    refused(&bench, route, json!({}), (409, "refused", ""), message).await;
}

#[tokio::test]
async fn effacement_programme() {
    for (after, awaiting) in [(None, false), (Some("reboot"), true)] {
        let bench = bench();
        let db = bench.database.open();
        if awaiting {
            db.execute_batch("UPDATE machines SET awaiting_action_until=datetime('now','+30 minutes');").unwrap();
        }
        let mut body = json!({"targets": [{"disk": DISK, "mode": "full"}, {"disk": OTHER_DISK, "mode": "partial"}], "confirm": "EFFACER"});
        if let Some(after) = after {
            body["post_action"] = after.into();
        }
        let reply = accepted(&bench, "POST", "/4/wipes", body, 201).await;
        let action: String = one(&db, "SELECT CAST(id AS TEXT) FROM actions WHERE type='wipe_only' AND status='pending' AND created_by='racine'");
        assert_eq!(reply, json!({"action_id": action}));
        assert_eq!(
            one::<String>(&db, "SELECT wipe_mode||' '||wipe_status||' '||post_action||' '||action_id FROM wipes"),
            format!("mixed pending {} {action}", after.unwrap_or("poweroff"))
        );
        let disks: Value = serde_json::from_str(&one::<String>(&db, "SELECT disks_json FROM wipes")).unwrap();
        assert_eq!((&disks[0]["name"], &disks[0]["mode"]), (&json!("sda"), &json!("full")));
        assert_eq!((&disks[1]["name"], &disks[1]["mode"]), (&json!("/dev/sdb"), &json!("partial")));
        assert_eq!(one::<String>(&db, "SELECT status FROM machines WHERE id=4"), "wiping");
        assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM init_jobs WHERE job_type='action:reboot:'||(SELECT MAX(id) FROM actions)"), i64::from(!awaiting));
        // Un effacement ne s’annule pas, même quand l’appareil attend encore sa consigne.
        let sheet = get(&bench, ROOT, &format!("{LIST}/4")).await;
        assert_ne!(sheet["pending_request"]["cancellable"], true);
    }
}

// Ce que la programmation enregistre, le suivi doit le relire.
#[tokio::test]
async fn le_suivi_nomme_les_disques_vises() {
    async fn followed(path: &str, body: Value) -> Vec<(String, String)> {
        let bench = bench();
        let reply = accepted(&bench, "POST", path, body, 201).await;
        let action = reply["action_id"].as_str().unwrap();
        let tracked = get(&bench, ROOT, &format!("/admin/api/actions/{action}")).await;
        tracked["disks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|disk| (disk["disk"].as_str().unwrap().into(), disk["mode"].as_str().unwrap().into()))
            .collect()
    }

    // La réparation d’un disque passe par ce même test.
    let tested: Vec<_> = followed("/4/disktests", writing_test()).await.into_iter().map(|(disk, _)| disk).collect();
    assert_eq!(tested, ["/dev/sdb", "sda"]);

    let wiped = json!({"targets": [{"disk": DISK, "mode": "full"}, {"disk": OTHER_DISK, "mode": "partial"}], "confirm": "EFFACER"});
    let expected = [("sda", "Effacement complet"), ("/dev/sdb", "Effacement rapide")]
        .map(|(disk, mode)| (disk.to_owned(), mode.to_owned()));
    assert_eq!(followed("/4/wipes", wiped).await, expected);
}

/// Une machine virtuelle : des WWID, ou un seul disque sans aucun identifiant.
#[tokio::test]
async fn effacement_et_test_sans_numero_de_serie() {
    let wwid = |digit: &str| format!("NAA.{}", digit.repeat(32));
    let virtual_disk = |name: &str, digit: &str| {
        json!({"name": name, "vendor": "Msft", "model": "Virtual Disk", "size_bytes": 64_000_000_000_i64,
               "identity": {"kind": "wwid", "value": wwid(digit), "source": "sysfs-wwid", "status": "valid"}})
    };
    let bare = |name: &str| json!({"name": name, "size_bytes": 32_000_000_000_i64});
    for (disks, targets, kind) in [
        (json!([virtual_disk("sda", "1")]), vec![format!("/dev/sda:{}", wwid("1"))], "wwid"),
        (
            json!([virtual_disk("sda", "1"), virtual_disk("sdb", "2")]),
            vec![format!("/dev/sda:{}", wwid("1")), format!("/dev/sdb:{}", wwid("2"))],
            "wwid",
        ),
        (json!([bare("vda")]), vec!["/dev/vda:32000000000".to_owned()], "single"),
    ] {
        for (path, column) in [("/4/wipes", "SELECT disks_json FROM wipes"), ("/4/disktests", "SELECT jobs_json FROM disk_tests")] {
            let bench = bench();
            let db = bench.database.open();
            db.execute("UPDATE machines SET inventory_json=?1 WHERE id=4", [json!({"disks": disks}).to_string()]).unwrap();
            let body = if path == "/4/wipes" {
                let targets: Vec<_> = targets.iter().map(|disk| json!({"disk": disk, "mode": "partial"})).collect();
                json!({"targets": targets, "confirm": "EFFACER"})
            } else {
                let disks: Vec<_> = targets.iter().map(|disk| json!({"disk": disk, "mode": "badblocks_quick_ro"})).collect();
                json!({"disks": disks})
            };
            accepted(&bench, "POST", path, body, 201).await;
            let saved: Value = serde_json::from_str(&one::<String>(&db, column)).unwrap();
            let kinds: Vec<_> = saved.as_array().unwrap().iter().map(|disk| disk["identity"]["kind"].clone()).collect();
            assert_eq!(kinds, vec![json!(kind); targets.len()], "{path}");
        }
    }
    // Deux disques sans identifiant : aucun ne peut être désigné, ni par sa taille ni sans elle.
    let bench = bench();
    let db = bench.database.open();
    db.execute("UPDATE machines SET inventory_json=?1 WHERE id=4", [json!({"disks": [bare("vda"), bare("vdb")]}).to_string()]).unwrap();
    for disk in ["/dev/vda:32000000000", "/dev/vda:"] {
        let body = json!({"targets": [{"disk": disk, "mode": "full"}], "confirm": "EFFACER"});
        refused(&bench, ("POST", "/4/wipes"), body, (409, "disk_changed", ""), "").await;
    }
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM actions"), 0);
}

#[tokio::test]
async fn effacement_exige_le_mot() {
    let bench = bench();
    let message = "Saisissez EFFACER en majuscules pour confirmer.";
    for confirm in ["", "effacer", "DETRUIRE", " EFFACER"] {
        let mut body = wipe();
        body["confirm"] = confirm.into();
        refused(&bench, ("POST", "/4/wipes"), body, (422, "confirmation_required", "confirm"), message).await;
    }
    let body = json!({"targets": [{"disk": DISK, "mode": "full"}]});
    refused(&bench, ("POST", "/4/wipes"), body, (422, "confirmation_required", "confirm"), message).await;
}

#[tokio::test]
async fn effacement_refuse() {
    let bench = bench();
    let route = ("POST", "/4/wipes");
    let request = |targets: Value| json!({"targets": targets, "confirm": "EFFACER"});
    let target = |disk: &str, mode: &str| json!({"disk": disk, "mode": mode});
    let mut after = wipe();
    after["post_action"] = "wait".into();
    let changed = "Un disque sélectionné a changé ou figure plusieurs fois. Vérifiez les disques et sélectionnez à nouveau les disques.";
    for (body, expected, message) in [
        (request(json!([])), (422, "invalid_request", "targets"), "Sélectionnez au moins un disque à effacer."),
        (json!({}), (422, "invalid_request", "targets"), "Sélectionnez au moins un disque à effacer."),
        (request(json!(vec![target(DISK, "full"); 65])), (422, "invalid_request", "targets"), ""),
        (after, (422, "invalid_request", "post_action"), "Choisissez ce que l’appareil doit faire après l’effacement."),
        (request(json!([target("/dev/sda:AUTRE", "full")])), (409, "disk_changed", ""), changed),
        (request(json!([target(DISK, "full"), target(DISK, "partial")])), (409, "disk_changed", ""), changed),
        (
            request(json!([target(DISK, "rapide")])),
            (422, "invalid_request", "targets"),
            "Choisissez un mode d’effacement pour chaque disque sélectionné.",
        ),
    ] {
        refused(&bench, route, body, expected, message).await;
    }
    bench.database.open().execute_batch("UPDATE settings SET value='off' WHERE key='pxe_enabled';").unwrap();
    let message = "Le serveur PXE est désactivé. Activez-le avant de programmer un effacement.";
    refused(&bench, route, wipe(), (409, "refused", ""), message).await;
}

fn example(contract: &str) -> Value {
    serde_json::from_str(contract).unwrap()
}

/// Les exemples du contrat, envoyés tels quels.
#[tokio::test]
async fn les_actions_respectent_le_contrat() {
    let bench = bench();
    let settings = example(include_str!("../../../../../console/contract/device-settings-request.json"));
    accepted(&bench, "PATCH", "/4", settings, 204).await;
    let status = example(include_str!("../../../../../console/contract/device-status-request.json"));
    accepted(&bench, "POST", "/4/status", status, 204).await;
    let command = accepted(&bench, "POST", "/7/actions/reboot", json!({}), 202).await;
    assert_same_keys(&command, include_str!("../../../../../console/contract/device-command.json"));

    let operation = include_str!("../../../../../console/contract/device-operation.json");
    let test = example(include_str!("../../../../../console/contract/disktest-request.json"));
    assert_same_keys(&accepted(&bench, "POST", "/4/disktests", test, 201).await, operation);
    accepted(&bench, "DELETE", "/4/disktests/current", json!({}), 204).await;
    let wipe = example(include_str!("../../../../../console/contract/wipe-request.json"));
    assert_same_keys(&accepted(&bench, "POST", "/4/wipes", wipe, 201).await, operation);

    // Seul le verrou des menus, réservé à root, sépare cette demande de la suppression.
    let deletion = example(include_str!("../../../../../console/contract/devices-delete-request.json"));
    let reply = call(&bench, ROOT, "POST", "/delete", &deletion).await;
    assert_error(&reply, 409, "refused");
}
