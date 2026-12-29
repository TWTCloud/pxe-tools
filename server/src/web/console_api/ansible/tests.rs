// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT,
};
use crate::web::{access::Permission, devices::approved_sources, testing::RoutingReply};
use serde_json::{json, Value};

const SETTINGS: &str = "/admin/api/settings/ansible";
const REPOSITORY: &str = "https://git.example.test/config.git";
const PLAYBOOK: &str = "playbooks/base.yml";
/// Lit les appareils et les automatise, sans être administrateur.
const AUTOMATE: &str = "automate";

fn set(bench: &Bench, key: &str, value: &str) {
    bench
        .database
        .open()
        .execute(
            "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
            [key, value],
        )
        .unwrap();
}

fn module_ready(bench: &Bench) {
    let status = json!({ "state": "ready", "checked_at": crate::now() });
    set(bench, "ansible_runtime_status", &status.to_string());
}

/// Ce que le service publie après avoir vérifié le profil Git.
fn candidate(bench: &Bench, content: &str) {
    let scope = [REPOSITORY, "main", "pxe/profile.json", ""].join("\0");
    let candidate = json!({
        "profile_fingerprint": approved_sources::fingerprint(&scope),
        "checked_at": crate::now(),
        "revision": "a".repeat(40),
        "playbooks": { "base": PLAYBOOK },
        "files": { (PLAYBOOK): { "content": content, "sha256": approved_sources::fingerprint(content) } },
    });
    set(bench, "ansible_approved_candidate", &candidate.to_string());
}

/// Un modèle qui donne des variables supplémentaires au playbook `base`.
fn model_with_variables(bench: &Bench, name: &str, variables: &str) {
    bench
        .database
        .open()
        .execute(
            "INSERT INTO presets(name,distro,admin_user_login,ansible_role,ansible_extra_vars)
             VALUES(?1,'debian','technique','base',?2)",
            [name, variables],
        )
        .unwrap();
}

