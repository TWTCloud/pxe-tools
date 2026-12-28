// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT,
};
use crate::web::{
    access::Permission,
    testing::{debian_media, RoutingReply, INSTALLABLE},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

const API: &str = "/admin/api";
const REQUEST: &str = include_str!("../../../../../console/contract/install-debian-request.json");
const PARTITION: &str = include_str!("../../../../../console/contract/partition-request.json");

/// L’appareil 7 prêt à recevoir Debian, avec le modèle 1.
fn bench() -> Bench {
    debian_media();
    let bench = Bench::new();
    bench.database.open().execute_batch(INSTALLABLE).unwrap();
    bench
}

async fn call(bench: &Bench, user: &str, method: &str, path: &str, body: &Value) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench
        .send(method, &format!("{API}{path}"), &headers, &body.to_string())
        .await
}

async fn accepted(bench: &Bench, method: &str, path: &str, body: Value, status: u16) -> Value {
    let reply = call(bench, ROOT, method, path, &body).await;
    assert_eq!(reply.status, status, "{method} {path} {body}: {}", reply.body);
    if status == 204 {
        return Value::Null;
    }
    serde_json::from_str(&reply.body).unwrap()
}

fn debian() -> Value {
    serde_json::from_str(REQUEST).unwrap()
}

fn with(mut body: Value, field: &str, value: Value) -> Value {
    body[field] = value;
    body
}

