// SPDX-License-Identifier: AGPL-3.0-only

mod ansible;
mod applications;

use super::*;
use crate::web::{
    admin::Console,
    testing::{debian_media, send_request, DatabaseFile, RoutingFixture, RoutingReply, INSTALLABLE},
    Site,
};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;

const OWNER: i64 = 7;
const LAUNCH: &[Permission] = &[Permission::Deploy, Permission::ActivityRead];
/// Les droits qu’un jeton pouvait recevoir avant l’ouverture des installations à l’API.
const FORMER: &[Permission] = &[
    Permission::DevicesRead,
    Permission::DevicesEdit,
    Permission::Power,
    Permission::ActivityRead,
    Permission::JobsRead,
    Permission::ImagesRead,
];

/// Les droits ouverts aux jetons depuis.
const NEWER: &[Permission] = &[
    Permission::Deploy,
    Permission::PresetsRead,
    Permission::Ansible,
    Permission::RemoteRead,
    Permission::RemoteAdd,
];
const APPLICATIONS: &[Permission] = &[
    Permission::ApplicationsRead,
    Permission::ApplicationsWrite,
    Permission::ApplicationsAccess,
];

struct Bench {
    _fixture: RoutingFixture,
    site: Arc<Site>,
    database: DatabaseFile,
}

impl Bench {
    /// L’appareil 7, prêt à recevoir Debian, et un compte administrateur sans mot de passe utilisable.
    fn new() -> Self {
        debian_media();
        let fixture = RoutingFixture::new();
        let site = fixture.site_with(None, Console::new());
        let database = RoutingFixture::finish_setup(&site.database);
        database
            .open()
            .execute_batch(&format!(
                "{INSTALLABLE} INSERT INTO users(id,username,password_hash,is_admin)
                   VALUES({OWNER},'exploitation','!',1),(8,'atelier','!',1);"
            ))
            .unwrap();
        Self { _fixture: fixture, site, database }
    }

    fn token(&self, owner: i64, permissions: &[Permission]) -> String {
        let secret = format!("pxe_{}", crate::random_hex::<32>().unwrap());
        let scopes: i64 = permissions.iter().map(|permission| 1 << *permission as i64).sum();
        self.database
            .open()
            .execute(
                "INSERT INTO api_tokens(user_id,name,secret_hash,scopes,expires_at)
                 VALUES(?1,'automate',?2,?3,?4)",
                params![owner, Sha256::digest(secret.as_bytes()).as_slice(), scopes, access::NO_TOKEN_EXPIRATION],
            )
            .unwrap();
        secret
    }

    async fn send(&self, token: &str, method: &str, path: &str, headers: &str, body: &str) -> RoutingReply {
        send(self.site.clone(), request(token, method, path, headers, body)).await
    }

    async fn get(&self, token: &str, path: &str) -> Value {
        let reply = self.send(token, "GET", path, "", "").await;
        assert_eq!(reply.status, 200, "{path}: {}", reply.body);
        serde_json::from_str(&reply.body).unwrap()
    }

    async fn launch(&self, token: &str, key: &str, body: &Value) -> RoutingReply {
        let headers = format!("Idempotency-Key: {key}\r\n");
        self.send(token, "POST", "deployments", &headers, &body.to_string()).await
    }

    fn count(&self, sql: &str) -> i64 {
        self.database.open().query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn run(&self, sql: &str) {
        self.database.open().execute_batch(sql).unwrap();
    }

    fn nothing_scheduled(&self) {
        assert_eq!(self.count("SELECT COUNT(*) FROM actions"), 0);
        assert_eq!(self.count("SELECT COUNT(*) FROM api_requests"), 0);
        assert_eq!(self.count("SELECT COUNT(*) FROM machines WHERE id=7 AND status='discovered'"), 1);
    }
}

fn request(token: &str, method: &str, path: &str, headers: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "{method} {PREFIX}{path} HTTP/1.1\r\nHost: example.test:8443\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n{headers}\r\n{body}"
    )
}

async fn send(site: Arc<Site>, request: String) -> RoutingReply {
    send_request(&site, true, (Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST), &request).await
}

fn debian() -> Value {
    json!({
        "device_id": 7, "preset_id": 1, "image_id": 1, "hostname": "srv-demo",
        "disk": {"path": "/dev/sda", "kind": "serial", "value": "DEMO-01"},
        "confirm": "EFFACER",
    })
}

fn with(mut body: Value, field: &str, value: Value) -> Value {
    body[field] = value;
    body
}

fn parsed(reply: &RoutingReply) -> Value {
    serde_json::from_str(&reply.body).unwrap()
}

