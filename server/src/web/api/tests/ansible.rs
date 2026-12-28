// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::web::{devices::approved_sources, testing::master_key};

const REMOTE: &[Permission] = &[Permission::RemoteRead, Permission::RemoteAdd, Permission::Ansible];
const FINGERPRINT: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const SECRET: &str = "mot-fictif";
const FILE: &str = "playbooks/site.yml";

fn setting(bench: &Bench, key: &str, value: &str) {
    bench
        .database
        .open()
        .execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)", [key, value])
        .unwrap();
}

/// Le service a vérifié le dépôt, qui contient ces lignes, et l’approbation est exigée.
fn repository(bench: &Bench, content: &str) -> Value {
    for (key, value) in [
        ("ansible_enabled", "on"),
        ("ansible_repo_url", "https://git.example.test/config.git"),
        ("ansible_repo_branch", "main"),
        ("ansible_repo_profile", "pxe/profile.json"),
        ("ansible_playbooks_dir", ""),
        ("ansible_approved_sources", "on"),
    ] {
        setting(bench, key, value);
    }
    let scope = ["https://git.example.test/config.git", "main", "pxe/profile.json", ""].join("\0");
    let candidate = json!({
        "profile_fingerprint": approved_sources::fingerprint(&scope),
        "checked_at": crate::now(),
        "revision": "a".repeat(40),
        "playbooks": {"site": FILE},
        "files": {(FILE): {"content": content, "sha256": approved_sources::fingerprint(content)}},
    });
    setting(bench, "ansible_approved_candidate", &candidate.to_string());
    candidate
}

fn approve(bench: &Bench, candidate: &Value) {
    let receipt = approved_sources::receipt(candidate, "site").unwrap();
    setting(bench, "ansible_approved_source:site", &receipt);
}

fn new_bench() -> Bench {
    master_key();
    let bench = Bench::new();
    let candidate = repository(&bench, "- hosts: all\n");
    approve(&bench, &candidate);
    bench
}

fn server() -> Value {
    json!({"name": "srv-distant", "address": "192.0.2.10", "playbook": "site", "fingerprint": FINGERPRINT})
}

async fn post(bench: &Bench, token: &str, path: &str, body: &Value) -> RoutingReply {
    bench.send(token, "POST", path, "", &body.to_string()).await
}

async fn play(bench: &Bench, token: &str, path: &str, key: &str) -> RoutingReply {
    bench.send(token, "POST", path, &format!("Idempotency-Key: {key}\r\n"), "{}").await
}

/// Le serveur 1, tel que le worker le laisse après une vérification réussie.
async fn ready(bench: &Bench, token: &str) {
    let added = post(bench, token, "remote-hosts", &server()).await;
    assert_eq!((added.status, parsed(&added)), (201, json!({"id": 1})), "{}", added.body);
    bench.run("UPDATE remote_hosts SET state='ready'");
}

fn remote_jobs(bench: &Bench) -> i64 {
    bench.count("SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'remote:%'")
}

