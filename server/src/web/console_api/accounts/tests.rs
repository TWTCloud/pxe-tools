// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, Bench, ATELIER, JSON, ORIGIN, ROOT,
};
use crate::web::{access::Permission, testing::RoutingReply};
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
             INSERT INTO access_events(actor,operation,target) SELECT 'atelier','api.device_create','appareil n° '||i FROM n;",
        )
        .unwrap();
    let events = get(&bench, ROOT, "/admin/api/access-events").await;
    assert_eq!(events["events"][0]["target"], "appareil n° 40");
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