fn scheduled(bench: &Bench) -> (String, Option<String>, i64) {
    bench
        .database
        .open()
        .query_row(
            "SELECT status,next_action,(SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'action:reboot:%')
             FROM machines WHERE id=7",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

// La première installation est terminée : l’appareil est prêt pour la suivante.
fn installed(bench: &Bench) {
    bench
        .database
        .open()
        .execute_batch(
            "UPDATE actions SET status='success'; DELETE FROM init_jobs;
             UPDATE machines SET status='installed',next_action=NULL;",
        )
        .unwrap();
}

fn plan(bench: &Bench) -> Value {
    let plan: String = bench
        .database
        .open()
        .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap();
    serde_json::from_str(&plan).unwrap()
}

// Le domaine, le compte et un réglage fin propres à une installation.
fn overridden() -> Value {
    let mut body = debian();
    for (field, value) in [
        ("domain", "atelier.example"),
        ("admin_user_login", "exploitant"),
        ("opt_ntp", "false"),
    ] {
        body = with(body, field, json!(value));
    }
    body
}

#[tokio::test]
async fn les_surcharges_et_la_derniere_configuration_passent_par_l_api() {
    let bench = bench();
    let refused = with(debian(), "admin_user_login", json!("root"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/debian", &refused).await;
    assert_error(&reply, 422, "invalid_request");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], "admin_user_login");

    accepted(&bench, "POST", "/devices/7/install/debian", overridden(), 201).await;
    installed(&bench);
    bench
        .database
        .open()
        .execute_batch("UPDATE presets SET admin_user_login='remplace' WHERE id=1;")
        .unwrap();

    let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
    assert_eq!(options["debian"]["domain"], "atelier.example");
    assert_eq!(
        options["debian"]["saved"],
        json!({
            "model": "Debian 13", "series": "trixie", "account": "exploitant",
            "root_login": false, "image": "1", "disk": "/dev/sda:DEMO-01",
        })
    );

    let again = with(debian(), "preset", json!("0"));
    accepted(&bench, "POST", "/devices/7/install/debian", again, 201).await;
    let plan = plan(&bench);
    assert_eq!(plan["domain"], "atelier.example");
    assert_eq!(plan["admin_user_login"], "exploitant");
    assert_eq!(plan["advanced"]["timezone"]["ntp"], false);
}

#[tokio::test]
async fn programmer_ne_redemarre_rien() {
    let bench = bench();
    let reply = accepted(&bench, "POST", "/devices/7/install/debian", debian(), 201).await;
    assert_same_keys(&reply, include_str!("../../../../../console/contract/device-operation.json"));
    assert_eq!(scheduled(&bench), ("configured".to_owned(), None, 0));
}

#[tokio::test]
async fn un_refus_nomme_le_champ_et_ne_programme_rien() {
    let bench = bench();
    for (body, status, code, field) in [
        (with(debian(), "confirm", json!(false)), 422, "invalid_request", "confirm"),
        (with(debian(), "hostname", json!("-mauvais")), 422, "invalid_request", "hostname"),
        (with(debian(), "inconnu", json!("x")), 422, "invalid_request", ""),
        (with(debian(), "image", json!(1)), 422, "invalid_request", ""),
    ] {
        let reply = call(&bench, ROOT, "POST", "/devices/7/install/debian", &body).await;
        assert_error(&reply, status, code);
        let error: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(error["field"].as_str().unwrap_or_default(), field, "{body}");
    }
    assert_eq!(scheduled(&bench), ("discovered".to_owned(), None, 0));
}

#[tokio::test]
async fn disque_change_donne_409() {
    let bench = bench();
    let body = with(debian(), "disk", json!("/dev/sda:AUTRE"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/debian", &body).await;
    assert_error(&reply, 409, "refused");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], "disk");
    assert_eq!(scheduled(&bench), ("discovered".to_owned(), None, 0));
}

#[tokio::test]
async fn un_blocage_est_dit_en_toutes_lettres() {
    let bench = bench();
    bench.database.open().execute_batch("UPDATE settings SET value='off' WHERE key='pxe_enabled';").unwrap();
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/debian", &debian()).await;
    assert_error(&reply, 409, "refused");
}

#[tokio::test]
async fn proxmox_backup_se_programme_avec_un_disque_identifie() {
    let bench = bench();
    let folder = bench.http_root().join("netboot/proxmox-backup/4.2-1/amd64");
    std::fs::create_dir_all(&folder).unwrap();
    for name in ["linux", "initrd.gz", "source.iso", ".managed-answer"] {
        std::fs::write(folder.join(name), b"x").unwrap();
    }
    let db = bench.database.open();
    db.execute_batch(
        r#"UPDATE machines SET inventory_json='{
          "boot_mac":"02:00:00:00:00:07","discovery_ip":"192.0.2.50","inventory":{"boot_mode":"UEFI"},
          "disks":[{"name":"sda","size_bytes":64000000000}]}' WHERE id=7;"#,
    ).unwrap();
    let mut body = json!({
        "system": "proxmox-backup", "image": "proxmox-backup-4.2-1",
        "disk": "/dev/sda:64000000000", "hostname": "pbs01.example.test", "confirm": true,
        "proxmox_email": "admin@example.test",
        "password": "un-mot-de-passe-de-test", "password_confirm": "un-mot-de-passe-de-test",
    });
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/linux", &body).await;
    assert_error(&reply, 409, "refused");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap()["field"],
        "disk"
    );
    assert_eq!(scheduled(&bench).0, "discovered");

    db.execute_batch(
        r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',
          json('[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]')) WHERE id=7;"#,
    ).unwrap();
    let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
    assert!(options["linux"]["images"]
        .as_array()
        .unwrap()
        .contains(&json!({
            "id": "proxmox-backup-4.2-1", "family": "proxmox-backup", "version": "4.2-1",
        })));
    body["disk"] = json!("/dev/sda:DEMO-01");
    accepted(
        &bench,
        "POST",
        "/devices/7/install/linux",
        body.clone(),
        201,
    )
    .await;
    let snapshot = plan(&bench);
    assert_eq!(snapshot["distro"], "proxmox-backup");
    assert_eq!(
        snapshot["linux_deployment"]["source"],
        json!({"ProxmoxBackup": "4.2-1"})
    );
    assert_eq!(snapshot["linux_deployment"]["serial"], "DEMO-01");
    assert_eq!(snapshot["linux_deployment"]["login"], "root");
    installed(&bench);
    db.execute_batch("UPDATE machines SET status='discovered', boot_arch='arm64' WHERE id=7;")
        .unwrap();
    let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
    assert!(!options["linux"]["images"]
        .to_string()
        .contains("proxmox-backup"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/linux", &body).await;
    assert_error(&reply, 409, "refused");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap()["field"],
        "image"
    );
}

