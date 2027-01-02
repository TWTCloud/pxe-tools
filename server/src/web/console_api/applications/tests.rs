// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{account, assert_error, get, Bench, JSON, ORIGIN, ROOT};
use super::{catalogue_at, CatalogueUse};
use crate::{
    instance_secrets,
    web::{
        access::Permission,
        testing::{RoutingReply, INSTALLABLE},
    },
};
use serde_json::{json, Value};

const REMOTE: &str = "/admin/api/remote-hosts/9/applications";

#[test]
fn le_catalogue_indique_s_il_faut_installer_ou_mettre_a_jour_le_module() {
    let root = std::env::temp_dir().join(crate::random_hex::<16>().unwrap());
    let bench = bench();
    let db = bench.database.open();
    let catalogue = |installed| catalogue_at(&db, &root, false, installed, CatalogueUse::Host);
    assert_eq!(
        catalogue(false),
        json!({"items":[], "unavailable":"Installez le module Ansible depuis les réglages de TWT Deploy."})
    );
    let a_mettre_a_jour = json!({"items":[],
        "unavailable":"Mettez à jour le module Ansible ou, avec Docker, l’image de TWT Deploy."});
    assert_eq!(catalogue(true), a_mettre_a_jour);
    for (name, contents) in
        crate::applications::installed_bundle(std::path::Path::new(super::CATALOGUE)).unwrap()
    {
        let file = root.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, contents).unwrap();
    }
    assert_eq!(catalogue(true), json!({"items":[]}));
    std::fs::write(root.join("applications.yml"), "# ancienne version").unwrap();
    assert_eq!(
        catalogue_at(&db, &root, true, true, CatalogueUse::Host),
        a_mettre_a_jour
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn l_assistant_signale_seulement_un_module_active_a_mettre_a_jour() {
    let root = std::env::temp_dir().join(crate::random_hex::<16>().unwrap());
    let bench = bench();
    let db = bench.database.open();
    let catalogue =
        |enabled, installed| catalogue_at(&db, &root, enabled, installed, CatalogueUse::Installer);
    let vide = json!({"items":[]});
    let a_mettre_a_jour = json!({"items":[],
        "unavailable":"Mettez à jour le module Ansible ou, avec Docker, l’image de TWT Deploy."});
    assert_eq!(catalogue(false, false), vide);
    assert_eq!(catalogue(true, false), vide);
    assert_eq!(catalogue(false, true), vide);
    assert_eq!(catalogue(true, true), a_mettre_a_jour);

    // Docker livre le catalogue sans le fichier systemd du paquet natif.
    std::fs::create_dir(&root).unwrap();
    let desactive = catalogue(false, false);
    let incompatible = catalogue(true, false);
    std::fs::remove_dir(&root).unwrap();
    assert_eq!(desactive, vide);
    assert_eq!(incompatible, a_mettre_a_jour);
}

fn bench() -> Bench {
    crate::web::testing::master_key();
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO settings(key,value) VALUES ('ansible_enabled','on')
         ON CONFLICT(key) DO UPDATE SET value=excluded.value;
         INSERT INTO remote_hosts(id,name,address,account,playbook,state,fingerprint,created_by)
         VALUES(9,'debian','192.0.2.9','technique','base','ready','fixture','test');",
        )
        .unwrap();
    bench
}

fn nextcloud() -> Value {
    json!({"application":"nextcloud","facade":{"mode":"behind"},"settings":{
        "hostname":"fichiers.exemple.test","admin_login":"exemple","admin_name":"Compte exemple",
        "admin_email":"exemple@exemple.test","smtp_password":"valeur-fictive"
    }})
}

async fn post(bench: &Bench, user: &str, path: &str, body: Value) -> RoutingReply {
    bench
        .send(
            "POST",
            path,
            &format!("{}{JSON}{ORIGIN}", bench.cookie(user)),
            &body.to_string(),
        )
        .await
}

