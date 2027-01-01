// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, submit, Bench, ATELIER, FORM, JSON, LIST, ORIGIN,
    ROOT,
};
use super::{accounts, change, create, AccountChange, NewAccount};
use crate::web::{
    access::{self, Permission},
    oidc::SignIn,
    testing::RoutingReply,
};
use serde_json::{json, Value};

const ACCOUNTS: &str = "/admin/api/accounts";
const TOKENS: &str = "/admin/api/tokens";
const TECHNICIEN: &str = "technicien";

async fn send(bench: &Bench, user: &str, method: &str, path: &str, body: &str) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, path, &headers, body).await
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

async fn listed(bench: &Bench, username: &str) -> Value {
    let view = get(bench, ROOT, ACCOUNTS).await;
    view["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["username"] == username)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn modification_preserve_les_droits() {
    let bench = Bench::new();
    account(
        &bench,
        TECHNICIEN,
        &[
            Permission::DevicesRead,
            Permission::ActivityClose,
            Permission::Logs,
        ],
    );
    let rights = json!(["devices.read", "activity.close", "logs.read"]);
    let technician = listed(&bench, TECHNICIEN).await;
    assert_eq!(technician["rights"], rights);
    let path = format!("{ACCOUNTS}/{}", technician["id"].as_str().unwrap());

    for change in [
        r#"{"enabled":false}"#,
        r#"{"admin":true}"#,
        r#"{"admin":false,"enabled":true}"#,
    ] {
        answered(&send(&bench, ROOT, "PATCH", &path, change).await, 200);
        assert_eq!(
            listed(&bench, TECHNICIEN).await["rights"],
            rights,
            "{change}"
        );
    }
    let narrowed = send(
        &bench,
        ROOT,
        "PATCH",
        &path,
        r#"{"rights":["devices.read"]}"#,
    )
    .await;
    answered(&narrowed, 200);
    assert_eq!(
        listed(&bench, TECHNICIEN).await["rights"],
        json!(["devices.read"])
    );
    let unknown = send(&bench, ROOT, "PATCH", &path, r#"{"rights":["tout"]}"#).await;
    assert_field(&unknown, "rights");

    let view = get(&bench, ROOT, ACCOUNTS).await;
    assert_same_keys(
        &view,
        include_str!("../../../../../console/contract/accounts.json"),
    );
    let denied = bench
        .send("GET", ACCOUNTS, &bench.cookie(ATELIER), "")
        .await;
    assert_error(&denied, 403, "forbidden");
}

#[tokio::test]
async fn une_session_active_suit_les_droits_et_prend_fin_a_la_desactivation() {
    let bench = Bench::new();
    let technician = listed(&bench, ATELIER).await;
    let path = format!("{ACCOUNTS}/{}", technician["id"].as_str().unwrap());
    let session = bench.cookie(ATELIER);
    assert_eq!(bench.send("GET", LIST, &session, "").await.status, 200);

    let withdrawn = send(&bench, ROOT, "PATCH", &path, r#"{"rights":[]}"#).await;
    answered(&withdrawn, 200);
    let forbidden = bench.send("GET", LIST, &session, "").await;
    assert_error(&forbidden, 403, "forbidden");

    let restored = send(&bench, ROOT, "PATCH", &path, r#"{"rights":["devices.read"]}"#).await;
    answered(&restored, 200);
    assert_eq!(bench.send("GET", LIST, &session, "").await.status, 200);

    for change in [r#"{"enabled":false}"#, r#"{"enabled":true}"#] {
        answered(&send(&bench, ROOT, "PATCH", &path, change).await, 200);
        let signed_out = bench.send("GET", LIST, &session, "").await;
        assert_error(&signed_out, 401, "login_required");
    }
}

#[tokio::test]
async fn dernier_administrateur_conserve() {
    let bench = Bench::new();
    let id = listed(&bench, ROOT).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("{ACCOUNTS}/{id}");
    for change in [r#"{"enabled":false}"#, r#"{"admin":false}"#] {
        assert_error(
            &send(&bench, ROOT, "PATCH", &path, change).await,
            409,
            "conflict",
        );
    }
    let kept = listed(&bench, ROOT).await;
    assert_eq!(kept["admin"], true);
    assert_eq!(kept["enabled"], true);
}

#[tokio::test]
async fn secret_rendu_une_fois() {
    let bench = Bench::new();
    let request = |rights: &str| {
        format!(r#"{{"name":"Suivi du parc","rights":["{rights}"],"validity":"30d"}}"#)
    };
    let refused = send(&bench, ATELIER, "POST", TOKENS, &request("devices.write")).await;
    assert_field(&refused, "rights");

    let created = send(&bench, ATELIER, "POST", TOKENS, &request("devices.read")).await;
    let created = answered(&created, 201);
    assert_same_keys(
        &created,
        include_str!("../../../../../console/contract/token-secret.json"),
    );
    let secret = created["secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("pxe_"));
    let tokens = get(&bench, ATELIER, TOKENS).await;
    assert!(!tokens.to_string().contains(&secret));
    assert_same_keys(
        &tokens,
        include_str!("../../../../../console/contract/tokens.json"),
    );
    assert_eq!(tokens["tokens"][0]["state"], "active");

    let path = format!("{TOKENS}/{}", created["id"].as_str().unwrap());
    let rotate = format!("{path}/rotate");
    let rotated = send(
        &bench,
        ATELIER,
        "POST",
        &rotate,
        r#"{"rights":["devices.read"]}"#,
    )
    .await;
    assert_ne!(answered(&rotated, 200)["secret"], secret);

    let all = format!("{TOKENS}?all=true");
    let denied = bench.send("GET", &all, &bench.cookie(ATELIER), "").await;
    assert_error(&denied, 403, "forbidden");
    let everyone = get(&bench, ROOT, &all).await;
    assert_eq!(everyone["tokens"][0]["owner"], ATELIER);
    assert_eq!(everyone["tokens"][0]["own"], false);

    answered(&send(&bench, ATELIER, "DELETE", &path, "{}").await, 200);
    assert_eq!(
        get(&bench, ATELIER, TOKENS).await["tokens"][0]["state"],
        "revoked"
    );
    let again = send(&bench, ATELIER, "DELETE", &path, "{}").await;
    assert_error(&again, 404, "not_found");

    // Un programme actif ne chasse pas les révocations de l’écran.
    bench
        .database
        .open()
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<40)
             INSERT INTO access_events(actor,operation,target) SELECT 'atelier','api.device_create','appareil n° '||i FROM n;
             INSERT INTO access_events(actor,operation,target) VALUES('atelier','remote.run','srv-distant · tâche 1');",
        )
        .unwrap();
    let events = get(&bench, ROOT, "/admin/api/access-events").await;
    assert_eq!(events["events"][0]["operation"], "remote.run");
    assert_eq!(events["events"][29]["operation"], "api.device_create");
    assert_eq!(events["events"][30]["operation"], "token.revoke");
    assert_same_keys(
        &events,
        include_str!("../../../../../console/contract/access-events.json"),
    );
}

#[tokio::test]
async fn le_mot_de_passe_actuel_est_exige() {
    let bench = Bench::new();
    account(&bench, TECHNICIEN, &[Permission::DevicesRead]);
    let view = get(&bench, TECHNICIEN, "/admin/api/me/sign-in").await;
    assert_eq!(view["password"], "available");
    assert_same_keys(
        &view,
        include_str!("../../../../../console/contract/sign-in.json"),
    );

    let path = "/admin/api/me/password";
    let request = |confirm: &str| {
        json!({ "current": "essai", "password": "nouveau-mot-fictif", "confirm": confirm })
            .to_string()
    };
    let differs = send(
        &bench,
        TECHNICIEN,
        "POST",
        path,
        &request("autre-mot-fictif"),
    )
    .await;
    assert_field(&differs, "confirm");
    let wrong = send(
        &bench,
        TECHNICIEN,
        "POST",
        path,
        &request("nouveau-mot-fictif"),
    )
    .await;
    assert_field(&wrong, "current");
    assert!(!wrong.body.contains("nouveau-mot-fictif"), "{}", wrong.body);
}

const SERVICE: &str = r#"{"username":"deploiement","admin":false,"rights":["devices.read"],"service":true}"#;

async fn service(bench: &Bench) -> String {
    answered(&send(bench, ROOT, "POST", ACCOUNTS, SERVICE).await, 200);
    listed(bench, "deploiement").await["id"].as_str().unwrap().to_owned()
}

/// Le secret d’un jeton créé par `racine` pour le compte `id`.
async fn service_token(bench: &Bench, id: &str, name: &str) -> (String, String) {
    let body = json!({"name": name, "rights": ["devices.read"], "validity": "never", "account": id});
    let created = answered(&send(bench, ROOT, "POST", TOKENS, &body.to_string()).await, 201);
    let text = |field: &str| created[field].as_str().unwrap().to_owned();
    (text("id"), text("secret"))
}

async fn api(bench: &Bench, secret: &str) -> u16 {
    let bearer = format!("Authorization: Bearer {secret}\r\n");
    bench.send("GET", "/api/v1/devices", &bearer, "").await.status
}

#[tokio::test]
async fn un_service_survit_au_depart_de_la_personne_qui_l_a_cree() {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute(
            "INSERT INTO users(username,password_hash,is_admin) SELECT 'autre-admin',password_hash,1 FROM users WHERE username=?1",
            [ROOT],
        )
        .unwrap();
    let id = service(&bench).await;
    let (first, old) = service_token(&bench, &id, "Premier").await;
    assert_eq!(api(&bench, &old).await, 200);

    // Rotation sans coupure : les deux jetons servent jusqu’à la révocation de l’ancien.
    let (_, new) = service_token(&bench, &id, "Second").await;
    assert_eq!((api(&bench, &old).await, api(&bench, &new).await), (200, 200));
    answered(&send(&bench, ROOT, "DELETE", &format!("{TOKENS}/{first}"), "{}").await, 200);
    assert_eq!((api(&bench, &old).await, api(&bench, &new).await), (401, 200));

    let events = get(&bench, ROOT, "/admin/api/access-events").await;
    let named = |place: usize| (&events["events"][place]["actor"], &events["events"][place]["operation"], &events["events"][place]["target"]);
    let target = json!(format!("{first} · deploiement"));
    assert_eq!(named(0), (&json!(ROOT), &json!("token.revoke"), &target));
    assert_eq!(named(2), (&json!(ROOT), &json!("token.create"), &target));
    assert_eq!(named(3).2, "deploiement · compte de service");

    let creator = format!("{ACCOUNTS}/{}", listed(&bench, ROOT).await["id"].as_str().unwrap());
    answered(&send(&bench, "autre-admin", "PATCH", &creator, r#"{"enabled":false}"#).await, 200);
    assert_eq!(api(&bench, &new).await, 200);

    let path = format!("{ACCOUNTS}/{id}");
    answered(&send(&bench, "autre-admin", "PATCH", &path, r#"{"enabled":false}"#).await, 200);
    assert_eq!(api(&bench, &new).await, 401);
    let body = json!({"name": "Trop tard", "rights": ["devices.read"], "validity": "30d", "account": id});
    let disabled = send(&bench, "autre-admin", "POST", TOKENS, &body.to_string()).await;
    assert_field(&disabled, "account");
    answered(&send(&bench, "autre-admin", "PATCH", &path, r#"{"enabled":true}"#).await, 200);
    assert_eq!(api(&bench, &new).await, 401);
}

#[tokio::test]
async fn un_service_ne_se_connecte_jamais() {
    let bench = Bench::new();
    for (field, value) in [
        ("password", json!("un-mot-de-passe-fictif")),
        ("admin", json!(true)),
        ("code", json!("ABCD-EFGH-JKMN")),
        ("rights", json!(["devices.read", "settings.write"])),
        ("rights", json!(["disks.wipe"])),
        ("username", json!("nom avec espace")),
    ] {
        let mut body: Value = serde_json::from_str(SERVICE).unwrap();
        body[field] = value;
        assert_field(&send(&bench, ROOT, "POST", ACCOUNTS, &body.to_string()).await, field);
    }
    let id = service(&bench).await;
    let shown = listed(&bench, "deploiement").await;
    assert_eq!((&shown["service"], &shown["password"], &shown["break_glass"]), (&json!(true), &json!(false), &json!(false)));
    assert_eq!(listed(&bench, ROOT).await["service"], false);

    let path = format!("{ACCOUNTS}/{id}");
    for (field, body) in [
        ("password", r#"{"password":"un-mot-de-passe-fictif"}"#),
        ("admin", r#"{"admin":true}"#),
        ("code", r#"{"code":"ABCD-EFGH-JKMN"}"#),
        ("rights", r#"{"rights":["disks.diagnose"]}"#),
    ] {
        assert_field(&send(&bench, ROOT, "PATCH", &path, body).await, field);
    }
    answered(&send(&bench, ROOT, "PATCH", &path, r#"{"rights":["devices.read","jobs.read"]}"#).await, 200);

    let db = bench.database.open();
    assert!(crate::web::sessions::credential(&db, "deploiement").unwrap().is_none());
    assert!(access::account(&db, "deploiement", false).unwrap().is_none());
    // Même sans ces règles, la base refuse de quoi se connecter.
    for change in ["is_admin=1", "external=1", "password_hash='$2y$12$x'", "managed_password_hash='$2y$12$x'"] {
        let sql = format!("UPDATE users SET {change} WHERE id={id}");
        assert!(db.execute(&sql, []).is_err(), "{change}");
    }
}

#[tokio::test]
async fn seul_un_administrateur_cree_les_jetons_d_un_service() {
    let bench = Bench::new();
    let id = service(&bench).await;
    let person = listed(&bench, ATELIER).await["id"].as_str().unwrap().to_owned();
    let request = |account: &str, right: &str| {
        json!({"name": "Essai", "rights": [right], "validity": "30d", "account": account}).to_string()
    };
    assert_field(&send(&bench, ATELIER, "POST", TOKENS, &request(&id, "devices.read")).await, "account");
    // Un administrateur ne crée pas de jeton au nom d’une autre personne.
    for account in [person.as_str(), "99", "-1", "x"] {
        assert_field(&send(&bench, ROOT, "POST", TOKENS, &request(account, "devices.read")).await, "account");
    }
    assert_field(&send(&bench, ROOT, "POST", TOKENS, &request(&id, "devices.write")).await, "rights");
    let count: i64 = bench
        .database
        .open()
        .query_row("SELECT COUNT(*) FROM api_tokens", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);

    // Un droit retiré au service quitte ses jetons.
    let (_, secret) = service_token(&bench, &id, "Suivi").await;
    let path = format!("{ACCOUNTS}/{id}");
    answered(&send(&bench, ROOT, "PATCH", &path, r#"{"rights":["jobs.read"]}"#).await, 200);
    assert_eq!(api(&bench, &secret).await, 401);
}

#[tokio::test]
async fn derriere_un_proxy_un_service_n_est_pas_une_identite() {
    let bench = Bench::new();
    let db = bench.database.open();
    db.execute("INSERT INTO users(username,password_hash,is_admin,external) VALUES('sso:chef','!',1,1)", [])
        .unwrap();
    let chief = access::account(&db, "chef", true).unwrap().unwrap();
    let sign_in = SignIn::new(one_auth::AuthSettings::from_vars(|_| None));
    let body: NewAccount = serde_json::from_str(SERVICE).unwrap();
    assert_eq!(create(&bench.database.0, &chief, &sign_in, &body).unwrap().status(), 200);

    assert!(access::account(&db, "deploiement", true).unwrap().is_none());
    let view = accounts(&db, &chief, &sign_in).unwrap();
    let names: Vec<_> = view["accounts"].as_array().unwrap().iter().map(|account| &account["username"]).collect();
    assert_eq!(names, ["deploiement", "chef"]);

    // Une personne peut porter le même nom : le journal et la liste des jetons les distinguent.
    let person: NewAccount =
        serde_json::from_str(r#"{"username":"deploiement","admin":false,"rights":["devices.read"]}"#).unwrap();
    assert_eq!(create(&bench.database.0, &chief, &sign_in, &person).unwrap().status(), 200);
    let targets: Vec<String> = db
        .prepare("SELECT target FROM access_events WHERE operation='account.create' ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(targets, ["deploiement · compte de service", "deploiement"]);
    db.execute_batch(
        "INSERT INTO api_tokens(user_id,name,secret_hash,scopes,expires_at)
         SELECT id,'Suivi',randomblob(32),1,unixepoch()+3600 FROM users WHERE username LIKE '%deploiement' ORDER BY id",
    )
    .unwrap();
    let listed = super::tokens(&db, &chief, true).unwrap();
    assert_eq!(listed.status(), 200);
    let body = http_body_util::BodyExt::collect(listed.into_body()).await.unwrap().to_bytes();
    let listed: Value = serde_json::from_slice(&body).unwrap();
    let kinds: Vec<_> = listed["tokens"].as_array().unwrap().iter().map(|token| (&token["owner"], &token["service"])).collect();
    assert_eq!(kinds, [(&json!("deploiement"), &json!(false)), (&json!("deploiement"), &json!(true))]);
    let id: i64 = db.query_row("SELECT id FROM users WHERE service=1", [], |row| row.get(0)).unwrap();
    let off: AccountChange = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
    assert_eq!(change(&bench.database.0, &chief, &sign_in, id, &off).unwrap().status(), 200);
}

#[tokio::test]
async fn les_pages_actuelles_creent_un_service_et_son_jeton() {
    let bench = Bench::new();
    let headers = format!("{}{FORM}{ORIGIN}", bench.cookie(ROOT));
    // Une valeur inattendue ne crée pas en silence le compte d’une personne.
    let odd = bench.send("POST", access::USERS, &headers, "action=create&service=on&username=deploiement&scope=devices.read").await;
    assert_eq!(odd.status, 422, "{}", odd.body);
    submit(&bench, access::USERS, "action=create&service=1&username=deploiement&scope=devices.read").await;
    let id = listed(&bench, "deploiement").await["id"].as_str().unwrap().to_owned();
    let page = bench.send("GET", access::USERS, &bench.cookie(ROOT), "").await;
    assert!(page.body.contains("Compte de service · API seulement"), "{}", page.body);

    let page = bench.send("GET", access::TOKENS, &bench.cookie(ROOT), "").await;
    assert!(page.body.contains(&format!(r#"<option value="{id}">deploiement</option>"#)), "{}", page.body);
    let personal = bench.send("GET", access::PERSONAL_TOKENS, &bench.cookie(ROOT), "").await;
    assert!(!personal.body.contains("token-account"), "{}", personal.body);

    let form = format!("action=create&name=Suivi&validity=30d&scope=devices.read&account={id}");
    let issued = bench.send("POST", access::TOKENS, &headers, &form).await;
    assert_eq!(issued.status, 200, "{}", issued.body);
    let refused = bench.send("POST", access::PERSONAL_TOKENS, &headers, &form).await;
    assert_eq!(refused.status, 422, "{}", refused.body);
    let owner: String = bench
        .database
        .open()
        .query_row("SELECT u.username FROM api_tokens t JOIN users u ON u.id=t.user_id", [], |row| row.get(0))
        .unwrap();
    assert_eq!(owner, "deploiement");
    submit(&bench, access::USERS, &format!("action=update&id={id}&enabled=1&scope=devices.read")).await;
}