#[tokio::test]
async fn adresse_fixe_refusee_hors_debian() {
    let bench = bench();
    let body = json!({
        "image": "ubuntu-24.04", "disk": "/dev/sda:DEMO-01", "hostname": "srv-demo", "confirm": true,
        "network_mode": "static", "static_ip": "192.0.2.80",
    });
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/linux", &body).await;
    assert_error(&reply, 422, "invalid_request");
    assert_eq!(scheduled(&bench), ("discovered".to_owned(), None, 0));
}

#[tokio::test]
async fn windows_une_seule_affectation() {
    let bench = bench();
    let db = bench.database.open();
    db.execute_batch(
        r#"INSERT INTO settings(key,value) VALUES('winpe_model_target',
             '{"device":7,"boot_mac":"02:00:00:00:00:07","client":"192.0.2.50","edition":"edition-fictive"}');
           INSERT INTO machines(id,mac,hostname,status) VALUES(9,'02:00:00:00:00:09','autre','discovered');"#,
    )
    .unwrap();
    let binding = || -> String {
        db.query_row("SELECT value FROM settings WHERE key='winpe_model_target'", [], |row| row.get(0))
            .unwrap()
    };
    let shown = get(&bench, ROOT, "/admin/api/devices/7/windows-assignment").await;
    assert_same_keys(&shown, include_str!("../../../../../console/contract/windows-assignment.json"));
    let other = get(&bench, ROOT, "/admin/api/devices/9/windows-assignment").await;
    assert_eq!(other, json!({"assignment": null}));

    accepted(&bench, "DELETE", "/devices/9/windows-assignment", json!({}), 204).await;
    assert!(binding().contains("edition-fictive"));
    accepted(&bench, "DELETE", "/devices/7/windows-assignment", json!({}), 204).await;
    assert_eq!(binding(), "revoked");
}

#[tokio::test]
async fn retirer_une_reservation() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch("INSERT INTO dhcp_reservations(machine_id,interface,subnet,address) VALUES(7,'eth0','192.0.2.0/24','192.0.2.60');")
        .unwrap();
    accepted(&bench, "DELETE", "/devices/7/reservation", json!({}), 204).await;
    let left: i64 = bench
        .database
        .open()
        .query_row("SELECT COUNT(*) FROM dhcp_reservations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
    let reply = call(&bench, ROOT, "DELETE", "/devices/99/reservation", &json!({})).await;
    assert_error(&reply, 404, "not_found");
}

#[tokio::test]
async fn les_choix_d_installation_suivent_le_contrat() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.boot_mac','02:00:00:00:00:07',
                 '$.discovery_ip','192.0.2.50','$.inventory',json('{"boot_mode":"UEFI"}'),
                 '$.interfaces',json('[{"name":"eno1","mac":"02:00:00:00:00:07","speed_mbps":1000}]')) WHERE id=7;
               INSERT INTO presets(id,name,distro,variant,version_full,admin_user_login)
                 VALUES(2,'Ubuntu','ubuntu','netboot','24.04','admin');"#,
        )
        .unwrap();
    accepted(&bench, "POST", "/devices/7/install/debian", overridden(), 201).await;
    installed(&bench);
    let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
    assert_same_keys(&options, include_str!("../../../../../console/contract/install-options.json"));
    assert_eq!(options["debian"]["images"][0]["id"], "1");
    assert_eq!(options["disks"], json!(["/dev/sda:DEMO-01"]));
}

