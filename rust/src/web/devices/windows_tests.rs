// SPDX-License-Identifier: LGPL-3.0-only

use super::{report, serve, Report};
use crate::web::{
    testing::{html, master_key, DatabaseFile, WindowsMedia},
    winpe::Editions,
    Reply,
};
use hyper::StatusCode;
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr};

const PASSWORD: &str = "Fixture-Serveur-1";
const KEY: &str = "abcde-fghij-klmno-pqrst-uvw12";

struct Fixture {
    database: DatabaseFile,
    _media: WindowsMedia,
    editions: Editions,
}

impl Fixture {
    fn new() -> Self {
        master_key();
        let media = WindowsMedia::new(&[
            (1, "ServerDatacenterEval", "Windows Server 2025 Datacenter Evaluation"),
            (2, "Professional", "Windows 11 Professionnel"),
            (3, "ServerStandard", "Windows Server 2025 Standard"),
        ]);
        let database = DatabaseFile::new(&format!(
            r#"
            INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
            INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64',
              '{{"boot_mac":"02:00:00:00:00:07","discovery_ip":"192.0.2.50","inventory":{{"boot_mode":"UEFI"}},
                "disks":[{{"name":"sda","serial":"DEMO-01","identity":{{"kind":"serial","value":"DEMO-01","status":"valid"}}}}]}}');
            INSERT INTO presets(id,name,distro,variant,version_full,admin_user_login) VALUES
              (1,'Serveur','windows','netboot','{}',''),
              (2,'Poste','windows','netboot','{}',''),
              (3,'Serveur sous licence','windows','netboot','{}','');"#,
            media.edition(1), media.edition(2), media.edition(3)
        ));
        let editions = Editions::load(&media.root).unwrap();
        Self { database, _media: media, editions }
    }

    fn page(&self) -> String {
        html(serve(&self.database.open(), &self.database.0, 7, &self.editions, None, true, None).unwrap())
    }

    fn submit(&self, fields: &[(&str, &str)]) -> Reply {
        let form = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        serve(&self.database.open(), &self.database.0, 7, &self.editions, None, true, Some(form.as_bytes())).unwrap()
    }

    fn post(&self, fields: &[(&str, &str)]) -> StatusCode {
        self.submit(fields).status()
    }

    fn stored(&self) -> String {
        self.database
            .open()
            .query_row("SELECT value FROM settings WHERE key='winpe_model_target'", [], |row| row.get(0))
            .unwrap()
    }
}

fn unattended(preset: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("preset", preset),
        ("disk", "/dev/sda:DEMO-01"),
        ("confirm", "yes"),
        ("setup_mode", "unattended"),
        ("computer_name", "PXE-SRV-01"),
        ("password", PASSWORD),
        ("locale", "fr-FR"),
    ]
}