#[track_caller]
fn assert_refused(reply: &RoutingReply, status: u16, code: &str, field: Option<&str>) {
    let error = parsed(reply);
    assert_eq!((reply.status, error["error"].as_str()), (status, Some(code)), "{error}");
    assert_eq!(error["field"].as_str(), field, "{error}");
}

#[tokio::test]
async fn une_installation_se_choisit_se_lance_et_se_suit() {
    let bench = Bench::new();
    let token = bench.token(OWNER, &[LAUNCH, &[Permission::PresetsRead]].concat());

    let presets = bench.get(&token, "presets").await;
    assert_eq!(
        presets["items"],
        json!([{"id": 1, "name": "Debian 13", "distribution": "debian", "version": null, "codename": "trixie", "variant": "debian"}])
    );
    let options = bench.get(&token, "devices/7/deployment-options").await;
    assert_eq!(
        options,
        json!({
            "device_id": 7, "ready": true, "blockers": [],
            "images": [{"id": 1, "distribution": "debian", "codename": "trixie", "version": "13.7.0"}],
            "presets": [{"id": 1, "name": "Debian 13", "hostname_pattern": "srv-web", "image_ids": [1]}],
            "disks": [{"path": "/dev/sda", "kind": "serial", "value": "DEMO-01", "size_bytes": 64_000_000_000_u64, "model": null}],
        })
    );

    let reply = bench.launch(&token, "commande-1", &with(debian(), "start_now", json!(true))).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let id = parsed(&reply)["id"].as_i64().unwrap();
    assert!(reply.headers.contains(&format!("location: /api/v1/deployments/{id}")), "{}", reply.headers);
    assert_eq!(bench.count("SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'action:reboot:%'"), 1);

    let followed = bench.get(&token, &format!("deployments/{id}")).await;
    assert_eq!(followed["device_id"], 7);
    assert_eq!(followed["status"], "pending");
    assert_eq!(followed["requested_by"], "exploitation");
    assert_eq!(followed["can_cancel"], true);
    assert_eq!(followed["failure"], Value::Null);
    assert!(!followed["steps"].as_array().unwrap().is_empty());
    let listed = bench.get(&token, "deployments").await;
    for field in ["id", "device_id", "status", "requested_by", "created_at", "ended_at"] {
        assert_eq!(listed["items"][0][field], followed[field], "{field}");
    }

    bench.run(&format!(
        "INSERT INTO installations(machine_id,install_status,action_id) VALUES(7,'failed',{id});
         INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint)
           VALUES(7,{id},'info','checkpoint:partitioning_started','partitioning_started'),
                 (7,{id},'error','Disque plein',NULL);
         UPDATE actions SET status='failed',ended_at=CURRENT_TIMESTAMP WHERE id={id};"
    ));
    let failed = bench.get(&token, &format!("deployments/{id}")).await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["can_cancel"], false);
    assert_eq!(failed["failure"]["reported"], "Disque plein");
    assert_eq!(failed["failure"]["partitioning_reported"], true);
    assert_eq!(failed["failure"]["disk_erased"], false);
    assert!(failed["ended_at"].as_str().unwrap().ends_with('Z'));
    let installations = bench.get(&token, "installations").await;
    assert_eq!(installations["items"][0]["deployment_id"], id);

    for shown in [&presets, &options, &followed, &listed, &failed, &installations] {
        for secret in ["$6$", "technique", &token] {
            assert!(!shown.to_string().contains(secret), "{shown}");
        }
    }
}

#[tokio::test]
async fn la_meme_demande_ne_lance_qu_une_installation() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let first = bench.launch(&token, "commande-1", &debian()).await;
    assert_eq!(first.status, 201, "{}", first.body);

    // Une autre mise en forme, puis un second jeton du même compte : c’est toujours la même demande.
    let reordered = r#"{ "confirm":"EFFACER", "start_now":false, "hostname":"srv-demo", "image_id":1, "preset_id":1,
        "disk":{"value":"DEMO-01","kind":"serial","path":"/dev/sda"}, "device_id":7 }"#;
    let renewed = bench.token(OWNER, LAUNCH);
    for (token, body) in [(&token, debian().to_string()), (&token, reordered.into()), (&renewed, debian().to_string())] {
        let again = bench.send(token, "POST", "deployments", "Idempotency-Key: commande-1\r\n", &body).await;
        assert_eq!(again.status, 200, "{}", again.body);
        assert_eq!(parsed(&again), parsed(&first));
        assert!(again.headers.contains("idempotency-replayed: true"), "{}", again.headers);
    }

    let other = with(debian(), "hostname", json!("srv-autre"));
    assert_refused(&bench.launch(&token, "commande-1", &other).await, 422, "idempotency_key_reused", None);
    assert_refused(&bench.launch(&token, "commande-2", &debian()).await, 409, "device_not_ready", None);
    // La clé appartient au compte : un autre ne lit pas cette installation à travers elle.
    let stranger = bench.token(8, LAUNCH);
    assert_refused(&bench.launch(&stranger, "commande-1", &debian()).await, 409, "device_not_ready", None);

    assert_eq!(bench.count("SELECT COUNT(*) FROM actions"), 1);
    assert_eq!(bench.count("SELECT COUNT(*) FROM access_events"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deux_envois_simultanes_ne_lancent_qu_une_installation() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let sent: Vec<_> = (0..6)
        .map(|_| {
            let request = request(&token, "POST", "deployments", "Idempotency-Key: commande-1\r\n", &debian().to_string());
            tokio::spawn(send(bench.site.clone(), request))
        })
        .collect();
    let mut statuses = Vec::new();
    for reply in sent {
        statuses.push(reply.await.unwrap().status);
    }
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 200, 200, 200, 200, 201]);
    assert_eq!(bench.count("SELECT COUNT(*) FROM actions"), 1);
}

