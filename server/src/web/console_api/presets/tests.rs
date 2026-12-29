// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT};
use crate::web::{access::Permission, testing::RoutingReply};
use serde_json::{json, Value};

const READER: &str = "lecteur";
/// Peut modifier les modèles, sans le droit Ansible ni la consultation de l’inventaire.
const EDITOR: &str = "redacteur";

fn bench() -> Bench {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO presets(id,name,description,distro,version_full,admin_user_login,
                                 admin_user_pwhash,admin_user_password_cipher,admin_user_pubkeys)
               VALUES(1,'Poste','Bureau','debian','13.7.0','exploitant','empreinte-fictive',
                      'chiffre-fictif','ssh-ed25519 cle-fictive'),
                     (2,'Libre','','ubuntu','24.04.1','exploitant',NULL,NULL,NULL);
             INSERT INTO machines(id,mac,status,preset_id)
               VALUES(1,'02:00:00:00:00:01','discovered',1);",
        )
        .unwrap();
    account(&bench, READER, &[Permission::PresetsRead]);
    account(&bench, EDITOR, &[Permission::PresetsRead, Permission::PresetsEdit]);
    bench
}

fn seed(bench: &Bench, sql: &str) {
    bench.database.open().execute_batch(sql).unwrap();
}

fn stored(bench: &Bench, column: &str, id: i64) -> Option<String> {
    bench
        .database
        .open()
        .query_row(&format!("SELECT {column} FROM presets WHERE id=?1"), [id], |row| row.get(0))
        .unwrap()
}

fn answered(reply: &RoutingReply, status: u16) -> Value {
    assert_eq!(reply.status, status, "{}", reply.body);
    serde_json::from_str(&reply.body).unwrap()
}

fn assert_field(reply: &RoutingReply, field: &str) {
    assert_error(reply, 422, "invalid_request");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], field, "{error}");
}

async fn send(bench: &Bench, user: &str, method: &str, path: &str, body: &str) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, path, &headers, body).await
}

#[tokio::test]
async fn aucun_secret_dans_un_modele() {
    let bench = bench();
    let list = get(&bench, ROOT, "/admin/api/presets").await;
    assert_same_keys(&list, include_str!("../../../../../console/contract/presets.json"));
    let shown = list.to_string();
    for secret in ["empreinte-fictive", "chiffre-fictif", "cle-fictive", "exploitant"] {
        assert!(!shown.contains(secret), "{secret} : {shown}");
    }

    // Un compte qui ne peut que consulter ne se voit proposer aucune action.
    let read_only = get(&bench, READER, "/admin/api/presets").await;
    assert!(read_only["presets"]
        .as_array()
        .unwrap()
        .iter()
        .all(|preset| preset["actions"].is_null()));
    let refused = send(&bench, READER, "DELETE", "/admin/api/presets/2", "{}").await;
    assert_error(&refused, 403, "forbidden");
}

#[tokio::test]
async fn un_modele_rpm_garde_ses_cles_et_son_playbook() {
    let bench = bench();
    let reply = send(
        &bench,
        ROOT,
        "POST",
        "/admin/api/presets",
        r#"{
        "family":"rocky","name":"Serveur Rocky","version":"9","login":"admin",
        "password":"phrase-de-demo","admin_user_pubkeys":"ssh-ed25519 AAAA","ansible_role":"serveur"
    }"#,
    )
    .await;
    let model = answered(&reply, 201);
    let path = format!("/admin/api/presets/{}", model["id"].as_str().unwrap());
    let model = get(&bench, ROOT, &path).await;
    assert_eq!(model["admin_user_pubkeys"], "ssh-ed25519 AAAA");
    assert_eq!(model["ansible"]["role"], "serveur");
    let reply = send(&bench, ROOT, "PUT", &path, r#"{
        "name":"Serveur Rocky","version":"9","login":"admin","admin_user_pubkeys":"-----BEGIN OPENSSH PRIVATE KEY-----"
    }"#).await;
    assert_field(&reply, "admin_user_pubkeys");
    let reply = send(
        &bench,
        ROOT,
        "PUT",
        &path,
        r#"{"name":"Rocky","version":"9","login":"admin"}"#,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        get(&bench, ROOT, &path).await["admin_user_pubkeys"],
        "ssh-ed25519 AAAA"
    );
}