#[tokio::test]
async fn groupee_montre_l_adresse_fixee_par_le_modele() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            r#"UPDATE presets SET network_mode='static',static_ip='192.0.2.80',static_cidr=24,
                 static_gateway='192.0.2.1',static_dns='192.0.2.1' WHERE id=1;
               UPDATE machines SET inventory_json=json_set(inventory_json,'$.boot_mac','02:00:00:00:00:07',
                 '$.interfaces',json('[{"name":"eno1","mac":"02:00:00:00:00:07"}]')) WHERE id=7;"#,
        )
        .unwrap();
    let preview =
        accepted(&bench, "POST", "/bulk/preflight", json!({"preset_id": "1", "machine_ids": ["7"]}), 200).await;
    assert_eq!(
        preview["targets"][0]["network_lines"],
        json!(["02:00:00:00:00:07 · 192.0.2.80/24 · Passerelle 192.0.2.1 · DNS 192.0.2.1"]),
        "{preview}"
    );
}

#[tokio::test]
async fn groupee_verifie_les_empreintes() {
    let bench = bench();
    let models = get(&bench, ROOT, "/admin/api/bulk/models").await;
    assert_same_keys(&models, include_str!("../../../../../console/contract/bulk-models.json"));

    let selection = json!({"preset_id": "1", "machine_ids": ["7"]});
    let mut preview = accepted(&bench, "POST", "/bulk/preflight", selection.clone(), 200).await;
    assert_eq!(preview["ready_count"], 1);
    let fingerprint = preview["targets"][0]["fingerprint"].as_str().unwrap().to_owned();
    // Le réseau reprend le modèle : sa forme n’est pas fixée par le contrat.
    preview["targets"][0].as_object_mut().unwrap().remove("network");
    assert_same_keys(&preview, include_str!("../../../../../console/contract/bulk-preflight.json"));

    let stale = with(selection.clone(), "fingerprints", json!({"7": "périmée"}));
    let refused = accepted(&bench, "POST", "/bulk/install", stale, 200).await;
    assert_eq!(refused["results"][0]["ok"], false);
    assert_eq!(scheduled(&bench), ("discovered".to_owned(), None, 0));

    let checked = with(selection, "fingerprints", json!({"7": fingerprint}));
    let done = accepted(&bench, "POST", "/bulk/install", checked, 200).await;
    assert_same_keys(&done, include_str!("../../../../../console/contract/bulk-install.json"));
    assert_eq!(scheduled(&bench), ("configured".to_owned(), None, 0));
}

#[tokio::test]
async fn chaque_route_demande_le_droit_de_deployer() {
    let bench = bench();
    account(&bench, "lecteur", &[Permission::DevicesRead]);
    for (method, path, body) in [
        ("GET", "/devices/7/install-options", json!({})),
        ("GET", "/devices/7/windows-assignment", json!({})),
        ("GET", "/bulk/models", json!({})),
        ("POST", "/devices/7/install/debian", debian()),
        ("POST", "/devices/7/install/linux", json!({})),
        ("POST", "/devices/7/install/windows", json!({})),
        ("DELETE", "/devices/7/windows-assignment", json!({})),
        ("DELETE", "/devices/7/reservation", json!({})),
        ("POST", "/devices/7/partition-review", json!({})),
        ("POST", "/devices/7/install/partition", json!({})),
        ("GET", "/devices/7/model", json!({})),
        ("POST", "/devices/7/model", json!({"name": "Atelier"})),
        ("POST", "/bulk/preflight", json!({"preset_id": "1", "machine_ids": ["7"]})),
        ("POST", "/bulk/install", json!({"preset_id": "1", "machine_ids": ["7"]})),
    ] {
        let reply = if method == "GET" {
            bench.send(method, &format!("{API}{path}"), &bench.cookie("lecteur"), "").await
        } else {
            call(&bench, "lecteur", method, path, &body).await
        };
        assert_error(&reply, 403, "forbidden");
    }
    assert_eq!(scheduled(&bench), ("discovered".to_owned(), None, 0));
}

// L’appareil de `bench`, avec son firmware et un second disque : de quoi partitionner à la main.
fn manual_bench() -> Bench {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            r#"UPDATE machines SET inventory_json='{"inventory":{"boot_mode":"BIOS"},"disks":[
                {"name":"sda","serial":"DEMO-01","size_bytes":64000000000,"identity":{"kind":"serial","value":"DEMO-01","status":"valid"}},
                {"name":"sdb","serial":"DEMO-02","size_bytes":32000000000,"identity":{"kind":"serial","value":"DEMO-02","status":"valid"}}]}' WHERE id=7;"#,
        )
        .unwrap();
    bench
}