#[tokio::test]
async fn une_demande_refusee_ne_programme_rien_et_ne_consomme_pas_sa_cle() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let without = |field: &str| {
        let mut body = debian();
        body.as_object_mut().unwrap().remove(field);
        body
    };
    for (body, status, code, field) in [
        (without("confirm"), 422, "confirmation_required", Some("confirm")),
        (with(debian(), "confirm", json!("oui")), 422, "confirmation_required", Some("confirm")),
        (with(debian(), "confirm", json!(true)), 422, "invalid_request", None),
        (without("disk"), 422, "invalid_request", None),
        (with(debian(), "disk", json!("/dev/sda:DEMO-01")), 422, "invalid_request", None),
        (with(debian(), "network_mode", json!("dhcp")), 422, "invalid_request", None),
        (with(debian(), "hostname", json!("-mauvais")), 422, "invalid_request", Some("hostname")),
        (with(debian(), "hostname", json!("srv&disk=x")), 422, "invalid_request", Some("hostname")),
        (with(debian(), "device_id", json!(99)), 404, "not_found", None),
        (with(debian(), "preset_id", json!(0)), 422, "invalid_request", Some("preset_id")),
        (with(debian(), "preset_id", json!(99)), 409, "refused", Some("preset_id")),
        (with(debian(), "image_id", json!(99)), 409, "refused", Some("image_id")),
        (with(debian(), "image_id", json!(-1)), 422, "invalid_request", Some("image_id")),
    ] {
        let reply = bench.launch(&token, "commande-1", &body).await;
        assert_refused(&reply, status, code, field);
        bench.nothing_scheduled();
    }
    for (headers, body, code) in [
        ("", debian().to_string(), "idempotency_key_required"),
        ("Idempotency-Key: a\r\nIdempotency-Key: b\r\n", debian().to_string(), "idempotency_key_required"),
        ("Idempotency-Key: deux mots\r\n", debian().to_string(), "invalid_idempotency_key"),
        ("Idempotency-Key: a\r\n", "{".into(), "invalid_json"),
    ] {
        assert_refused(&bench.send(&token, "POST", "deployments", headers, &body).await, 400, code, None);
    }
    // Sans le nom des champs, une inversion ne se verrait pas.
    let by_position = json!([7, 1, 1, "srv-demo", {"path": "/dev/sda", "kind": "serial", "value": "DEMO-01"}, false, "EFFACER"]);
    for body in [by_position, with(debian(), "disk", json!(["/dev/sda", "serial", "DEMO-01"]))] {
        assert_refused(&bench.launch(&token, "commande-1", &body).await, 422, "invalid_request", None);
    }
    let long = "a".repeat(129);
    assert_refused(&bench.launch(&token, &long, &debian()).await, 400, "invalid_idempotency_key", None);
    bench.nothing_scheduled();

    assert_eq!(bench.launch(&token, "commande-1", &debian()).await.status, 201);
}