#[tokio::test]
async fn un_serveur_s_ajoute_se_verifie_puis_recoit_son_playbook() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);

    let added = post(&bench, &token, "remote-hosts", &server()).await;
    assert_eq!(added.status, 201, "{}", added.body);
    assert!(added.headers.contains("location: /api/v1/remote-hosts/1"), "{}", added.headers);
    let shown = bench.get(&token, "remote-hosts/1").await;
    assert_eq!(shown["state"], "unverified");
    assert_eq!(shown["identity"], json!({"fingerprint": FINGERPRINT, "source": "given", "by": "exploitation", "presented": null}));
    assert!(shown["public_key"].as_str().unwrap().starts_with("ssh-ed25519 "), "{shown}");
    assert!(shown["created_at"].as_str().unwrap().ends_with('Z'), "{shown}");

    assert_refused(&play(&bench, &token, "remote-hosts/1/runs", "a").await, 409, "server_not_verified", None);
    let verified = post(&bench, &token, "remote-hosts/1/verify", &json!({})).await;
    assert_eq!(verified.status, 201, "{}", verified.body);
    let check = parsed(&verified)["id"].as_i64().unwrap();
    assert!(verified.headers.contains(&format!("location: /api/v1/remote-hosts/1/runs/{check}")), "{}", verified.headers);
    assert_refused(&post(&bench, &token, "remote-hosts/1/verify", &json!({})).await, 409, "server_busy", None);
    bench.run(&format!(
        "UPDATE remote_hosts SET state='ready',checked_at='2026-12-27 10:00:00',checks_json='{{\"connection\":\"yes\"}}';
         UPDATE init_jobs SET status='success',message='Serveur prêt à être configuré',ended_at='2026-12-27 10:00:00' WHERE id={check};"
    ));

    let played = play(&bench, &token, "remote-hosts/1/runs", "commande-1").await;
    assert_eq!(played.status, 201, "{}", played.body);
    let run = parsed(&played)["id"].as_i64().unwrap();
    let path = format!("remote-hosts/1/runs/{run}");
    let waiting = bench.get(&token, &path).await;
    assert_eq!((&waiting["type"], &waiting["status"], &waiting["requested_by"]), (&json!("run"), &json!("pending"), &json!("exploitation")));

    bench.run(&format!(
        "UPDATE init_jobs SET status='failed',message='Provisionnement Ansible KO rc=2 (srv-distant/site)',log='{SECRET}',
           started_at='2026-12-27 10:01:00',ended_at='2026-12-27 10:02:00' WHERE id={run}"
    ));
    let failed = bench.get(&token, &path).await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["message"], "Provisionnement Ansible KO rc=2 (srv-distant/site)");
    assert_eq!(failed["ended_at"], "2026-12-27T10:02:00Z");
    let runs = bench.get(&token, "remote-hosts/1/runs").await;
    assert_eq!(runs["items"][0], failed);
    assert_eq!((&runs["items"][1]["type"], &runs["items"][1]["requested_by"]), (&json!("verify"), &json!("exploitation")));
    let listed = bench.get(&token, "remote-hosts").await;
    assert_eq!(listed["items"][0]["checked_at"], "2026-12-27T10:00:00Z");

    for shown in [&shown, &failed, &runs, &listed] {
        for secret in [SECRET, "PRIVATE KEY", &token] {
            assert!(!shown.to_string().contains(secret), "{shown}");
        }
    }
    for path in ["remote-hosts/2", "remote-hosts/2/runs", "remote-hosts/1/runs/999", "remote-hosts/2/runs/1"] {
        assert_eq!(bench.send(&token, "GET", path, "", "").await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn sans_identite_le_serveur_n_est_pas_ajoute() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);
    let without = {
        let mut body = server();
        body.as_object_mut().unwrap().remove("fingerprint");
        body
    };
    for (body, code, field) in [
        (without.clone(), "identity_required", Some("fingerprint")),
        (with(server(), "fingerprint", Value::Null), "identity_required", Some("fingerprint")),
        (with(without.clone(), "accept_first_contact", json!(false)), "identity_required", Some("fingerprint")),
        (with(server(), "accept_first_contact", json!(true)), "invalid_request", Some("accept_first_contact")),
        (with(server(), "fingerprint", json!("MD5:00:11")), "invalid_request", None),
        (with(server(), "fingerprint", json!("")), "invalid_request", None),
        (with(server(), "account", json!("root")), "invalid_request", None),
        (with(server(), "address", json!("127.0.0.1")), "invalid_request", None),
        (with(server(), "address", json!("-oProxyCommand=id")), "invalid_request", None),
        (with(server(), "name", json!("all")), "invalid_request", None),
        (with(server(), "playbook", json!("../secret")), "invalid_request", None),
        (with(server(), "port", json!(0)), "invalid_request", None),
        // Ce que l’API n’accepte pas se dit, au lieu de passer inaperçu.
        (with(server(), "variables", json!({"mot": SECRET})), "invalid_request", None),
        (with(server(), "group", json!("web")), "invalid_request", None),
        (with(server(), "verify_host_key", json!(false)), "invalid_request", None),
        (json!(["srv-distant", "192.0.2.10", 22, null, "site", FINGERPRINT, false]), "invalid_request", None),
    ] {
        let reply = post(&bench, &token, "remote-hosts", &body).await;
        assert_refused(&reply, 422, code, field);
        assert_eq!(bench.count("SELECT COUNT(*) FROM remote_hosts"), 0, "{body}");
    }
    assert_eq!(bench.count("SELECT COUNT(*) FROM access_events"), 0);

    let accepted = with(without, "accept_first_contact", json!(true));
    assert_eq!(post(&bench, &token, "remote-hosts", &accepted).await.status, 201);
    let identity = &bench.get(&token, "remote-hosts/1").await["identity"];
    assert_eq!((&identity["fingerprint"], &identity["source"]), (&Value::Null, &json!("first_contact")));
    // Renvoyer l’ajout ne remplace ni le serveur, ni son identité.
    assert_refused(&post(&bench, &token, "remote-hosts", &server()).await, 409, "duplicate_server", Some("name"));
    assert_eq!(bench.get(&token, "remote-hosts/1").await["identity"], *identity);
}