#[tokio::test]
async fn un_modele_utilise_ne_se_supprime_pas() {
    let bench = bench();
    let used = send(&bench, ROOT, "DELETE", "/admin/api/presets/1", "{}").await;
    assert_error(&used, 409, "in_use");
    let removed = send(&bench, ROOT, "DELETE", "/admin/api/presets/2", "{}").await;
    assert_eq!(removed.status, 200, "{}", removed.body);
    let unknown = send(&bench, ROOT, "DELETE", "/admin/api/presets/2", "{}").await;
    assert_error(&unknown, 404, "not_found");
}

#[tokio::test]
async fn la_copie_refuse_un_nom_pris() {
    let bench = bench();
    let path = "/admin/api/presets/1/duplicate";
    let copied = send(&bench, ROOT, "POST", path, r#"{"name":"Poste bis"}"#).await;
    assert_eq!(copied.status, 201, "{}", copied.body);
    let taken = send(&bench, ROOT, "POST", path, r#"{"name":"Poste bis"}"#).await;
    assert_error(&taken, 409, "name_taken");
    let empty = send(&bench, ROOT, "POST", path, r#"{"name":"  "}"#).await;
    assert_error(&empty, 422, "invalid_name");
}

#[tokio::test]
async fn le_detail_et_les_reglages_respectent_le_contrat() {
    let bench = bench();
    seed(&bench, r#"INSERT INTO presets(id,name,distro,variant,version_full,admin_user_login)
                      VALUES(3,'Atelier','windows','netboot','iso:ab:1','');
        UPDATE machines SET inventory_json='{"boot_mac":"02-00-00-00-00-01","inventory":{"boot_mode":"UEFI"},"disks":[{"name":"sda","model":"Disque fictif","serial":"SERIE-FICTIVE","size_bytes":1000}],"interfaces":[{"name":"eno1","mac":"02:00:00:00:00:01"}]}' WHERE id=1;
        UPDATE presets SET based_on_machine_id=1 WHERE id=1;"#);

    let windows = get(&bench, ROOT, "/admin/api/presets/3").await;
    assert_same_keys(&windows, include_str!("../../../../../console/contract/preset.json"));
    assert_eq!(windows["method"], "winpe");
    assert_eq!(windows["edition"]["available"], false);

    let debian = get(&bench, ROOT, "/admin/api/presets/1").await;
    assert_eq!(debian["has_password"], true);
    for secret in ["empreinte-fictive", "chiffre-fictif"] {
        assert!(!debian.to_string().contains(secret), "{debian}");
    }

    assert_eq!(debian["media"], json!({"ready": false, "missing": []}));
    seed(&bench, "INSERT INTO catalog_entries(id,distro,version_full,major,arch,extract_method)
                    VALUES(4,'debian','13.7.0',13,'arm64','direct');");
    let offered = get(&bench, ROOT, "/admin/api/presets/1").await;
    assert_eq!(offered["media"]["missing"], json!([{"image": "4", "version": "13.7.0", "arch": "arm64"}]));

    let deployment = get(&bench, ROOT, "/admin/api/presets/1/deployment").await;
    assert_same_keys(&deployment, include_str!("../../../../../console/contract/preset-deployment.json"));
    assert_eq!(deployment["reference"]["disks"][0]["path"], "/dev/sda");
    assert_eq!(deployment["reference"]["boot_mode"], "UEFI");
    assert_eq!(deployment["reference"]["boot_mac"], "02:00:00:00:00:01");
    for secret in ["empreinte-fictive", "chiffre-fictif"] {
        assert!(!deployment.to_string().contains(secret), "{deployment}");
    }
    // Sans la consultation des appareils, aucun inventaire ne sort.
    assert!(get(&bench, EDITOR, "/admin/api/presets/1/deployment").await["reference"].is_null());
    assert!(get(&bench, EDITOR, "/admin/api/presets/1").await["ansible"].is_null());

    let choices = get(&bench, ROOT, "/admin/api/presets/options").await;
    assert_same_keys(&choices, include_str!("../../../../../console/contract/preset-options.json"));

    for path in ["presets/1", "presets/1/deployment", "presets/1/export", "presets/options"] {
        let path = format!("/admin/api/{path}");
        let refused = bench.send("GET", &path, &bench.cookie(READER), "").await;
        assert_error(&refused, 403, "forbidden");
    }
}

#[tokio::test]
async fn les_familles_se_creent_et_un_mot_de_passe_vide_conserve_l_ancien() {
    let bench = bench();
    let path = "/admin/api/presets";
    let debian = r#"{"family":"debian","name":"Neuf","codename":"trixie","login":"exploitant","password":"mot-de-passe-fictif"}"#;
    let created = answered(&send(&bench, EDITOR, "POST", path, debian).await, 201);
    assert!(created["id"].is_string());
    assert_error(&send(&bench, EDITOR, "POST", path, debian).await, 409, "name_taken");
    assert_field(
        &send(&bench, EDITOR, "POST", path, r#"{"family":"debian","name":"Court","login":"exploitant","password":"court"}"#).await,
        "password",
    );
    assert_field(
        &send(&bench, EDITOR, "POST", path, r#"{"family":"ubuntu","name":"Racine","login":"root","password":"mot-de-passe-fictif"}"#).await,
        "login",
    );
    assert_error(&send(&bench, READER, "POST", path, debian).await, 403, "forbidden");

    let ubuntu = r#"{"family":"ubuntu","name":"Serveur","version":"24.04","login":"exploitant","password":"mot-de-passe-fictif"}"#;
    let id: i64 = answered(&send(&bench, EDITOR, "POST", path, ubuntu).await, 201)["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let hash = stored(&bench, "admin_user_pwhash", id);
    let changed = r#"{"name":"Serveur 2","version":"24.04","login":"exploitant","password":""}"#;
    answered(&send(&bench, EDITOR, "PUT", &format!("{path}/{id}"), changed).await, 200);
    assert_eq!(stored(&bench, "admin_user_pwhash", id), hash);
    assert_eq!(stored(&bench, "name", id).as_deref(), Some("Serveur 2"));

    // Le même envoi sur le modèle Debian ne touche ni à l’empreinte ni au mot de passe chiffré.
    let changed = r#"{"name":"Poste","description":"Accueil","login":"exploitant"}"#;
    answered(&send(&bench, EDITOR, "PUT", &format!("{path}/1"), changed).await, 200);
    assert_eq!(stored(&bench, "admin_user_pwhash", 1).as_deref(), Some("empreinte-fictive"));
    assert_eq!(stored(&bench, "admin_user_password_cipher", 1).as_deref(), Some("chiffre-fictif"));
    let playbook = r#"{"name":"Poste","login":"exploitant","ansible_role":"baseline"}"#;
    assert_error(&send(&bench, EDITOR, "PUT", &format!("{path}/1"), playbook).await, 403, "forbidden");
    assert_error(&send(&bench, READER, "PUT", &format!("{path}/1"), changed).await, 403, "forbidden");
    assert_error(&send(&bench, ROOT, "PUT", &format!("{path}/99"), changed).await, 404, "not_found");
}

#[tokio::test]
async fn les_reglages_debian_s_enregistrent_champ_par_champ() {
    let bench = bench();
    let path = "/admin/api/presets/1/deployment";
    answered(&send(&bench, EDITOR, "PUT", path, r#"{"fields":{"language":"fr"}}"#).await, 200);
    let saved = stored(&bench, "advanced_config_json", 1).unwrap();
    assert!(saved.contains(r#""language":"fr""#), "{saved}");
    assert_field(&send(&bench, EDITOR, "PUT", path, r#"{"fields":{"upgrade":"jamais"}}"#).await, "upgrade");
    assert_error(&send(&bench, EDITOR, "PUT", path, r#"{"fields":{"inconnu":"x"}}"#).await, 422, "invalid_request");
    assert_error(
        &send(&bench, EDITOR, "PUT", path, r#"{"fields":{"based_on_machine_id":"1"}}"#).await,
        403,
        "forbidden",
    );
    assert_error(&send(&bench, READER, "PUT", path, r#"{"fields":{"language":"en"}}"#).await, 403, "forbidden");
}

#[tokio::test]
async fn export_sans_secret() {
    let bench = bench();
    seed(&bench, r#"UPDATE presets SET ansible_extra_vars='{"cle":"valeur-fictive"}',
        advanced_config_json='{"mirror":{"proxy":"http://nom:secret-fictif@proxy.example:3128"}}' WHERE id=1;"#);
    let export = get(&bench, ROOT, "/admin/api/presets/1/export").await;
    for key in ["admin_user_pwhash", "admin_user_password_cipher", "based_on_machine_id"] {
        assert!(export.get(key).is_none(), "{key} : {export}");
    }
    let shown = export.to_string();
    for secret in ["empreinte-fictive", "chiffre-fictif", "secret-fictif"] {
        assert!(!shown.contains(secret), "{secret} : {shown}");
    }
    assert!(shown.contains("proxy.example:3128"), "{shown}");
    assert!(shown.contains("valeur-fictive"), "{shown}");
    let without_ansible = get(&bench, EDITOR, "/admin/api/presets/1/export").await;
    assert!(!without_ansible.to_string().contains("valeur-fictive"), "{without_ansible}");
}

#[tokio::test]
async fn la_configuration_json_suit_le_contrat_de_l_export() {
    let bench = bench();
    seed(
        &bench,
        "UPDATE presets SET ansible_role='baseline' WHERE id=2;",
    );
    for user in [EDITOR, ROOT] {
        let reply = bench
            .send("GET", "/presets/2.json", &bench.cookie(user), "")
            .await;
        assert_eq!(reply.status, 200);
        let config: Value = serde_json::from_str(&reply.body).unwrap();
        let export = get(&bench, user, "/admin/api/presets/2/export").await;
        assert!(
            config == export,
            "Les deux adresses suivent le même contrat JSON."
        );
    }
}

#[tokio::test]
async fn la_configuration_json_decrit_le_modele() {
    let bench = bench();
    let reply = bench
        .send("GET", "/presets/2.json", &bench.cookie(EDITOR), "")
        .await;
    assert_eq!(reply.status, 200);
    let config: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(config["name"], "Libre");
    assert_eq!(config["distro"], "ubuntu");
    assert!(reply.headers.contains("content-type: application/json"));
    assert!(reply.headers.contains("cache-control: no-store"));

    let refused = bench
        .send("GET", "/presets/2.json", &bench.cookie(READER), "")
        .await;
    assert_eq!(refused.status, 403);
}

#[tokio::test]
async fn import_de_meme_nom_met_a_jour() {
    let bench = bench();
    seed(&bench, r#"UPDATE presets SET ansible_role='baseline',
        advanced_config_json='{"mirror":{"proxy":"http://nom:secret-fictif@proxy.example:3128"}}' WHERE id=1;"#);
    let mut file = get(&bench, EDITOR, "/admin/api/presets/1/export").await;
    file["description"] = "Poste de l’accueil".into();
    let path = "/admin/api/presets/import";
    let body = |file: &Value| json!({"preset": file}).to_string();

    let imported = answered(&send(&bench, EDITOR, "POST", path, &body(&file)).await, 201);
    assert_eq!(imported, json!({"id":"1","replaced":true}));
    assert_eq!(stored(&bench, "description", 1).as_deref(), Some("Poste de l’accueil"));
    // Le fichier ne portait aucun secret : ceux du serveur restent, le playbook aussi.
    assert_eq!(stored(&bench, "admin_user_pwhash", 1).as_deref(), Some("empreinte-fictive"));
    assert_eq!(stored(&bench, "admin_user_password_cipher", 1).as_deref(), Some("chiffre-fictif"));
    assert_eq!(stored(&bench, "ansible_role", 1).as_deref(), Some("baseline"));
    assert!(stored(&bench, "advanced_config_json", 1).unwrap().contains("secret-fictif"));

    let mut account = file.clone();
    account["admin_user_login"] = "root".into();
    assert_field(&send(&bench, EDITOR, "POST", path, &body(&account)).await, "preset");
    let short = json!({"preset": file, "password": "court"}).to_string();
    assert_field(&send(&bench, EDITOR, "POST", path, &short).await, "password");
    let mut playbook = file.clone();
    playbook["ansible_role"] = "baseline".into();
    assert_error(&send(&bench, EDITOR, "POST", path, &body(&playbook)).await, 403, "forbidden");
    assert_error(&send(&bench, READER, "POST", path, &body(&file)).await, 403, "forbidden");

    // Un fichier qui dépasse la limite commune des demandes passe quand même.
    file["name"] = "Copie".into();
    file["description"] = "d".repeat(100_000).into();
    let new = json!({"preset": file, "password": "mot-de-passe-fictif"}).to_string();
    let created = answered(&send(&bench, EDITOR, "POST", path, &new).await, 201);
    assert_eq!(created["replaced"], false);
}

#[tokio::test]
async fn la_page_d_import_garde_ce_que_l_export_retire() {
    let bench = bench();
    seed(&bench, r#"UPDATE presets SET based_on_machine_id=1,ansible_role='baseline',ansible_extra_vars='{"site":"demo"}',
        advanced_config_json='{"mirror":{"proxy":"http://nom:secret-fictif@proxy.example:3128"}}' WHERE id=1;"#);
    for user in [EDITOR, ROOT] {
        let mut file = get(&bench, user, "/presets/1.json").await;
        file["description"] = user.into();
        let form = form_urlencoded::Serializer::new(String::new())
            .append_pair("preset_json_raw", &file.to_string())
            .finish();
        let headers = format!(
            "{}Content-Type: application/x-www-form-urlencoded\r\n{ORIGIN}",
            bench.cookie(user)
        );
        let imported = bench.send("POST", "/presets/import", &headers, &form).await;
        assert_eq!(imported.status, 303, "{}", imported.body);
        assert_eq!(stored(&bench, "description", 1).as_deref(), Some(user));
        assert_eq!(stored(&bench, "admin_user_pwhash", 1).as_deref(), Some("empreinte-fictive"));
        assert_eq!(stored(&bench, "admin_user_password_cipher", 1).as_deref(), Some("chiffre-fictif"));
        assert_eq!(stored(&bench, "ansible_role", 1).as_deref(), Some("baseline"));
        assert!(stored(&bench, "ansible_extra_vars", 1).unwrap().contains("demo"));
        let reference: Option<i64> = bench.database.open()
            .query_row("SELECT based_on_machine_id FROM presets WHERE id=1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(reference, Some(1));
        assert!(stored(&bench, "advanced_config_json", 1).unwrap().contains("secret-fictif"));
    }
}

#[tokio::test]
async fn le_depot_git_se_commande_depuis_la_console() {
    let bench = bench();
    let pull = "/admin/api/presets/git/pull";
    assert_error(&send(&bench, ROOT, "POST", pull, "{}").await, 409, "refused");
    seed(&bench, r#"INSERT OR REPLACE INTO settings(key,value) VALUES
        ('ansible_repo_url','https://git.example/modeles.git'),('preset_git_enabled','on'),
        ('preset_git_conflict:1','{"job_id":7}');"#);
    assert!(answered(&send(&bench, ROOT, "POST", pull, "{}").await, 202)["job_id"].is_string());
    let resolve = "/admin/api/presets/1/git/resolve";
    let keep = r#"{"choice":"keep","conflict":"7"}"#;
    let stale = r#"{"choice":"keep","conflict":"8"}"#;
    assert_error(&send(&bench, ROOT, "POST", resolve, stale).await, 409, "stale");
    assert_error(&send(&bench, READER, "POST", resolve, keep).await, 403, "forbidden");
    answered(&send(&bench, ROOT, "POST", resolve, keep).await, 202);
    assert_error(&send(&bench, ROOT, "POST", resolve, keep).await, 409, "busy");
    answered(&send(&bench, ROOT, "POST", "/admin/api/presets/1/git/publish", "{}").await, 202);
    let unknown = send(&bench, ROOT, "POST", "/admin/api/presets/99/git/publish", "{}").await;
    assert_error(&unknown, 404, "not_found");
}
