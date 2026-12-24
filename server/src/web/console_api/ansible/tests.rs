// SPDX-License-Identifier: LGPL-3.0-only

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