#[tokio::test]
async fn un_disque_absent_ambigu_ou_different_est_refuse() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let inventory = |disks: Value| json!({"disks": disks}).to_string();
    let disk = |name: &str, serial: &str| json!({"name": name, "serial": serial, "size_bytes": 64_000_000_000_u64});
    let wanted = |path: &str, kind: &str, value: &str| json!({"path": path, "kind": kind, "value": value});
    let sda = || wanted("/dev/sda", "serial", "DEMO-01");
    for (disks, asked, code) in [
        (json!([disk("sda", "DEMO-01")]), wanted("/dev/sdb", "serial", "AUTRE"), "disk_not_found"),
        (json!([]), sda(), "disk_not_found"),
        // Le même chemin porte un autre disque, puis le disque a changé de chemin.
        (json!([disk("sda", "AUTRE")]), sda(), "disk_changed"),
        (json!([disk("sdb", "DEMO-01"), disk("sda", "AUTRE")]), sda(), "disk_changed"),
        (json!([disk("sda", "DEMO-01")]), wanted("/dev/sda", "wwid", "DEMO-01"), "disk_changed"),
        (json!([disk("sda", "DEMO-01"), disk("sdb", "DEMO-01")]), sda(), "disk_ambiguous"),
        (json!([disk("sda", "DEMO-01"), disk("sda", "AUTRE")]), sda(), "disk_ambiguous"),
        // Sans identité relevée, rien ne prouve qu’il s’agit du bon disque.
        (json!([disk("sda", ""), disk("sdb", "AUTRE")]), wanted("/dev/sda", "serial", ""), "disk_changed"),
    ] {
        bench
            .database
            .open()
            .execute("UPDATE machines SET inventory_json=?1 WHERE id=7", [inventory(disks)])
            .unwrap();
        let reply = bench.launch(&token, "commande-1", &with(debian(), "disk", asked)).await;
        assert_refused(&reply, 409, code, Some("disk"));
        bench.nothing_scheduled();
    }
}

#[tokio::test]
async fn les_blocages_de_la_console_valent_pour_l_api() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    for (block, restore, code) in [
        ("UPDATE settings SET value='off' WHERE key='pxe_enabled'", "UPDATE settings SET value='on' WHERE key='pxe_enabled'", "pxe_disabled"),
        ("UPDATE machines SET rescue_mode=1", "UPDATE machines SET rescue_mode=0", "rescue"),
        ("UPDATE machines SET status='failed'", "UPDATE machines SET status='discovered'", "last_operation_failed"),
        ("UPDATE machines SET status='testing'", "UPDATE machines SET status='discovered'", "stale_state"),
    ] {
        bench.run(block);
        let options = bench.get(&token, "devices/7/deployment-options").await;
        assert_eq!(options["ready"], false);
        assert_eq!(options["blockers"][0]["code"], code);
        let reply = bench.launch(&token, "commande-1", &debian()).await;
        assert_refused(&reply, 409, "device_not_ready", None);
        assert_eq!(parsed(&reply)["message"], options["blockers"][0]["message"]);
        bench.run(restore);
        bench.nothing_scheduled();
    }
    assert_eq!(bench.send(&token, "GET", "devices/99/deployment-options", "", "").await.status, 404);
}

#[tokio::test]
async fn un_modele_qui_demande_un_mot_de_passe_n_est_pas_lancable() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    for change in ["root_login_mode='enabled'", "admin_user_pwhash=NULL"] {
        bench.run(&format!("UPDATE presets SET root_login_mode='disabled',admin_user_pwhash='$6$demo'; UPDATE presets SET {change};"));
        let options = bench.get(&token, "devices/7/deployment-options").await;
        assert_eq!(options["presets"], json!([]), "{change}");
        let reply = bench.launch(&token, "commande-1", &debian()).await;
        assert_refused(&reply, 422, "preset_needs_password", Some("preset_id"));
        bench.nothing_scheduled();
    }
}