#[tokio::test]
async fn une_empreinte_changee_ne_se_debloque_pas_par_l_api() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);
    ready(&bench, &token).await;
    let presented = FINGERPRINT.replace('A', "B");
    bench.run(&format!("UPDATE remote_hosts SET state='blocked',presented_fingerprint='{presented}'"));
    let shown = bench.get(&token, "remote-hosts/1").await;
    assert_eq!((&shown["state"], &shown["identity"]["presented"]), (&json!("blocked"), &json!(presented)));
    assert_refused(&post(&bench, &token, "remote-hosts/1/verify", &json!({})).await, 409, "host_key_changed", None);
    assert_refused(&play(&bench, &token, "remote-hosts/1/runs", "a").await, 409, "host_key_changed", None);
    for body in [server(), with(server(), "fingerprint", json!(presented))] {
        assert_refused(&post(&bench, &token, "remote-hosts", &body).await, 409, "duplicate_server", Some("name"));
    }
    for (method, path, status) in [
        ("PUT", "remote-hosts/1", 405),
        ("PATCH", "remote-hosts/1", 405),
        ("DELETE", "remote-hosts/1", 405),
        ("POST", "remote-hosts/1/trust", 404),
    ] {
        assert_eq!(bench.send(&token, method, path, "", "{}").await.status, status, "{method} {path}");
    }
    assert_eq!(bench.get(&token, "remote-hosts/1").await, shown);
    assert_eq!(remote_jobs(&bench), 0);
}