fn approved_variables(bench: &Bench) -> Vec<(String, String)> {
    let db = bench.database.open();
    let mut statement = db
        .prepare("SELECT key,value FROM settings WHERE key LIKE 'ansible_approved_variables:%'")
        .unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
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
async fn coffre_jamais_relu() {
    let bench = Bench::new();
    let vault = format!("{SETTINGS}/vault");
    let password = "mot-fictif-du-coffre";
    let body = format!(r#"{{"password":"{password}"}}"#);
    let refused = send(&bench, ROOT, "POST", &vault, &body).await;
    assert_error(&refused, 409, "conflict");

    module_ready(&bench);
    let reply = send(&bench, ROOT, "POST", &vault, &body).await;
    // Le coffre vit en mémoire partagée, que seul Linux fournit.
    if cfg!(target_os = "linux") {
        assert_eq!(answered(&reply, 200), json!({ "pending": true }));
        std::fs::remove_file("/dev/shm/pxe-vault/unlock").unwrap();
    }
    assert!(!reply.body.contains(password), "{}", reply.body);
    let view = get(&bench, ROOT, SETTINGS).await;
    assert!(!view.to_string().contains(password));
    let stored: i64 = bench
        .database
        .open()
        .query_row(
            "SELECT COUNT(*) FROM settings WHERE instr(value,?1)>0",
            [password],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0);
    let read = bench.send("GET", &vault, &bench.cookie(ROOT), "").await;
    assert_error(&read, 405, "method_not_allowed");
}

#[tokio::test]
async fn approbation_perimee_409() {
    let bench = Bench::new();
    for (key, value) in [
        ("ansible_repo_url", REPOSITORY),
        ("ansible_repo_branch", "main"),
        ("ansible_repo_profile", "pxe/profile.json"),
        ("ansible_approved_sources", "on"),
    ] {
        set(&bench, key, value);
    }
    let approve = format!("{SETTINGS}/approve");
    let body = |view: &Value| {
        json!({ "playbook": "base", "digest": view["approval"]["candidate"]["playbooks"][0]["digest"] })
            .to_string()
    };

    candidate(&bench, "- hosts: all\n");
    let first = get(&bench, ROOT, SETTINGS).await;
    assert_eq!(
        first["approval"]["candidate"]["playbooks"][0]["approved"],
        false
    );
    assert_eq!(
        first["approval"]["candidate"]["playbooks"][0]["changes"],
        Value::Null
    );

    // Les fichiers changent entre la lecture et l’approbation.
    candidate(&bench, "- hosts: all\n  become: true\n");
    let stale = send(&bench, ROOT, "POST", &approve, &body(&first)).await;
    assert_error(&stale, 409, "conflict");

    let current = get(&bench, ROOT, SETTINGS).await;
    let saved = send(&bench, ROOT, "POST", &approve, &body(&current)).await;
    assert_eq!(
        answered(&saved, 200)["approval"]["candidate"]["playbooks"][0]["approved"],
        true
    );

    candidate(&bench, "- hosts: atelier\n");
    model_with_variables(&bench, "Atelier", r#"{"site":"demo"}"#);
    let changed = get(&bench, ROOT, SETTINGS).await;
    let playbook = &changed["approval"]["candidate"]["playbooks"][0];
    assert_eq!(playbook["approved"], false);
    assert_eq!(playbook["changes"]["modified"], json!([PLAYBOOK]));
    assert_same_keys(
        &changed,
        include_str!("../../../../../console/contract/settings-ansible.json"),
    );
}

#[tokio::test]
async fn les_variables_s_approuvent_telles_que_montrees() {
    let bench = Bench::new();
    let approve = format!("{SETTINGS}/approve-variables");
    let saved = r#"{"site":"démo"}"#;
    model_with_variables(&bench, "Atelier", saved);
    model_with_variables(&bench, "Fichier", "@vars.yml");
    set(&bench, "github_push_token", "jeton-fictif");
    set(&bench, "ansible_repo_webhook_secret", "secret-fictif");

    // Sans approbation exigée, rien n’est à relire.
    let view = get(&bench, ROOT, SETTINGS).await;
    assert_eq!(view["approval"], Value::Null);
    assert!(!view.to_string().contains("vars.yml"), "{view}");

    // Les variables se relisent même sans profil Git vérifié.
    set(&bench, "ansible_approved_sources", "on");
    let view = get(&bench, ROOT, SETTINGS).await;
    assert_eq!(view["approval"]["candidate"], Value::Null);
    let [file, object] = view["approval"]["variables"].as_array().unwrap().as_slice() else {
        panic!("{view}");
    };
    assert_eq!(file["text"], "@vars.yml");
    assert_eq!(file["approvable"], false);
    assert_eq!(object["playbook"], "base");
    assert_eq!(object["used_by"], json!(["modèle Atelier"]));
    assert_eq!(object["text"], "{\n  \"site\": \"d\\u{e9}mo\"\n}");
    assert_eq!(object["approvable"], true);
    assert_eq!(object["approved"], false);
    for secret in ["jeton-fictif", "secret-fictif"] {
        assert!(!view.to_string().contains(secret), "{secret} : {view}");
    }

    let body = |entry: &Value| json!({ "digest": entry["digest"] }).to_string();
    let refused = send(&bench, ROOT, "POST", &approve, &body(file)).await;
    assert_error(&refused, 409, "conflict");
    let incomplete = send(&bench, ROOT, "POST", &approve, "{}").await;
    assert_error(&incomplete, 422, "invalid_request");
    assert!(approved_variables(&bench).is_empty());

    let reply = answered(&send(&bench, ROOT, "POST", &approve, &body(object)).await, 200);
    assert_eq!(reply["approval"]["variables"][0]["approved"], false);
    assert_eq!(reply["approval"]["variables"][1]["approved"], true);
    // Le réglage que lisent la programmation d’une installation et le worker.
    let key = approved_sources::variables_key("base", saved);
    assert_eq!(approved_variables(&bench), [(key, saved.to_owned())]);
    let plan = json!({ "ansible_role": "base", "ansible_extra_vars": saved });
    assert!(approved_sources::variables_approved(&bench.database.open(), &plan).unwrap());
}

#[tokio::test]
async fn des_variables_changees_depuis_leur_lecture_se_relisent() {
    let bench = Bench::new();
    let approve = format!("{SETTINGS}/approve-variables");
    set(&bench, "ansible_approved_sources", "on");
    model_with_variables(&bench, "Atelier", r#"{"site":"demo"}"#);
    let body = |view: &Value| {
        json!({ "digest": view["approval"]["variables"][0]["digest"] }).to_string()
    };
    let read = get(&bench, ROOT, SETTINGS).await;

    let change = |variables: &str| {
        bench
            .database
            .open()
            .execute("UPDATE presets SET ansible_extra_vars=?1", [variables])
            .unwrap();
    };
    change(r#"{"site":"valeur-fictive"}"#);
    let stale = send(&bench, ROOT, "POST", &approve, &body(&read)).await;
    assert_error(&stale, 409, "conflict");
    assert!(!stale.body.contains("valeur-fictive"), "{}", stale.body);
    assert!(approved_variables(&bench).is_empty());

    let current = get(&bench, ROOT, SETTINGS).await;
    let saved = answered(&send(&bench, ROOT, "POST", &approve, &body(&current)).await, 200);
    assert_eq!(saved["approval"]["variables"][0]["approved"], true);

    // Une approbation ne suit pas les variables qui changent après elle.
    change(r#"{"site":"autre"}"#);
    let changed = get(&bench, ROOT, SETTINGS).await;
    assert_eq!(changed["approval"]["variables"][0]["approved"], false);
}

#[tokio::test]
async fn seul_un_administrateur_approuve_les_variables() {
    let bench = Bench::new();
    let approve = format!("{SETTINGS}/approve-variables");
    set(&bench, "ansible_approved_sources", "on");
    model_with_variables(&bench, "Atelier", r#"{"site":"valeur-fictive"}"#);
    account(
        &bench,
        AUTOMATE,
        &[
            Permission::DevicesRead,
            Permission::Deploy,
            Permission::Ansible,
        ],
    );
    let view = get(&bench, ROOT, SETTINGS).await;
    let body = json!({ "digest": view["approval"]["variables"][0]["digest"] }).to_string();

    let denied = send(&bench, AUTOMATE, "POST", &approve, &body).await;
    assert_error(&denied, 403, "forbidden");
    assert!(approved_variables(&bench).is_empty());
    let hidden = bench
        .send("GET", SETTINGS, &bench.cookie(AUTOMATE), "")
        .await;
    assert_error(&hidden, 403, "forbidden");
    assert!(!hidden.body.contains("valeur-fictive"), "{}", hidden.body);
    let read = bench.send("GET", &approve, &bench.cookie(ROOT), "").await;
    assert_error(&read, 405, "method_not_allowed");
}

#[tokio::test]
async fn la_lecture_des_reglages_donne_seulement_le_bilan_des_variables() {
    let bench = Bench::new();
    let reader = "lecteur";
    account(&bench, reader, &[Permission::SettingsRead]);
    let me = "/admin/api/me";
    let section_visible = |view: Value| {
        view["sections"]
            .as_array()
            .unwrap()
            .contains(&json!("ansible"))
    };
    assert!(!section_visible(get(&bench, reader, me).await));
    assert_eq!(
        get(&bench, reader, SETTINGS).await,
        json!({ "variable_status": null })
    );

    set(&bench, "ansible_approved_sources", "on");
    let approved = r#"{"site":"atelier"}"#;
    model_with_variables(&bench, "Atelier", approved);
    model_with_variables(&bench, "Salle", r#"{"site":"salle"}"#);
    model_with_variables(&bench, "Fichier", "@vars.yml");
    set(
        &bench,
        &approved_sources::variables_key("base", approved),
        approved,
    );
    assert!(section_visible(get(&bench, reader, me).await));
    assert_eq!(
        get(&bench, reader, SETTINGS).await,
        json!({ "variable_status": { "approved": 1, "pending": 1, "blocked": 1 } })
    );
    let view = get(&bench, ROOT, SETTINGS).await;
    let variables = view["approval"]["variables"].as_array().unwrap();
    let pending = variables
        .iter()
        .find(|entry| entry["approvable"] == true && entry["approved"] == false)
        .unwrap();
    let body = json!({ "digest": pending["digest"] }).to_string();
    let refused = send(
        &bench,
        reader,
        "POST",
        &format!("{SETTINGS}/approve-variables"),
        &body,
    )
    .await;
    assert_error(&refused, 403, "forbidden");
    assert_eq!(approved_variables(&bench).len(), 1);
}

#[tokio::test]
async fn les_reglages_ansible_reprennent_les_controles_des_pages() {
    let bench = Bench::new();
    let git = format!("{SETTINGS}/git");
    let module = format!("{SETTINGS}/module");
    let repository = |url: &str| {
        json!({
            "sync_presets": false, "repo_url": url, "repo_branch": "main", "repo_profile": "",
            "approved_sources": false, "github_user": "",
        })
        .to_string()
    };
    let refused = send(&bench, ROOT, "PUT", &git, &repository("ailleurs")).await;
    assert_field(&refused, "repo_url");
    let saved = send(&bench, ROOT, "PUT", &git, &repository(REPOSITORY)).await;
    assert_eq!(answered(&saved, 200)["git"]["repo_url"], REPOSITORY);

    let settings = |key: &str| {
        json!({ "enabled": true, "target_user": "", "ssh_pubkey": key, "playbooks_dir": null, "webhook_enabled": false })
            .to_string()
    };
    let refused = send(&bench, ROOT, "PUT", &module, &settings("")).await;
    assert_error(&refused, 409, "conflict");
    module_ready(&bench);
    let refused = send(&bench, ROOT, "PUT", &module, &settings("pas une clé")).await;
    assert_field(&refused, "ssh_pubkey");
    let saved = send(&bench, ROOT, "PUT", &module, &settings("")).await;
    assert_eq!(answered(&saved, 200)["module"]["enabled"], true);

    account(
        &bench,
        AUTOMATE,
        &[Permission::DevicesRead, Permission::Ansible],
    );
    let denied = bench
        .send("GET", SETTINGS, &bench.cookie(AUTOMATE), "")
        .await;
    assert_error(&denied, 403, "forbidden");
}

#[tokio::test]
async fn les_commandes_ansible_suivent_le_droit() {
    let bench = Bench::new();
    account(
        &bench,
        AUTOMATE,
        &[Permission::DevicesRead, Permission::Ansible],
    );
    bench
        .database
        .open()
        .execute_batch(
            r#"INSERT INTO machines(id,mac,hostname,status,install_config_json)
                 VALUES(1,'02:00:00:00:00:01','atelier-01','installed','{"ansible_role":"base"}');"#,
        )
        .unwrap();
    set(&bench, "ansible_enabled", "on");
    let redeploy = "/admin/api/devices/1/ansible/redeploy";

    let denied = send(&bench, super::super::tests::ATELIER, "POST", redeploy, "{}").await;
    assert_error(&denied, 403, "forbidden");
    let sheet = get(&bench, super::super::tests::ATELIER, "/admin/api/devices/1").await;
    assert_eq!(sheet["ansible"], Value::Null);

    let sheet = get(&bench, AUTOMATE, "/admin/api/devices/1").await;
    assert_eq!(sheet["ansible"]["redeploy"]["allowed"], true);
    assert_eq!(
        sheet["ansible"]["retry"]["reason"],
        "Aucune phase Ansible en échec."
    );

    let queued = answered(&send(&bench, AUTOMATE, "POST", redeploy, "{}").await, 202);
    assert_same_keys(
        &queued,
        include_str!("../../../../../console/contract/device-ansible.json"),
    );
    // Demandé deux fois, le redéploiement reste une seule tâche.
    let again = answered(&send(&bench, AUTOMATE, "POST", redeploy, "{}").await, 202);
    assert_eq!(again["job_id"], queued["job_id"]);
    let retry = send(
        &bench,
        AUTOMATE,
        "POST",
        "/admin/api/devices/1/ansible/retry",
        "{}",
    )
    .await;
    assert_error(&retry, 409, "conflict");
    let unknown = send(
        &bench,
        AUTOMATE,
        "POST",
        "/admin/api/devices/99/ansible/pull",
        "{}",
    )
    .await;
    assert_error(&unknown, 404, "not_found");

    let automatic = "/admin/api/devices/1/ansible/auto-deploy";
    let saved = send(&bench, AUTOMATE, "PUT", automatic, r#"{"enabled":true}"#).await;
    assert_eq!(answered(&saved, 200), json!({ "enabled": true }));
    let sheet = get(&bench, AUTOMATE, "/admin/api/devices/1").await;
    assert_eq!(sheet["ansible"]["auto_deploy"], true);
}