fn partition() -> Value {
    serde_json::from_str(PARTITION).unwrap()
}

// La vérification ne reçoit ni consentement ni mot de passe.
fn to_review(mut body: Value) -> Value {
    for field in [
        "review",
        "confirm",
        "erase",
        "admin_user_password",
        "admin_user_password_confirm",
    ] {
        body.as_object_mut().unwrap().remove(field);
    }
    body
}

fn action_types(bench: &Bench) -> Vec<String> {
    let db = bench.database.open();
    let mut statement = db.prepare("SELECT type FROM actions ORDER BY id").unwrap();
    let types = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    types
}

#[tokio::test]
async fn le_reseau_se_regle_carte_par_carte() {
    let bench = manual_bench();
    bench
        .database
        .open()
        .execute_batch(
            r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.boot_mac','02:00:00:00:00:07','$.interfaces',
                 json('[{"name":"eno1","mac":"02:00:00:00:00:07","speed_mbps":1000},{"name":"eno2","mac":"02:00:00:00:00:08"}]'))
               WHERE id=7;"#,
        )
        .unwrap();
    let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
    assert_eq!(
        options["debian"]["cards"],
        json!([
            {"mac": "02:00:00:00:00:07", "name": "eno1", "speed_mbps": 1000, "boot": true},
            {"mac": "02:00:00:00:00:08", "name": "eno2", "speed_mbps": null, "boot": false},
        ])
    );

    let mut body = to_review(partition());
    for (field, value) in [
        ("network_scope", "cards"),
        ("net_020000000008_mode", "dhcp"),
        ("net_020000000008_vlan", "20"),
    ] {
        body = with(body, field, json!(value));
    }
    let review = accepted(&bench, "POST", "/devices/7/partition-review", body.clone(), 200).await;
    assert_eq!(
        review["network"],
        json!(["02:00:00:00:00:07 · DHCP · principale", "02:00:00:00:00:08 · DHCP · VLAN 20"])
    );
    assert_eq!(review["network_notes"], json!(["Les cartes qui n’y figurent pas ne sont pas configurées."]));

    let refused = with(body, "net_020000000008_vlan", json!("5000"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/partition-review", &refused).await;
    assert_error(&reply, 422, "invalid_request");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], "network_scope");
}

#[tokio::test]
async fn le_partitionnement_manuel_se_verifie_puis_se_confirme() {
    let bench = manual_bench();

    let review = accepted(&bench, "POST", "/devices/7/partition-review", to_review(partition()), 200).await;
    assert_same_keys(&review, include_str!("../../../../../console/contract/partition-review.json"));
    assert_eq!(review["erase"][0]["path"], "/dev/sdb");
    assert_eq!(review["password_required"], true);
    assert!(action_types(&bench).is_empty());

    let confirmed = with(partition(), "review", review["fingerprint"].clone());
    for (body, status, code) in [
        (with(confirmed.clone(), "review", json!("0".repeat(64))), 409, "refused"),
        (with(confirmed.clone(), "confirm", json!(false)), 422, "invalid_request"),
        (with(confirmed.clone(), "erase", json!("")), 422, "invalid_request"),
    ] {
        let reply = call(&bench, ROOT, "POST", "/devices/7/install/partition", &body).await;
        assert_error(&reply, status, code);
    }
    assert!(action_types(&bench).is_empty());

    let done = accepted(&bench, "POST", "/devices/7/install/partition", confirmed, 201).await;
    assert_same_keys(&done, include_str!("../../../../../console/contract/device-operation.json"));
    assert_eq!(action_types(&bench), ["reinstall"]);
}