#[tokio::test]
async fn seul_un_playbook_approuve_se_joue() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);
    ready(&bench, &token).await;
    let variables = format!(r#"{{"mot":"{SECRET}"}}"#);
    let approved_variables = approved_sources::variables_key("site", &variables);
    let refused = async |code: &str| {
        let reply = play(&bench, &token, "remote-hosts/1/runs", "commande-1").await;
        assert_refused(&reply, 409, code, None);
        assert!(!reply.body.contains(SECRET), "{}", reply.body);
        assert_eq!(remote_jobs(&bench), 0, "{code}");
        assert_eq!(bench.count("SELECT COUNT(*) FROM api_runs"), 0, "{code}");
    };

    setting(&bench, "ansible_enabled", "off");
    refused("ansible_disabled").await;
    setting(&bench, "ansible_enabled", "on");
    // La console peut jouer un playbook sans approbation. L’API, jamais.
    setting(&bench, "ansible_approved_sources", "off");
    refused("approval_disabled").await;
    setting(&bench, "ansible_approved_sources", "on");
    let changed = repository(&bench, "- hosts: all\n  become: true\n");
    refused("playbook_not_approved").await;
    approve(&bench, &changed);
    bench.run(&format!("UPDATE remote_hosts SET variables='{variables}'"));
    refused("variables_not_approved").await;
    setting(&bench, &approved_variables, &variables);
    bench.run("UPDATE remote_hosts SET playbook='autre'");
    refused("variables_not_approved").await;
    bench.run("UPDATE remote_hosts SET playbook='autre',variables=NULL");
    refused("playbook_not_approved").await;

    bench.run(&format!("UPDATE remote_hosts SET playbook='site',variables='{variables}'"));
    assert_eq!(play(&bench, &token, "remote-hosts/1/runs", "commande-1").await.status, 201);
    let shown = bench.get(&token, "remote-hosts/1").await;
    assert_eq!(shown["variables"], true);
    assert!(!shown.to_string().contains(SECRET), "{shown}");
}

#[tokio::test]
async fn la_meme_demande_ne_joue_le_playbook_qu_une_fois() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);
    ready(&bench, &token).await;
    let other = with(with(server(), "name", json!("srv-second")), "address", json!("192.0.2.11"));
    assert_eq!(post(&bench, &token, "remote-hosts", &other).await.status, 201);
    bench.run("UPDATE remote_hosts SET state='ready'");
    let runs = "remote-hosts/1/runs";

    assert_refused(&bench.send(&token, "POST", runs, "", "{}").await, 400, "idempotency_key_required", None);
    assert_eq!(bench.send(&token, "POST", runs, "Idempotency-Key: a\r\n", r#"{"variables":{}}"#).await.status, 422);
    let first = play(&bench, &token, runs, "commande-1").await;
    assert_eq!(first.status, 201, "{}", first.body);
    assert_refused(&play(&bench, &token, runs, "commande-2").await, 409, "server_busy", None);
    bench.run("UPDATE init_jobs SET status='success'");
    // La réponse s’est perdue, et le playbook est déjà fini : rien ne repart.
    let renewed = bench.token(OWNER, REMOTE);
    for token in [&token, &renewed] {
        let again = play(&bench, token, runs, "commande-1").await;
        assert_eq!((again.status, parsed(&again)), (200, parsed(&first)));
        assert!(again.headers.contains("idempotency-replayed: true"), "{}", again.headers);
    }
    assert_refused(&play(&bench, &token, "remote-hosts/2/runs", "commande-1").await, 422, "idempotency_key_reused", None);
    assert_eq!(remote_jobs(&bench), 1);
    assert_eq!(play(&bench, &token, runs, "commande-2").await.status, 201);
    bench.run("UPDATE init_jobs SET status='success'");
    // La clé appartient au compte.
    let stranger = bench.token(8, REMOTE);
    assert_eq!(play(&bench, &stranger, runs, "commande-1").await.status, 201);
    assert_eq!(remote_jobs(&bench), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deux_envois_simultanes_ne_jouent_qu_un_playbook() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);
    ready(&bench, &token).await;
    let sent: Vec<_> = (0..6)
        .map(|_| {
            let request = request(&token, "POST", "remote-hosts/1/runs", "Idempotency-Key: commande-1\r\n", "{}");
            tokio::spawn(send(bench.site.clone(), request))
        })
        .collect();
    let mut statuses = Vec::new();
    for reply in sent {
        statuses.push(reply.await.unwrap().status);
    }
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 200, 200, 200, 200, 201]);
    assert_eq!(remote_jobs(&bench), 1);
}