#[test]
fn server_model_offers_the_administrator_fieldset() {
    let page = Fixture::new().page();

    assert!(page.contains(r#"<option value="1" data-winpe-stock data-winpe-server>Serveur</option>"#));
    assert!(page.contains(r#"<option value="2" data-winpe-stock>Poste</option>"#));
    let start = page.find("<fieldset hidden disabled data-winpe-server-account>").unwrap();
    let fieldset = &page[start..start + page[start..].find("</fieldset>").unwrap()];
    assert!(fieldset.contains("Mot de passe du compte Administrator"));
    assert!(fieldset.contains(r#"name="product_key""#));
    assert!(!fieldset.contains(r#"name="username""#));
}

#[test]
fn server_assignment_seals_the_password_and_key() {
    let fixture = Fixture::new();
    let mut fields = unattended("3");
    fields.push(("product_key", KEY));

    assert_eq!(fixture.post(&fields), StatusCode::SEE_OTHER);
    let stored = fixture.stored();
    let settings: serde_json::Value = serde_json::from_str(&stored).unwrap();
    let settings = &settings["plan"]["unattended"];
    assert_eq!(settings["server"], true);
    assert!(settings["sealed_password"].is_string() && settings["sealed_product_key"].is_string());
    for secret in [PASSWORD, KEY, &KEY.to_ascii_uppercase()] {
        assert!(!stored.contains(secret), "{secret}");
    }
}

#[test]
fn server_assignment_refuses_a_username_and_client_refuses_a_key() {
    let fixture = Fixture::new();
    let mut server = unattended("1");
    server.push(("username", "pxe-local"));
    assert_eq!(fixture.post(&server), StatusCode::UNPROCESSABLE_ENTITY);

    let mut client = unattended("2");
    client.push(("username", "pxe-local"));
    client.push(("product_key", KEY));
    assert_eq!(fixture.post(&client), StatusCode::UNPROCESSABLE_ENTITY);
    client.pop();
    assert_eq!(fixture.post(&client), StatusCode::SEE_OTHER);
    assert!(!fixture.stored().contains(r#""server""#));
}

// The key only applies to retail or volume media; an evaluation image fails in specialize.
#[test]
fn evaluation_media_refuses_a_product_key() {
    let fixture = Fixture::new();
    let mut fields = unattended("1");
    fields.push(("product_key", KEY));

    assert_eq!(fixture.post(&fields), StatusCode::UNPROCESSABLE_ENTITY);
    fields.pop();
    assert_eq!(fixture.post(&fields), StatusCode::SEE_OTHER);
}

const PUBLIC_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFixtureFixtureFixtureFixtureFixtureFixture1 ansible@pxe.invalid";

// Model 3 (Windows Server Standard) carries a playbook and Ansible is ready.
fn provisioned() -> Fixture {
    let fixture = Fixture::new();
    fixture.database.open().execute_batch(&format!(
        r#"INSERT INTO settings(key,value) VALUES('ansible_enabled','on'),('ansible_ssh_pubkey','{PUBLIC_KEY}'),('ansible_target_user','ansible');
           UPDATE presets SET ansible_role='baseline',ansible_extra_vars='{{"site":"demo"}}' WHERE id=3;"#
    )).unwrap();
    fixture
}

fn binding(fixture: &Fixture) -> Value {
    serde_json::from_str(&fixture.stored()).unwrap()
}

#[test]
fn a_server_playbook_needs_the_unattended_server_mode() {
    let fixture = provisioned();
    let interactive = [("preset", "3"), ("disk", "/dev/sda:DEMO-01"), ("confirm", "yes"), ("setup_mode", "interactive")];
    let reply = fixture.submit(&interactive);
    assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html(reply).contains("Le playbook Ansible exige la configuration automatique de Windows Server"));

    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    assert_eq!(binding(&fixture)["plan"]["provisioning"], json!({"role": "baseline", "extra_vars": r#"{"site":"demo"}"#}));

    let mut without = unattended("3");
    without.push(("ansible_mode", "off"));
    assert_eq!(fixture.post(&without), StatusCode::SEE_OTHER);
    assert!(binding(&fixture)["plan"].get("provisioning").is_none());

    let mut chosen = unattended("1");
    chosen.extend([("ansible_mode", "override"), ("ansible_role", "durcissement"), ("ansible_extra_vars", "")]);
    assert_eq!(fixture.post(&chosen), StatusCode::SEE_OTHER);
    assert_eq!(binding(&fixture)["plan"]["provisioning"], json!({"role": "durcissement"}));
}

#[test]
fn a_server_playbook_needs_the_ansible_key_and_account() {
    let fixture = provisioned();
    fixture.database.open().execute("UPDATE settings SET value='' WHERE key='ansible_ssh_pubkey'", []).unwrap();

    let reply = fixture.submit(&unattended("3"));
    assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html(reply).contains("Configurez la clé publique et le compte technique du module Ansible"));

    fixture.database.open().execute("UPDATE settings SET value='off' WHERE key='ansible_enabled'", []).unwrap();
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER, "without Ansible the server installs alone");
    assert!(binding(&fixture)["plan"].get("provisioning").is_none());
}

#[test]
fn the_applied_image_opens_the_ansible_installation() {
    let fixture = provisioned();
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    let mut db = fixture.database.open();
    db.execute("UPDATE settings SET value=json_set(value,'$.served',json('true')) WHERE key='winpe_model_target'", []).unwrap();
    let key = binding(&fixture)["plan"]["key"].as_str().unwrap().to_owned();
    let peer = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 50));

    assert!(report(&mut db, &key, peer, Report::Applied).unwrap());
    assert!(report(&mut db, &key, peer, Report::Applied).unwrap());
    assert!(super::boot_target(&db).unwrap().is_some(), "its own action keeps the disk boot");

    let action = binding(&fixture)["plan"]["provisioning"]["action"].as_i64().unwrap();
    let (kind, status, token): (String, String, String) = db
        .query_row("SELECT type,status,token FROM actions WHERE id=?1 AND machine_id=7", [action], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap();
    assert_eq!((kind.as_str(), status.as_str(), token.len()), ("install_only", "running", 64));
    let installations: Vec<(String, String)> = db
        .prepare("SELECT install_status,ansible_status FROM installations WHERE machine_id=7 AND action_id=?1").unwrap()
        .query_map([action], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
        .collect::<Result<_, _>>().unwrap();
    assert_eq!(installations, [("success".to_owned(), "pending".to_owned())]);
    let (hostname, status, config): (String, String, String) = db
        .query_row("SELECT hostname,status,install_config_json FROM machines WHERE id=7", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap();
    assert_eq!((hostname.as_str(), status.as_str()), ("PXE-SRV-01", "installed"));
    let config: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(config["ansible_role"], "baseline");
    assert_eq!(config["ansible_extra_vars"], r#"{"site":"demo"}"#);
    assert_eq!(config["target_os"], "windows");
    assert_eq!(config["_pending_action_id"], action);
    let expected: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id=?1 AND checkpoint='os_first_boot_expected')", [action], |row| row.get(0))
        .unwrap();
    assert!(expected);
}