#[tokio::test]
async fn catalogue_et_fiches_ne_rendent_que_les_donnees_de_la_console() {
    let bench = bench();
    let catalogue = get(&bench, ROOT, "/admin/api/applications").await;
    let items = catalogue["items"].as_array().unwrap();
    let manifests = crate::applications::catalogue(
        &bench.database.open(),
        std::path::Path::new(super::CATALOGUE),
    )
    .unwrap();
    assert_eq!(items.len(), manifests.len());
    for item in items {
        assert!(item.get("images").is_none());
        assert!(item["fields"].is_array());
    }
    let manifeste = items.iter().find(|app| app["id"] == "nextcloud").unwrap();
    assert_eq!(
        manifeste["description"]["fr"],
        "Fichiers et agendas partagés"
    );
    assert_eq!(
        manifeste["field_groups"]["email"]["fr"],
        "Envoi des e-mails"
    );
    assert!(manifeste["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field["name"] == "smtp_port" && field["group"] == "email"));
    let remote = get(&bench, ROOT, "/admin/api/remote-hosts").await;
    assert_eq!(
        remote["items"],
        json!([{"id":9,"name":"debian","state":"ready","address":"192.0.2.9"}])
    );
    let empty = get(&bench, ROOT, REMOTE).await;
    assert_eq!(empty, json!({"items":[],"ready":true}));
    let added = post(&bench, ROOT, REMOTE, nextcloud()).await;
    assert_eq!(added.status, 202, "{}", added.body);
    assert_eq!(post(&bench, ROOT, REMOTE, nextcloud()).await.status, 409);

    let db = bench.database.open();
    db.execute_batch(
        "UPDATE application_installs SET status='running',step='base',step_status='en_cours';",
    )
    .unwrap();
    crate::applications::interrupt(&db).unwrap();
    let list = get(&bench, ROOT, REMOTE).await;
    let app = &list["items"][0];
    assert_eq!(app["status"], "interrupted");
    assert_eq!(app["step"], "base");
    assert_eq!(app["step_status"], "en_cours");
    assert!(app.get("settings").is_none());
    assert!(app.get("facade").is_none());
    assert!(!list.to_string().contains("valeur-fictive"));

    account(
        &bench,
        "lecteur",
        &[Permission::ApplicationsRead, Permission::RemoteRead],
    );
    account(
        &bench,
        "sans-cible",
        &[Permission::ApplicationsRead, Permission::ApplicationsWrite],
    );
    let limited = get(&bench, "lecteur", REMOTE).await;
    assert!(limited["items"][0]
        .get("initial_access_available")
        .is_none());
    assert!(limited["items"][0].get("access_expires_at").is_none());
    assert_eq!(
        post(&bench, "lecteur", REMOTE, nextcloud()).await.status,
        403
    );
    assert_eq!(
        post(&bench, "sans-cible", REMOTE, nextcloud()).await.status,
        403
    );
    assert_eq!(
        bench
            .send("GET", REMOTE, &bench.cookie("sans-cible"), "")
            .await
            .status,
        403
    );
    let relance = post(
        &bench,
        ROOT,
        "/admin/api/application-installs/1/retry",
        json!({}),
    )
    .await;
    assert_eq!(relance.status, 202, "{}", relance.body);
    assert_eq!(
        get(&bench, ROOT, REMOTE).await["items"][0]["step"],
        Value::Null
    );
}

#[tokio::test]
async fn console_planifie_et_confirme_les_operations_et_remet_les_acces_une_fois() {
    let bench = bench();
    assert_eq!(post(&bench, ROOT, REMOTE, nextcloud()).await.status, 202);
    let db = bench.database.open();
    let post_action = |command: &str, body| {
        let path = format!("/admin/api/application-installs/1/{command}");
        let bench = &bench;
        async move { post(bench, ROOT, &path, body).await }
    };
    let done = || {
        db.execute_batch("UPDATE application_installs SET status='success';")
            .unwrap()
    };
    db.execute_batch("UPDATE application_installs SET address='https://fichiers.exemple.test';")
        .unwrap();
    done();
    let secret = |request_id: Option<i64>| {
        let cipher =
            instance_secrets::seal(br#"{"login":"exemple","password":"acces-fictif"}"#).unwrap();
        db.execute(
            "UPDATE application_installs SET access_cipher=?1,access_expires_at=unixepoch()+60,access_request_id=?2",
            rusqlite::params![cipher, request_id],
        ).unwrap();
    };
    secret(None);
    let available = get(&bench, ROOT, REMOTE).await;
    assert_eq!(available["items"][0]["initial_access_available"], true);
    assert!(available["items"][0]["access_expires_at"]
        .as_str()
        .unwrap()
        .ends_with('Z'));
    let reply = post_action("access", json!({})).await;
    assert_eq!(reply.status, 200);
    assert!(reply.headers.contains("cache-control: no-store"));
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap()["password"],
        "acces-fictif"
    );
    assert_error(
        &post_action("access", json!({})).await,
        409,
        "application_not_ready",
    );
    assert_eq!(
        get(&bench, ROOT, REMOTE).await["items"][0]["access_expires_at"],
        Value::Null
    );

    assert_error(
        &post_action("update", json!({})).await,
        409,
        "application_not_ready",
    );
    db.execute_batch("UPDATE application_installs SET version='33.0.12';")
        .unwrap();
    for operation in ["update", "backup", "reset-access"] {
        assert_eq!(post_action(operation, json!({})).await.status, 202);
        assert_eq!(
            get(&bench, ROOT, REMOTE).await["items"][0]["operation"],
            operation
        );
        assert_eq!(post_action(operation, json!({})).await.status, 409);
        done();
    }
    let request_id: i64 = db
        .query_row("SELECT operation_id FROM application_installs", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(request_id < 0);
    secret(Some(request_id));
    assert_eq!(
        get(&bench, ROOT, REMOTE).await["items"][0]["console_reset_available"],
        true
    );
    assert_eq!(post_action("access", json!({})).await.status, 200);
    assert_eq!(post_action("access", json!({})).await.status, 409);
    secret(Some(12));
    assert_eq!(post_action("access", json!({})).await.status, 409);

    assert_eq!(
        post_action("restore", json!({"confirm":"nextcloud"}))
            .await
            .status,
        409
    );
    db.execute_batch("UPDATE application_installs SET last_backup='/var/lib/pxe-tools-applications/backups/exemple.tar',last_backup_at='2026-12-27 08:00:00';").unwrap();
    assert_eq!(
        get(&bench, ROOT, REMOTE).await["items"][0]["last_backup_at"],
        "2026-12-27T08:00:00Z"
    );
    for operation in ["remove", "restore"] {
        assert_error(
            &post_action(operation, json!({})).await,
            422,
            "invalid_confirmation",
        );
        assert_error(
            &post_action(operation, json!({"confirm":"dolibarr"})).await,
            422,
            "invalid_confirmation",
        );
        assert_eq!(
            post_action(operation, json!({"confirm":"nextcloud"}))
                .await
                .status,
            202
        );
        assert_eq!(
            get(&bench, ROOT, REMOTE).await["items"][0]["operation"],
            operation
        );
        done();
        db.execute_batch("UPDATE application_installs SET address=NULL;")
            .unwrap();
    }
    let events: i64 = db
        .query_row(
            "SELECT count(*) FROM access_events WHERE operation='application.access'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(events, 2);
}

#[tokio::test]
async fn la_fiche_suit_une_mise_a_jour_un_echec_et_un_retour() {
    let bench = bench();
    assert_eq!(post(&bench, ROOT, REMOTE, nextcloud()).await.status, 202);
    let db = bench.database.open();
    db.execute_batch(
        "UPDATE application_installs SET status='running';
         UPDATE application_installs SET status='success',version='33.0.12',address='https://fichiers.exemple.test';",
    )
    .unwrap();
    const FICHE: &str = "/admin/api/application-installs/1";
    let post_action = |command: &str, body| {
        let path = format!("{FICHE}/{command}");
        let bench = &bench;
        async move { post(bench, ROOT, &path, body).await }
    };
    let liste = get(&bench, ROOT, "/admin/api/application-installs").await;
    let item = &liste["items"][0];
    assert_eq!(item["name"], "Nextcloud");
    assert_eq!(
        item["host"],
        json!({"kind":"remote-hosts","id":"9","name":"debian"})
    );
    assert_eq!(item["available"]["version"], "34.0.7");
    assert!(item.get("settings").is_none());
    let fiche = get(&bench, ROOT, FICHE).await;
    assert_eq!(fiche["ready"], true);
    assert!(fiche["release"]["digest"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));

    assert_eq!(post_action("keep", json!({})).await.status, 422);
    assert_eq!(post_action("keep", json!({"kept":true})).await.status, 200);
    assert_error(
        &post_action("update", json!({"version":"34.0.7"})).await,
        409,
        "application_not_ready",
    );
    assert_eq!(post_action("keep", json!({"kept":false})).await.status, 200);
    assert_eq!(
        post_action("update", json!({"version":"34.0.6"}))
            .await
            .status,
        409
    );
    assert_eq!(
        post_action("update", json!({"version":"34.0.7"}))
            .await
            .status,
        202
    );
    assert_eq!(get(&bench, ROOT, FICHE).await["target_version"], "34.0.7");
    db.execute_batch(
        "UPDATE application_installs SET status='running';
         UPDATE application_installs SET status='success',version='34.0.7',release_id=target_release_id,
           replaced_backup='/var/lib/pxe-tools-applications/backups/exemple.tar';",
    )
    .unwrap();
    let fiche = get(&bench, ROOT, FICHE).await;
    assert_eq!(fiche["previous"][0]["version"], "33.0.12");
    assert_eq!(fiche["previous"][0]["keeps_data"], false);
    assert!(!fiche["previous"].to_string().contains("/var/lib"));
    assert_error(
        &post_action("rollback", json!({"version":"33.0.12"})).await,
        422,
        "invalid_confirmation",
    );
    assert_eq!(
        post_action(
            "rollback",
            json!({"version":"32.0.1","confirm":"nextcloud"})
        )
        .await
        .status,
        409
    );
    assert_eq!(
        post_action(
            "rollback",
            json!({"version":"33.0.12","confirm":"nextcloud"})
        )
        .await
        .status,
        202
    );
    let (operation, backup): (String, String) = db
        .query_row(
            "SELECT operation,restore_from FROM application_installs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(operation, "restore");
    assert!(backup.ends_with("/exemple.tar"));

    account(
        &bench,
        "lecteur",
        &[Permission::ApplicationsRead, Permission::RemoteRead],
    );
    account(&bench, "sans-cible", &[Permission::ApplicationsRead]);
    assert_eq!(get(&bench, "lecteur", FICHE).await["version"], "34.0.7");
    for command in ["update", "rollback", "keep", "recover"] {
        let path = format!("{FICHE}/{command}");
        assert_eq!(
            post(&bench, "lecteur", &path, json!({"kept":true}))
                .await
                .status,
            403
        );
    }
    db.execute_batch(
        "UPDATE application_installs SET status='running';
         UPDATE application_installs SET status='failed',failed_step='controle',step='retour',step_status='ok';",
    )
    .unwrap();
    const NOTIFICATIONS: &str = "/admin/notifications?app";
    let notice = &get(&bench, "lecteur", NOTIFICATIONS).await[0];
    assert_eq!(notice["title"], "Échec du retour d’une application");
    assert_eq!(notice["detail"], "Nextcloud sur debian");
    assert_eq!(notice["app"], "/applications/1");
    assert_eq!(get(&bench, "sans-cible", NOTIFICATIONS).await, json!([]));

    let masquee = get(&bench, "sans-cible", "/admin/api/application-installs").await;
    assert_eq!(masquee["items"], json!([]));
    let refusee = bench
        .send("GET", FICHE, &bench.cookie("sans-cible"), "")
        .await;
    assert_eq!(refusee.status, 403);
}

#[tokio::test]
async fn les_applications_et_debian_sont_programmes_dans_la_meme_transaction() {
    let bench = bench();
    let db = bench.database.open();
    crate::web::testing::debian_media();
    db.execute_batch(INSTALLABLE).unwrap();
    db.execute(
        "INSERT INTO settings(key,value) VALUES ('ansible_ssh_pubkey',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif"],
    )
    .unwrap();
    let mut body: Value = serde_json::from_str(include_str!(
        "../../../../../console/contract/install-debian-request.json"
    ))
    .unwrap();
    let route = "/admin/api/devices/7/install/debian";
    body["applications"] =
        json!([nextcloud(), {"application":"inconnue","settings":{},"facade":{"mode":"public"}}]);
    assert_error(
        &post(&bench, ROOT, route, body.clone()).await,
        422,
        "invalid_request",
    );
    let count = |table| {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(count("actions"), 0);
    assert_eq!(count("application_installs"), 0);
    body["applications"] = json!([nextcloud()]);
    account(&bench, "installateur", &[Permission::Deploy]);
    assert_eq!(
        post(&bench, "installateur", route, body.clone())
            .await
            .status,
        403
    );
    assert_eq!(count("actions"), 0);

    let reply = post(&bench, ROOT, route, body).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let item = &get(&bench, ROOT, "/admin/api/devices/7/applications").await["items"][0];
    assert_eq!(item["application"], "nextcloud");
    assert_eq!(item["status"], "pending");
    assert_eq!(
        item["machine_action_id"],
        db.query_row("SELECT id FROM actions", [], |row| row.get::<_, i64>(0))
            .unwrap()
    );
    let path = "/admin/api/devices/7/applications";
    let mut second = nextcloud();
    second["application"] = json!("dolibarr");
    second["settings"]
        .as_object_mut()
        .unwrap()
        .remove("smtp_password");
    second["settings"]["company"] = json!("Société exemple");
    second["settings"]["country"] = json!("FR");
    assert_eq!(post(&bench, ROOT, path, second.clone()).await.status, 409);
    db.execute_batch(
        "UPDATE actions SET status='success';
         INSERT INTO installations(machine_id,action_id,install_status,ansible_status)
         SELECT 7,id,'success','no_role' FROM actions;",
    )
    .unwrap();
    let reply = post(&bench, ROOT, path, second).await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    assert_eq!(
        get(&bench, ROOT, path).await["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn la_fiche_des_systemes_rpm_suit_la_disponibilite_de_compose() {
    let bench = bench();
    let db = bench.database.open();
    db.execute_batch(
        "INSERT INTO machines(id,mac,install_config_json)
         VALUES(27,'02:00:00:00:00:27','{\"distro\":\"rocky\",\"version_full\":\"9\"}');
         INSERT INTO actions(id,machine_id,type,status,token)
         VALUES(28,27,'install_only','success','test-lot-5');
         INSERT INTO installations(machine_id,action_id,install_status,ansible_status)
         VALUES(27,28,'success','no_role');",
    )
    .unwrap();
    let path = "/admin/api/devices/27/applications";
    let rocky = get(&bench, ROOT, path).await;
    assert_eq!(rocky["ready"], false);
    assert!(rocky["unavailable"]
        .as_str()
        .unwrap()
        .contains("dépôts officiels"));
    let refused = post(&bench, ROOT, path, nextcloud()).await;
    assert_eq!(refused.status, 422, "{}", refused.body);
    assert!(refused.body.contains("dépôts officiels"));
    db.execute(
        "UPDATE machines SET install_config_json=?1 WHERE id=27",
        [r#"{"distro":"fedora","version_full":"45"}"#],
    )
    .unwrap();
    let fedora = get(&bench, ROOT, path).await;
    assert_eq!(fedora["ready"], true);
    assert!(fedora.get("unavailable").is_none());
}