#[tokio::test]
async fn annuler_seulement_ce_qui_n_a_pas_commence() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let id = parsed(&bench.launch(&token, "commande-1", &debian()).await)["id"].as_i64().unwrap();
    let path = format!("deployments/{id}/cancel");

    assert_eq!(bench.send(&token, "POST", &path, "", r#"{"force":true}"#).await.status, 422);
    let reply = bench.send(&token, "POST", &path, "", "{}").await;
    assert_eq!((reply.status, parsed(&reply)), (200, json!({"id": id, "status": "cancelled"})));
    let followed = bench.get(&token, &format!("deployments/{id}")).await;
    assert_eq!(followed["status"], "cancelled");
    assert_eq!(bench.get(&token, "deployments").await["items"][0]["status"], "cancelled");
    assert_refused(&bench.send(&token, "POST", &path, "", "{}").await, 409, "not_cancellable", None);
    // La clé garde son installation, même annulée.
    assert_eq!(bench.launch(&token, "commande-1", &debian()).await.status, 200);

    let second = parsed(&bench.launch(&token, "commande-2", &debian()).await)["id"].as_i64().unwrap();
    bench.run(&format!(
        "UPDATE actions SET status='running' WHERE id={second}; UPDATE machines SET status='installing' WHERE id=7;
         INSERT INTO installations(machine_id,install_status,action_id) VALUES(7,'installing',{second});"
    ));
    let started = bench.send(&token, "POST", &format!("deployments/{second}/cancel"), "", "{}").await;
    assert_refused(&started, 409, "not_cancellable", None);
    assert_eq!(bench.get(&token, &format!("deployments/{second}")).await["status"], "running");

    // Une réinstallation efface d’abord les disques : elle se suit, mais ne s’annule que dans la console.
    bench.run(&format!(
        "DELETE FROM installations; UPDATE actions SET status='cancelled' WHERE id={second};
         UPDATE machines SET status='configured' WHERE id=7;
         INSERT INTO actions(id,machine_id,type,status,token) VALUES(80,7,'reinstall','running','autre-jeton');
         INSERT INTO wipes(machine_id,action_id,wipe_status,wipe_mode,disks_json) VALUES(7,80,'success','partial','[]');"
    ));
    assert_refused(&bench.send(&token, "POST", "deployments/80/cancel", "", "{}").await, 409, "not_cancellable", None);
    assert_eq!(bench.get(&token, "deployments/80").await["can_cancel"], false);
    assert_eq!(bench.count("SELECT COUNT(*) FROM actions WHERE id=80 AND status='running'"), 1);

    // Un effacement n’est pas une installation : l’API ne le montre pas et ne l’annule pas.
    bench.run("INSERT INTO actions(id,machine_id,type,status,token) VALUES(90,7,'wipe_only','pending','jeton-fictif');");
    assert_eq!(bench.send(&token, "GET", "deployments/90", "", "").await.status, 404);
    assert_eq!(bench.send(&token, "POST", "deployments/90/cancel", "", "{}").await.status, 404);
    assert_eq!(bench.get(&token, "deployments").await["items"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn un_jeton_d_avant_ne_gagne_aucun_droit() {
    let bench = Bench::new();
    let token = bench.token(OWNER, FORMER);
    for (method, path, scope) in [
        ("GET", "presets", "presets.read"),
        ("GET", "presets/1", "presets.read"),
        ("GET", "devices/7/deployment-options", "deployments.write"),
        // Qui a demandé, et ce que l’appareil a signalé : ce jeton ne le lisait pas.
        ("GET", "deployments", "deployments.write"),
        ("GET", "deployments/1", "deployments.write"),
        ("POST", "deployments", "deployments.write"),
        ("POST", "deployments/1/cancel", "deployments.write"),
    ] {
        let reply = bench.send(&token, method, path, "Idempotency-Key: a\r\n", &debian().to_string()).await;
        assert_refused(&reply, 403, "insufficient_scope", None);
        assert_eq!(parsed(&reply)["scope"], scope, "{path}");
    }
    bench.nothing_scheduled();
}

#[tokio::test]
async fn chaque_route_demande_son_droit() {
    let bench = Bench::new();
    let open = [FORMER, NEWER, APPLICATIONS].concat();
    let everything = bench.token(OWNER, &open);
    for route in ROUTES {
        let path = route.path.replace("{id}", "7").replace("{run}", "7");
        assert_eq!(route.permissions.is_empty(), matches!(route.action, Action::Describe), "{path}");
        for needed in route.permissions {
            let others: Vec<_> = open.iter().copied().filter(|permission| permission != needed).collect();
            let token = bench.token(OWNER, &others);
            let reply = bench.send(&token, route.method.as_str(), &path, "", "{}").await;
            assert_refused(&reply, 403, "insufficient_scope", None);
            assert_eq!(parsed(&reply)["scope"], needed.key(), "{path}");
            assert!(open.contains(needed), "{path}");
        }

        let wrong = if route.method == Method::GET { "DELETE" } else { "PUT" };
        assert_eq!(bench.send(&everything, wrong, &path, "", "").await.status, 405, "{path}");
    }
    for path in ["", "inconnu", "presets/zero", "presets/0", "deployments/1/retry", "devices/7/actions/wipe"] {
        assert_eq!(bench.send(&everything, "GET", path, "", "").await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn les_droits_retires_au_compte_quittent_ses_jetons() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let activity = 1 << Permission::ActivityRead as i64;
    bench.run(&format!("UPDATE users SET is_admin=0,permissions={activity} WHERE id={OWNER};"));
    assert_eq!(bench.launch(&token, "commande-1", &debian()).await.status, 403);
    assert_eq!(bench.send(&token, "GET", "deployments", "", "").await.status, 403);
    assert_eq!(bench.send(&token, "GET", "installations", "", "").await.status, 200);
    bench.run(&format!("UPDATE users SET enabled=0 WHERE id={OWNER};"));
    let reply = bench.send(&token, "GET", "installations", "", "").await;
    assert_eq!(reply.status, 401);
    assert!(reply.headers.contains(r#"www-authenticate: bearer realm="twt deploy api", error="invalid_token""#));
    bench.nothing_scheduled();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn un_jeton_revoque_pendant_l_attente_du_verrou_ne_lance_rien() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    let mut db = bench.database.open();
    let revocation = db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
    revocation.execute("UPDATE api_tokens SET revoked_at=unixepoch()", []).unwrap();
    let request = request(&token, "POST", "deployments", "Idempotency-Key: commande-1\r\n", &debian().to_string());
    let waiting = tokio::spawn(send(bench.site.clone(), request));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!waiting.is_finished());
    revocation.commit().unwrap();
    assert_eq!(waiting.await.unwrap().status, 401);
    bench.nothing_scheduled();
}

#[tokio::test]
async fn un_playbook_non_approuve_est_un_refus_et_non_une_panne() {
    let bench = Bench::new();
    let token = bench.token(OWNER, LAUNCH);
    bench.run(
        "UPDATE presets SET ansible_role='web';
         INSERT OR REPLACE INTO settings(key,value) VALUES('ansible_approved_sources','on');",
    );
    let reply = bench.launch(&token, "commande-1", &debian()).await;
    assert_refused(&reply, 409, "refused", None);
    assert!(reply.body.contains("sources Ansible"), "{}", reply.body);
    bench.nothing_scheduled();
}

#[tokio::test]
async fn chaque_ecriture_laisse_une_trace_sans_secret() {
    let bench = Bench::new();
    let token = bench.token(OWNER, &[FORMER, &[Permission::Deploy]].concat());
    let number = bench.count("SELECT MAX(id) FROM api_tokens");
    let last = || -> (String, String, String) {
        bench
            .database
            .open()
            .query_row("SELECT actor,operation,target FROM access_events ORDER BY id DESC LIMIT 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap()
    };
    let expected = |operation: &str, target: String| {
        ("exploitation".to_owned(), operation.to_owned(), format!("{target}, jeton n° {number} « automate »"))
    };

    let id = parsed(&bench.launch(&token, "commande-1", &debian()).await)["id"].as_i64().unwrap();
    let target = format!("installation n° {id}, appareil n° 7");
    assert_eq!(last(), expected("api.deployment_create", target.clone()));
    bench.send(&token, "POST", &format!("deployments/{id}/cancel"), "", "{}").await;
    assert_eq!(last(), expected("api.deployment_cancel", target));
    let events: Option<String> = bench
        .database
        .open()
        .query_row("SELECT group_concat(message,char(10)) FROM machine_events WHERE action_id=?1", [id], |row| row.get(0))
        .optional()
        .unwrap();
    let events = events.unwrap();
    assert!(events.contains(&format!("Installation demandée par l’API, jeton n° {number}.")), "{events}");
    assert!(events.contains(&format!("Annulation demandée par l’API, jeton n° {number}.")), "{events}");
    assert!(!events.contains("automate"), "{events}");

    assert_eq!(bench.send(&token, "POST", "devices/7/actions/reboot", "", "{}").await.status, 202);
    assert_eq!(last(), expected("api.device_power", "redémarrage, appareil n° 7".into()));
    assert_refused(&bench.send(&token, "POST", "devices/7/actions/shutdown", "", "{}").await, 409, "device_busy", None);
    let added = bench.send(&token, "POST", "devices", "", r#"{"mac":"02:00:00:00:00:21","hostname":"srv-api"}"#).await;
    assert_eq!(added.status, 201, "{}", added.body);
    assert_eq!(last(), expected("api.device_create", format!("appareil n° {}", parsed(&added)["id"])));
    let again = bench.send(&token, "POST", "devices", "", r#"{"mac":"02:00:00:00:00:21"}"#).await;
    assert_refused(&again, 409, "duplicate_device", None);

    assert_eq!(bench.count("SELECT COUNT(*) FROM access_events"), 4);
    let stored = bench.count(&format!("SELECT COUNT(*) FROM access_events WHERE instr(target,'{token}')>0"));
    assert_eq!(stored, 0);
}

/// Le premier écart entre un contenu et son schéma. Un champ que la description ignore en est un.
fn mismatch(document: &Value, schema: &Value, value: &Value, place: &str) -> Option<String> {
    if let Some(reference) = schema["$ref"].as_str() {
        return match document.pointer(&reference[1..]) {
            Some(schema) => mismatch(document, schema, value, place),
            None => Some(format!("{place} : {reference} n’existe pas")),
        };
    }
    if let Some(choices) = schema["anyOf"].as_array() {
        let failures: Option<Vec<_>> = choices.iter().map(|choice| mismatch(document, choice, value, place)).collect();
        return failures.map(|failures| failures.join(" ; "));
    }
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    let allowed = |list: &Value, wanted: &Value| list == wanted || list.as_array().is_some_and(|list| list.contains(wanted));
    if !allowed(&schema["type"], &json!(kind)) {
        return Some(format!("{place} : {kind} inattendu"));
    }
    for rule in ["enum", "const"] {
        if !schema[rule].is_null() && !allowed(&schema[rule], value) {
            return Some(format!("{place} : valeur {value} inattendue"));
        }
    }
    if let Some(items) = value.as_array() {
        return items.iter().find_map(|item| mismatch(document, &schema["items"], item, &format!("{place}[]")));
    }
    let (fields, properties) = (value.as_object()?, schema["properties"].as_object()?);
    let missing = crate::pxe::array_values(&schema["required"])
        .filter_map(Value::as_str)
        .find(|field| !fields.contains_key(*field));
    if let Some(field) = missing {
        return Some(format!("{place}.{field} : absent"));
    }
    fields.iter().find_map(|(field, value)| match properties.get(field) {
        Some(schema) => mismatch(document, schema, value, &format!("{place}.{field}")),
        None => Some(format!("{place}.{field} : non décrit")),
    })
}

fn description() -> Value {
    serde_json::from_str(DESCRIPTION).unwrap()
}

#[test]
fn la_description_donne_chaque_route_et_ses_droits() {
    let document = description();
    assert_eq!(document["info"]["title"], "TWT Deploy");
    let routes: Vec<_> = ROUTES
        .iter()
        .map(|route| {
            let scopes: Vec<_> = route.permissions.iter().map(|permission| permission.key()).collect();
            (format!("/{}", route.path), route.method.as_str().to_lowercase(), json!(scopes))
        })
        .collect();
    let mut described = Vec::new();
    for (path, operations) in document["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            described.push((path.clone(), method.clone(), operation["security"][0]["jeton"].clone()));
            for name in ["id", "run"] {
                let named = crate::pxe::array_values(&operation["parameters"])
                    .any(|parameter| parameter["$ref"] == format!("#/components/parameters/{name}"));
                assert_eq!(named, path.contains(&format!("{{{name}}}")), "{method} {path}");
            }
        }
    }
    for route in &routes {
        assert!(described.contains(route), "absent de la description : {route:?}");
    }
    for route in &described {
        assert!(routes.contains(route), "décrit mais inconnu de l’API : {route:?}");
    }
}

#[test]
fn l_exemple_de_lancement_est_une_demande_valable() {
    let document = description();
    let content = &document["paths"]["/deployments"]["post"]["requestBody"]["content"]["application/json"];
    assert_eq!(mismatch(&document, &content["schema"], &content["example"], "demande"), None);
    serde_json::from_value::<deployment::Request>(content["example"].clone()).unwrap();
}

#[tokio::test]
async fn les_reponses_sont_celles_de_la_description() {
    let bench = Bench::new();
    let document = description();
    let token = bench.token(OWNER, &[FORMER, NEWER, APPLICATIONS].concat());
    let check = |route: &str, method: &str, reply: &RoutingReply| {
        let operation = &document["paths"][format!("/{route}")][method.to_lowercase()];
        let mut response = &operation["responses"][reply.status.to_string()];
        if let Some(reference) = response["$ref"].as_str() {
            response = document.pointer(&reference[1..]).unwrap();
        }
        let schema = &response["content"]["application/json"]["schema"];
        let place = format!("{method} {route} {}", reply.status);
        assert!(schema.is_object(), "{place} : statut non décrit, {}", reply.body);
        assert_eq!(mismatch(&document, schema, &parsed(reply), &place), None);
    };
    let key = "Idempotency-Key: commande-1\r\n";
    let launch = with(debian(), "start_now", json!(true)).to_string();
    for (method, route, path, headers, body, status) in [
        ("POST", "deployments", "deployments", key, launch.as_str(), 201),
        ("POST", "deployments", "deployments", key, launch.as_str(), 200),
        ("POST", "deployments", "deployments", "", launch.as_str(), 400),
        ("POST", "deployments", "deployments", key, "{}", 422),
        ("POST", "deployments", "deployments", "Idempotency-Key: commande-2\r\n", launch.as_str(), 409),
        ("POST", "devices", "devices", "", r#"{"mac":"02:00:00:00:00:21"}"#, 201),
        ("POST", "devices", "devices", "", r#"{"mac":"02:00:00:00:00:21"}"#, 409),
        ("POST", "devices/{id}/actions/rediscover", "devices/99/actions/rediscover", "", "{}", 404),
        ("GET", "deployments/{id}", "deployments/99", "", "", 404),
    ] {
        let reply = bench.send(&token, method, path, headers, body).await;
        assert_eq!(reply.status, status, "{method} {path}: {}", reply.body);
        check(route, method, &reply);
    }

    crate::web::testing::master_key();
    let added = &document["paths"]["/remote-hosts"]["post"]["requestBody"]["content"]["application/json"];
    assert_eq!(mismatch(&document, &added["schema"], &added["example"], "demande"), None);
    let added = added["example"].to_string();
    for (route, path, headers, body, status) in [
        ("remote-hosts", "remote-hosts", "", added.as_str(), 201),
        ("remote-hosts", "remote-hosts", "", added.as_str(), 409),
        ("remote-hosts", "remote-hosts", "", "{}", 422),
        ("remote-hosts/{id}/verify", "remote-hosts/1/verify", "", "{}", 409),
        ("remote-hosts/{id}/verify", "remote-hosts/9/verify", "", "{}", 404),
        ("remote-hosts/{id}/runs", "remote-hosts/1/runs", "", "{}", 400),
        ("remote-hosts/{id}/runs", "remote-hosts/1/runs", key, "{}", 409),
        ("devices/{id}/ansible/redeploy", "devices/7/ansible/redeploy", key, "{}", 409),
        ("devices/{id}/ansible/retry", "devices/7/ansible/retry", key, "[]", 422),
    ] {
        let reply = bench.send(&token, "POST", path, headers, body).await;
        assert_eq!(reply.status, status, "{path}: {}", reply.body);
        check(route, "POST", &reply);
    }
    bench.run("INSERT INTO init_jobs(id,job_type,status) VALUES(900,'remote:provision:1','pending')");
    bench.run("UPDATE remote_hosts SET state='ready';
               INSERT INTO settings(key,value) VALUES ('ansible_enabled','on')
               ON CONFLICT(key) DO UPDATE SET value=excluded.value;");
    let application = &document["paths"]["/application-installs"]["post"]["requestBody"]["content"]
        ["application/json"];
    assert_eq!(
        mismatch(&document, &application["schema"], &application["example"], "application"),
        None
    );
    let application = with(application["example"].clone(), "remote_host_id", json!(1)).to_string();
    let request_key = "Idempotency-Key: application-1\r\n";
    for status in [201, 200] {
        let reply = bench
            .send(&token, "POST", "application-installs", request_key, &application)
            .await;
        assert_eq!(reply.status, status, "{}", reply.body);
        check("application-installs", "POST", &reply);
    }

    let read = |state: &'static str| {
        let (bench, token, check) = (&bench, &token, &check);
        async move {
            for route in ROUTES.iter().filter(|route| route.method == Method::GET) {
                let id = if route.path.starts_with("devices") { "7" } else { "1" };
                let path = route.path.replace("{id}", id).replace("{run}", "900");
                let reply = bench.send(token, "GET", &path, "", "").await;
                assert_eq!(reply.status, 200, "{state}, {}: {}", route.path, reply.body);
                check(route.path, "GET", &reply);
                let refused = bench.send("pxe_faux", "GET", &path, "", "").await;
                assert_eq!(refused.status, 401);
                check(route.path, "GET", &refused);
            }
        }
    };
    bench.run("INSERT INTO installations(machine_id,install_status,action_id) VALUES(7,'installing',1);");
    read("en cours").await;
    bench.run(
        "UPDATE installations SET install_status='failed';
         INSERT INTO machine_events(machine_id,action_id,level,message) VALUES(7,1,'error','Disque plein');
         UPDATE actions SET status='failed',ended_at=CURRENT_TIMESTAMP WHERE id=1;
         UPDATE remote_hosts SET state='blocked',presented_fingerprint='SHA256:autre',checked_at=CURRENT_TIMESTAMP,
           checks_json='{\"connection\":\"yes\",\"sudo\":\"yes\",\"python\":\"3.13.5\",\"os_id\":\"debian\"}';
         UPDATE init_jobs SET status='failed',message='Refusé',ended_at=CURRENT_TIMESTAMP WHERE id=900;",
    );
    read("en échec").await;

    bench.run("DELETE FROM installations; DELETE FROM init_jobs; UPDATE actions SET status='cancelled'; UPDATE machines SET status='discovered';");
    let second = parsed(&bench.launch(&token, "commande-3", &debian()).await)["id"].as_i64().unwrap();
    for (route, path, status) in [
        ("deployments/{id}/cancel", format!("deployments/{second}/cancel"), 200),
        ("deployments/{id}/cancel", format!("deployments/{second}/cancel"), 409),
        ("devices/{id}/actions/rediscover", "devices/7/actions/rediscover".into(), 202),
    ] {
        let reply = bench.send(&token, "POST", &path, "", "{}").await;
        assert_eq!(reply.status, status, "{path}: {}", reply.body);
        check(route, "POST", &reply);
    }
    let powerless = bench.token(OWNER, &[Permission::DevicesRead]);
    check("deployments", "POST", &bench.send(&powerless, "POST", "deployments", key, &launch).await);
}