#[tokio::test]
async fn ansible_se_relance_sur_une_machine_installee() {
    let bench = new_bench();
    let token = bench.token(OWNER, &[Permission::Ansible]);
    let (redeploy, retry) = ("devices/7/ansible/redeploy", "devices/7/ansible/retry");
    let config = |role: &str| json!({"ansible_role": role, "ansible_extra_vars": ""}).to_string();
    let configure = |config: &str| {
        let sql = "UPDATE machines SET hostname='srv-demo',status='configured',install_config_json=?1 WHERE id=7";
        bench.database.open().execute(sql, [config]).unwrap();
    };
    let jobs = || bench.count("SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE '%ansible%'");

    assert_eq!(play(&bench, &token, "devices/99/ansible/redeploy", "a").await.status, 404);
    configure(&config(""));
    assert_refused(&play(&bench, &token, redeploy, "a").await, 409, "no_playbook", None);
    assert_refused(&play(&bench, &token, retry, "a").await, 409, "nothing_to_retry", None);
    configure(&config("autre"));
    assert_refused(&play(&bench, &token, redeploy, "a").await, 409, "playbook_not_approved", None);
    configure(&config("site"));
    setting(&bench, "ansible_approved_sources", "off");
    assert_refused(&play(&bench, &token, redeploy, "a").await, 409, "approval_disabled", None);
    setting(&bench, "ansible_approved_sources", "on");
    assert_eq!(jobs(), 0);
    assert_eq!(bench.count("SELECT COUNT(*) FROM machine_events") + bench.count("SELECT COUNT(*) FROM access_events"), 0);

    let played = play(&bench, &token, redeploy, "a").await;
    assert_eq!(played.status, 201, "{}", played.body);
    let job = parsed(&played)["job_id"].as_i64().unwrap();
    assert_eq!(parsed(&played), json!({"job_id": job, "deployment_id": null}));
    assert!(played.headers.contains(&format!("location: /api/v1/jobs/{job}")), "{}", played.headers);
    assert_refused(&play(&bench, &token, retry, "a").await, 422, "idempotency_key_reused", None);
    // Un redéploiement attend déjà : une autre clé rend le même.
    assert_eq!(parsed(&play(&bench, &token, redeploy, "b").await)["job_id"], job);
    assert_eq!(jobs(), 1);
    bench.run("UPDATE init_jobs SET status='success'");
    assert_eq!(play(&bench, &token, redeploy, "a").await.status, 200);
    assert_eq!(jobs(), 1);

    bench.run(
        "INSERT INTO actions(id,machine_id,type,status,token) VALUES(40,7,'install_only','failed','jeton-fictif');
         INSERT INTO installations(machine_id,install_status,ansible_status,action_id) VALUES(7,'success','failed',40);",
    );
    assert_refused(&play(&bench, &token, retry, "c").await, 409, "playbook_not_approved", None);
    bench.run(
        "CREATE TABLE IF NOT EXISTS ansible_action_sources(action_id INTEGER PRIMARY KEY,machine_id INTEGER NOT NULL,receipt TEXT NOT NULL,digest TEXT NOT NULL);
         INSERT INTO ansible_action_sources VALUES(40,7,'{}','demo');",
    );
    assert_eq!(jobs(), 1);
    let retried = play(&bench, &token, retry, "c").await;
    assert_eq!((retried.status, &parsed(&retried)["deployment_id"]), (201, &json!(40)), "{}", retried.body);
    assert!(retried.headers.contains("location: /api/v1/deployments/40"), "{}", retried.headers);
    assert_eq!(parsed(&play(&bench, &token, retry, "c").await), parsed(&retried));
    assert_refused(&play(&bench, &token, redeploy, "d").await, 409, "device_busy", None);
    assert_eq!(jobs(), 2);
}

