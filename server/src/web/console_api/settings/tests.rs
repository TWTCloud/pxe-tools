// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT};
use super::{network_field, network_fields, NetworkRequest};
use crate::{
    boot_networks::Network,
    web::{access::Permission, onboarding, testing::RoutingReply},
};
use serde_json::{json, Value};
use std::net::Ipv4Addr;

const READER: &str = "lecteur";
/// Peut modifier les réglages, sans être administrateur.
const EDITOR: &str = "regleur";

fn bench() -> Bench {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO settings(key,value) VALUES('default_dns','[\"192.0.2.53\"]');
             INSERT INTO machines(id,mac,status) VALUES(1,'02:00:00:00:00:01','discovered');",
        )
        .unwrap();
    account(&bench, READER, &[Permission::SettingsRead]);
    account(&bench, EDITOR, &[Permission::SettingsRead, Permission::SettingsEdit]);
    bench
}

fn count(bench: &Bench, table: &str) -> i64 {
    bench
        .database
        .open()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))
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
async fn les_reglages_suivent_les_droits_des_pages() {
    let bench = bench();
    let general = get(&bench, ROOT, "/admin/api/settings").await;
    assert_same_keys(&general, include_str!("../../../../../console/contract/settings.json"));
    let services = get(&bench, ROOT, "/admin/api/settings/services").await;
    assert_same_keys(
        &services,
        include_str!("../../../../../console/contract/settings-services.json"),
    );

    let read_only = get(&bench, READER, "/admin/api/settings").await;
    assert_eq!(read_only["editable"]["general"], false);
    let dns = r#"{"addresses":["192.0.2.1"]}"#;
    let refused = send(&bench, READER, "PUT", "/admin/api/settings/dns", dns).await;
    assert_error(&refused, 403, "forbidden");

    let saved = send(&bench, EDITOR, "PUT", "/admin/api/settings/dns", dns).await;
    assert_eq!(answered(&saved, 200)["dns"], json!(["192.0.2.1"]));
    // Le délai d’attente, la session et le réseau restent à l’administrateur.
    for (method, path, body) in [
        ("PATCH", "/admin/api/settings/discovery", r#"{"wait_minutes":720}"#),
        ("PUT", "/admin/api/settings/session", r#"{"idle_minutes":30}"#),
        ("POST", "/admin/api/settings/pxe/apply", "{}"),
    ] {
        let refused = send(&bench, EDITOR, method, path, body).await;
        assert_error(&refused, 403, "forbidden");
    }
    let refused = bench
        .send("GET", "/admin/api/settings/network", &bench.cookie(EDITOR), "")
        .await;
    assert_error(&refused, 403, "forbidden");
    assert_eq!(count(&bench, "init_jobs"), 0);

    let invalid = r#"{"addresses":["192.0.2.1","routeur"]}"#;
    let refused = send(&bench, EDITOR, "PUT", "/admin/api/settings/dns", invalid).await;
    assert_field(&refused, "addresses.1");

    let menus = send(&bench, EDITOR, "PUT", "/admin/api/settings/ipxe", r#"{"enabled":true}"#).await;
    assert_same_keys(
        &answered(&menus, 202),
        include_str!("../../../../../console/contract/settings-jobs.json"),
    );
}

#[test]
fn dhcp_sans_confirmation_refuse() {
    let fields = |confirm: bool| {
        let request: NetworkRequest = serde_json::from_value(json!({
            "role": "server",
            "addresses": ["eth0|192.0.2.10"],
            "custom_subnet": null,
            "proxy_subnet": null,
            "dhcp": {
                "first": "192.0.2.100",
                "last": "192.0.2.150",
                "gateway": "192.0.2.1",
                "dns": ["192.0.2.53"],
                "confirm": confirm,
            },
        }))
        .unwrap();
        network_fields(&request)
    };
    let link = Network::new("eth0".into(), Ipv4Addr::new(192, 0, 2, 10), "192.0.2.0/24").unwrap();
    let Err((field, _)) = onboarding::dhcp_server_config(&fields(false), &link) else {
        panic!("le serveur DHCP ne s’active pas sans confirmation");
    };
    assert_eq!(network_field(field), "dhcp.confirm");
    assert!(onboarding::dhcp_server_config(&fields(true), &link).is_ok());
}

#[tokio::test]
async fn le_reseau_en_place_se_relit() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT OR REPLACE INTO settings(key,value) VALUES
               ('pxe_enabled','on'), ('pxe_interface','eth0'), ('pxe_ip','192.0.2.10'),
               ('pxe_subnet','192.0.2.0/24'), ('dhcp_proxy_enabled','off'),
               ('pxe_dhcp_server','{\"first\":\"192.0.2.100\",\"last\":\"192.0.2.150\",\"gateway\":\"192.0.2.1\",\"dns\":[\"192.0.2.53\"]}');",
        )
        .unwrap();
    let link = Network::new("eth0".into(), Ipv4Addr::new(192, 0, 2, 10), "192.0.2.0/24").unwrap();
    let view = onboarding::network_view(&bench.database.open(), &[link]).unwrap();
    assert_same_keys(&view, include_str!("../../../../../console/contract/settings-network.json"));
    assert_eq!(view["role"], "server");
    assert_eq!(view["addresses"][0]["selected"], true);

    let proxy = r#"{"role":"inconnu","addresses":[]}"#;
    let refused = send(&bench, ROOT, "PUT", "/admin/api/settings/network", proxy).await;
    assert_field(&refused, "role");
}

#[tokio::test]
async fn certificat_exige_la_cle() {
    let bench = bench();
    let state = get(&bench, ROOT, "/admin/api/settings/certificate").await;
    assert_same_keys(
        &state,
        include_str!("../../../../../console/contract/settings-certificate.json"),
    );
    let path = "/admin/api/settings/certificate";
    let alone = r#"{"certificate":"-----BEGIN CERTIFICATE-----"}"#;
    assert_field(&send(&bench, ROOT, "PUT", path, alone).await, "private_key");
    let key = r#"{"private_key":"-----BEGIN PRIVATE KEY-----"}"#;
    assert_field(&send(&bench, ROOT, "PUT", path, key).await, "certificate");
    let broken = r#"{"certificate":"rien","private_key":"cle-fictive-illisible"}"#;
    let refused = send(&bench, ROOT, "PUT", path, broken).await;
    assert_error(&refused, 422, "invalid_request");
    assert!(!refused.body.contains("cle-fictive-illisible"), "{}", refused.body);
}

#[tokio::test]
async fn le_port_s_essaie_avant_de_changer() {
    let bench = bench();
    let path = "/admin/api/settings/console-port";
    let tried = send(&bench, ROOT, "POST", path, r#"{"port":9443}"#).await;
    let state = answered(&tried, 202);
    assert_same_keys(&state, include_str!("../../../../../console/contract/settings-port.json"));
    assert_eq!(state["port"], 8443, "le port actuel reste servi pendant l’essai");

    let again = send(&bench, ROOT, "POST", path, r#"{"port":9444}"#).await;
    assert_error(&again, 409, "conflict");
    let cancelled = send(&bench, ROOT, "DELETE", path, "{}").await;
    assert_eq!(answered(&cancelled, 200)["trial"], Value::Null);
    let gone = send(&bench, ROOT, "DELETE", path, "{}").await;
    assert_error(&gone, 409, "conflict");
}

#[tokio::test]
async fn remise_a_zero_exige_le_mot() {
    let bench = bench();
    let path = "/admin/api/settings/reset-inventory";
    for word in [r#"{"confirm":"reinitialiser"}"#, r#"{"confirm":""}"#] {
        assert_field(&send(&bench, ROOT, "POST", path, word).await, "confirm");
    }
    let refused = send(&bench, EDITOR, "POST", path, r#"{"confirm":"REINITIALISER"}"#).await;
    assert_error(&refused, 403, "forbidden");
    assert_eq!(count(&bench, "machines"), 1);
}