#[tokio::test]
async fn l_installation_demandee_s_enregistre_comme_modele() {
    let bench = bench();
    let reply = bench
        .send("GET", &format!("{API}/devices/7/model"), &bench.cookie(ROOT), "")
        .await;
    assert_error(&reply, 409, "refused");

    accepted(&bench, "POST", "/devices/7/install/debian", debian(), 201).await;
    let proposal = get(&bench, ROOT, "/admin/api/devices/7/model").await;
    assert_same_keys(&proposal, include_str!("../../../../../console/contract/model-proposal.json"));

    let model = json!({"name": "Atelier", "admin_user_pubkeys": ""});
    let saved = accepted(&bench, "POST", "/devices/7/model", model.clone(), 201).await;
    assert!(saved["id"].as_str().is_some_and(|id| id != "1"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/model", &model).await;
    assert_error(&reply, 409, "refused");
}

/// Les scripts et les fichiers que le preseed transporte en base64.
fn carried(seed: &str) -> String {
    seed.split("echo ")
        .skip(1)
        .filter_map(|rest| rest.split_whitespace().next())
        .filter_map(|encoded| STANDARD.decode(encoded).ok())
        .filter_map(|bytes| String::from_utf8(bytes).ok())
        .collect()
}

// Un modèle réglé carte par carte s’installe en groupe ou par la configuration avancée ; l’adresse
// saisie sans plan de cartes passe par l’assistant.
#[tokio::test]
async fn l_adresse_fixe_du_modele_est_ecrite_sur_le_systeme_installe() {
    let plan = json!({"primary": 0, "interfaces": [
        {"match_by": "mac", "match": {"mac": "02:00:00:00:00:07"}, "mode": "static",
         "static": {"ip": "192.0.2.80", "cidr": 24, "gateway": "192.0.2.1", "dns": ["192.0.2.53"]}},
        {"match_by": "mac", "match": {"mac": "02:00:00:00:00:08"}, "mode": "disabled"},
    ]});
    for (grouped, fields) in [
        (true, json!({"network_plan": plan.to_string()})),
        (
            false,
            json!({"network_mode": "static", "static_ip": "192.0.2.80", "static_cidr": "24",
                "static_gateway": "192.0.2.1", "static_dns": "192.0.2.53"}),
        ),
    ] {
        let bench = bench();
        bench
            .database
            .open()
            .execute_batch(
                r#"UPDATE presets SET admin_user_pwhash='$6$fixture$abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789./abcdefghijklmnopqrstuv';
                   UPDATE machines SET inventory_json=json_set(inventory_json,'$.interfaces',
                     json('[{"name":"eth0","mac":"02:00:00:00:00:07"},{"name":"eth1","mac":"02:00:00:00:00:08"}]')) WHERE id=7;"#,
            )
            .unwrap();
        accepted(&bench, "PUT", "/presets/1/deployment", json!({"fields": fields}), 200).await;
        if grouped {
            let selection = json!({"preset_id": "1", "machine_ids": ["7"]});
            let preview = accepted(&bench, "POST", "/bulk/preflight", selection.clone(), 200).await;
            assert_eq!(preview["ready_count"], 1, "{preview}");
            let checked = with(selection, "fingerprints", json!({"7": preview["targets"][0]["fingerprint"]}));
            accepted(&bench, "POST", "/bulk/install", checked, 200).await;
        } else {
            accepted(&bench, "POST", "/devices/7/install/debian", debian(), 201).await;
        }

        let reply = crate::preseed::serve(
            &mut bench.database.open(),
            Some("192.0.2.50".parse().unwrap()),
            "02:00:00:00:00:07",
            None,
        )
        .unwrap();

        let status = reply.status_code().0;
        let seed = String::from_utf8(reply.into_reader().into_inner()).unwrap();
        assert_eq!(status, 200, "{seed}");
        let written = carried(&seed);
        assert!(
            written.contains(
                "iface __IFNAME__ inet static\n    address 192.0.2.80\n    netmask 255.255.255.0\n    gateway 192.0.2.1\n"
            ),
            "{written}"
        );
        assert!(written.contains("printf 'nameserver %s\\n' 192.0.2.53 > /etc/resolv.conf"), "{written}");
        assert!(!written.contains("02:00:00:00:00:08"), "{written}");
    }
}