#[tokio::test]
async fn un_jeton_d_avant_n_atteint_ni_ansible_ni_les_serveurs() {
    let bench = new_bench();
    let full = bench.token(OWNER, REMOTE);
    ready(&bench, &full).await;
    let before = bench.token(OWNER, &[FORMER, &[Permission::Deploy, Permission::PresetsRead]].concat());
    // Le droit Ansible existait pour les machines installées : il n’ouvre pas les serveurs distants.
    let ansible = bench.token(OWNER, &[Permission::Ansible]);
    for (method, path, scope) in [
        ("GET", "remote-hosts", "remote_hosts.read"),
        ("GET", "remote-hosts/1", "remote_hosts.read"),
        ("GET", "remote-hosts/1/runs", "remote_hosts.read"),
        ("GET", "remote-hosts/1/runs/1", "remote_hosts.read"),
        ("POST", "remote-hosts", "remote_hosts.write"),
        ("POST", "remote-hosts/1/verify", "remote_hosts.read"),
        ("POST", "remote-hosts/1/runs", "remote_hosts.read"),
    ] {
        for token in [&before, &ansible] {
            let reply = bench.send(token, method, path, "Idempotency-Key: a\r\n", "{}").await;
            assert_refused(&reply, 403, "insufficient_scope", None);
            assert_eq!(parsed(&reply)["scope"], scope, "{path}");
        }
    }
    for command in ["redeploy", "retry"] {
        let reply = play(&bench, &before, &format!("devices/7/ansible/{command}"), "a").await;
        assert_refused(&reply, 403, "insufficient_scope", None);
        assert_eq!(parsed(&reply)["scope"], "ansible.run");
    }
    assert_eq!(remote_jobs(&bench), 0);

    // Le compte qui a le droit Ansible ne peut pas donner les nouveaux droits à un jeton.
    let mask = 1 << Permission::Ansible as i64;
    bench.run(&format!("UPDATE users SET is_admin=0,permissions={mask} WHERE id={OWNER}"));
    assert_eq!(bench.send(&full, "GET", "remote-hosts", "", "").await.status, 403);
    assert_eq!(post(&bench, &full, "remote-hosts", &server()).await.status, 403);
}

#[tokio::test]
async fn chaque_demande_ansible_nomme_le_compte_et_le_jeton() {
    let bench = new_bench();
    let token = bench.token(OWNER, REMOTE);
    let number = bench.count("SELECT MAX(id) FROM api_tokens");
    ready(&bench, &token).await;
    let check = parsed(&post(&bench, &token, "remote-hosts/1/verify", &json!({})).await)["id"].clone();
    bench.run("UPDATE init_jobs SET status='success'");
    let run = parsed(&play(&bench, &token, "remote-hosts/1/runs", "a").await)["id"].clone();
    bench.run(
        r#"UPDATE machines SET hostname='srv-demo',status='configured',install_config_json='{"ansible_role":"site"}' WHERE id=7"#,
    );
    let job = parsed(&play(&bench, &token, "devices/7/ansible/redeploy", "b").await)["job_id"].clone();

    let db = bench.database.open();
    let events: Vec<(String, String, String)> = db
        .prepare("SELECT actor,operation,target FROM access_events WHERE operation LIKE 'api.%' ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let expected: Vec<_> = [
        ("api.remote_add", "serveur distant n° 1".to_owned()),
        ("api.remote_verify", format!("serveur distant n° 1, tâche n° {check}")),
        ("api.remote_run", format!("serveur distant n° 1, tâche n° {run}")),
        ("api.device_ansible", format!("redéploiement, appareil n° 7, tâche n° {job}")),
    ]
    .into_iter()
    .map(|(operation, target)| {
        ("exploitation".to_owned(), operation.to_owned(), format!("{target}, jeton n° {number} « automate »"))
    })
    .collect();
    assert_eq!(events, expected);
    let event = format!("SELECT COUNT(*) FROM machine_events WHERE message='Demande reçue par l’API, jeton n° {number}.'");
    assert_eq!(bench.count(&event), 1);
    assert_eq!(bench.count(&format!("SELECT COUNT(*) FROM access_events WHERE instr(target,'{token}')>0")), 0);
}
