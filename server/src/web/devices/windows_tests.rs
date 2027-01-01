// SPDX-License-Identifier: AGPL-3.0-only

use super::{ready, report, serve, Report};
use crate::web::{
    testing::{html, master_key, DatabaseFile, WindowsMedia},
    winpe::{native_installer, Editions},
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
fn a_disk_without_serial_number_is_assigned_only_with_a_reliable_identity() {
    let wwid = "NAA.60022480112233445566778899AABBCC";
    let bare = r#"{"name":"sda","size_bytes":137438953472}"#;
    let hyperv = format!(
        r#"{{"name":"sda","vendor":"Msft","model":"Virtual Disk","size_bytes":137438953472,
             "identity":{{"kind":"wwid","value":"{wwid}","source":"sysfs-wwid"}}}}"#
    );
    let second = bare.replace("sda", "sdb");
    let inventory = |fixture: &Fixture, disks: &str| {
        fixture
            .database
            .open()
            .execute(
                "UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',json(?1))",
                [format!("[{disks}]")],
            )
            .unwrap();
    };
    for (disk, value, identity) in [
        (bare, "137438953472", "single"),
        (hyperv.as_str(), wwid, "wwid"),
    ] {
        let fixture = Fixture::new();
        inventory(&fixture, disk);
        let target = format!("/dev/sda:{value}");
        assert!(fixture.page().contains(&format!(r#"<option value="{target}">"#)), "{identity}");
        let fields = [("preset", "1"), ("disk", target.as_str()), ("confirm", "yes")];
        assert_eq!(fixture.post(&fields), StatusCode::SEE_OTHER, "{identity}");
        let stored: Value = serde_json::from_str(&fixture.stored()).unwrap();
        assert_eq!(stored["plan"]["identity"], identity);
        assert_eq!(stored["plan"]["serial"], value);
    }
    let fixture = Fixture::new();
    inventory(&fixture, &format!("{bare},{second}"));
    assert!(!fixture.page().contains("/dev/sda:"));
    let fields = [("preset", "1"), ("disk", "/dev/sda:137438953472"), ("confirm", "yes")];
    assert_ne!(fixture.post(&fields), StatusCode::SEE_OTHER);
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

fn host_key() -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut blob = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
    blob.extend([7; 32]);
    format!("ssh-ed25519 {}", STANDARD.encode(blob))
}

const TARGET: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 50));

// The image is applied with a playbook: returns the first-boot key.
fn applied(fixture: &Fixture) -> String {
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    let mut db = fixture.database.open();
    db.execute("UPDATE settings SET value=json_set(value,'$.served',json('true')) WHERE key='winpe_model_target'", []).unwrap();
    let key = binding(fixture)["plan"]["key"].as_str().unwrap().to_owned();
    assert!(report(&mut db, &key, TARGET, Report::Applied).unwrap());
    binding(fixture)["plan"]["first_boot_key"].as_str().unwrap().to_owned()
}

#[test]
fn ready_signal_hands_the_host_key_to_the_playbook() {
    let fixture = provisioned();
    let key = applied(&fixture);
    let mut db = fixture.database.open();

    assert!(!report(&mut db, &key, TARGET, Report::FirstBoot).unwrap(), "only the SSH script confirms the first boot");
    for refused in ["ready\nssh-rsa AAAAB3NzaC1yc2E\n", &format!("ready\n{} ansible@demo\n", host_key()), "ready\n", "prête\n"] {
        assert!(!ready(&mut db, &key, TARGET, refused.as_bytes()).unwrap(), "{refused}");
    }
    let body = format!("ready\n{}\n", host_key());
    assert!(ready(&mut db, &key, TARGET, body.as_bytes()).unwrap());
    assert!(ready(&mut db, &key, TARGET, body.as_bytes()).unwrap());

    let messages: Vec<String> = db
        .prepare("SELECT message FROM machine_events WHERE machine_id=7 AND checkpoint='os_first_boot'").unwrap()
        .query_map([], |row| row.get(0)).unwrap()
        .collect::<Result<_, _>>().unwrap();
    assert_eq!(messages.len(), 1);
    let payload: Value = serde_json::from_str(messages[0].strip_prefix("checkpoint:os_first_boot ").unwrap()).unwrap();
    assert_eq!(payload, json!({"ssh_host_key": host_key(), "_observed_remote_ip": "192.0.2.50"}));
    assert_eq!(binding(&fixture)["plan"]["first_boot"], true);
}

#[test]
fn a_failed_ssh_step_fails_the_installation() {
    let fixture = provisioned();
    let key = applied(&fixture);
    let mut db = fixture.database.open();

    assert!(!ready(&mut db, &key, TARGET, b"failed\nunknown\n").unwrap());
    assert!(ready(&mut db, &key, TARGET, b"failed\nsshd\n").unwrap());

    let (ansible, log, action): (String, String, String) = db
        .query_row(
            "SELECT i.ansible_status,i.ansible_log,a.status FROM installations i JOIN actions a ON a.id=i.action_id WHERE i.machine_id=7",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!((ansible.as_str(), action.as_str()), ("failed", "failed"));
    assert!(log.contains("service OpenSSH"), "{log}");
    let status: String = db.query_row("SELECT status FROM machines WHERE id=7", [], |row| row.get(0)).unwrap();
    assert_eq!(status, "failed");
    let confirmed: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM machine_events WHERE checkpoint='os_first_boot')", [], |row| row.get(0))
        .unwrap();
    assert!(!confirmed);
}

#[test]
fn ready_signal_needs_a_provisioned_installation() {
    let fixture = Fixture::new();
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    let mut db = fixture.database.open();
    db.execute("UPDATE settings SET value=json_set(value,'$.served',json('true')) WHERE key='winpe_model_target'", []).unwrap();
    let key = binding(&fixture)["plan"]["key"].as_str().unwrap().to_owned();
    assert!(report(&mut db, &key, TARGET, Report::Applied).unwrap());
    let first_boot = binding(&fixture)["plan"]["first_boot_key"].as_str().unwrap().to_owned();

    let body = format!("ready\n{}\n", host_key());
    assert!(!ready(&mut db, &first_boot, TARGET, body.as_bytes()).unwrap());
    assert!(report(&mut db, &first_boot, TARGET, Report::FirstBoot).unwrap());
}

#[test]
fn a_running_provisioning_keeps_its_assignment() {
    let fixture = provisioned();
    applied(&fixture);
    let before = fixture.stored();
    fixture.database.open().execute_batch(
        r#"INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(8,'02:00:00:00:00:08','srv-other','discovered','amd64',
             '{"boot_mac":"02:00:00:00:00:08","discovery_ip":"192.0.2.51","inventory":{"boot_mode":"UEFI"},
               "disks":[{"name":"sda","serial":"DEMO-02","identity":{"kind":"serial","value":"DEMO-02","status":"valid"}}]}');"#,
    ).unwrap();
    let other = || {
        let form = "preset=2&disk=%2Fdev%2Fsda%3ADEMO-02&confirm=yes";
        serve(&fixture.database.open(), &fixture.database.0, 8, &fixture.editions, None, true, Some(form.as_bytes()))
            .unwrap()
            .status()
    };

    assert_eq!(other(), StatusCode::CONFLICT, "the first-boot key lives only in this assignment");
    assert_eq!(fixture.post(&[("preset", "clear")]), StatusCode::CONFLICT);
    assert_eq!(fixture.stored(), before);

    fixture.database.open().execute("UPDATE actions SET status='cancelled' WHERE machine_id=7", []).unwrap();
    assert_eq!(other(), StatusCode::SEE_OTHER);
}

// Approved sources are checked while the operator schedules, as for Linux:
// the image may be applied long after the candidate check expired.
fn approve(db: &rusqlite::Connection, checked_at: i64) -> String {
    use crate::web::devices::approved_sources::{fingerprint, receipt};
    let scope = ["https://git.invalid/playbooks.git", "main", "config", "playbooks"];
    let content = "- hosts: all\n";
    let candidate = json!({
        "profile_fingerprint": fingerprint(&scope.join("\0")), "checked_at": checked_at,
        "revision": "a".repeat(40), "playbooks": {"baseline": "playbooks/baseline.yml"},
        "files": {"playbooks/baseline.yml": {"content": content, "sha256": fingerprint(content)}},
    });
    let raw = receipt(&candidate, "baseline").unwrap();
    for (key, value) in [
        ("ansible_repo_url", scope[0]), ("ansible_repo_branch", scope[1]), ("ansible_repo_profile", scope[2]),
        ("ansible_playbooks_dir", scope[3]), ("ansible_approved_sources", "on"),
        ("ansible_approved_candidate", &candidate.to_string()), ("ansible_approved_source:baseline", &raw),
    ] {
        db.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [key, value],
        ).unwrap();
    }
    raw
}

#[test]
fn approved_sources_are_bound_when_scheduling() {
    use crate::web::devices::approved_sources::variables_key;
    let fixture = provisioned();
    let db = fixture.database.open();
    db.execute("INSERT INTO settings(key,value) VALUES('ansible_approved_sources','on')", []).unwrap();
    assert_eq!(fixture.post(&unattended("3")), StatusCode::UNPROCESSABLE_ENTITY, "no approved receipt for the role");

    let raw = approve(&db, crate::now());
    let refused = fixture.submit(&unattended("3"));
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "the files are approved, not the variables");
    assert!(html(refused).contains("Variables Ansible non approuvées"));
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)",
        [variables_key("baseline", r#"{"site":"demo"}"#).as_str(), r#"{"site":"demo"}"#],
    ).unwrap();
    applied_after(&fixture, || {
        approve(&db, crate::now() - 3600);
    });

    let bound: String = db
        .query_row("SELECT s.receipt FROM ansible_action_sources s JOIN actions a ON a.id=s.action_id WHERE a.machine_id=7", [], |row| row.get(0))
        .unwrap();
    assert_eq!(bound, raw);
    let config: Value = serde_json::from_str(
        &db.query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get::<_, String>(0)).unwrap(),
    ).unwrap();
    assert_eq!(config["_approved_ansible_source"], crate::web::devices::approved_sources::fingerprint(&raw));
}

fn applied_after(fixture: &Fixture, before_applied: impl FnOnce()) {
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    before_applied();
    let mut db = fixture.database.open();
    db.execute("UPDATE settings SET value=json_set(value,'$.served',json('true')) WHERE key='winpe_model_target'", []).unwrap();
    let key = binding(fixture)["plan"]["key"].as_str().unwrap().to_owned();
    assert!(report(&mut db, &key, TARGET, Report::Applied).unwrap());
}

// A playbook may restart Windows: a target that boots PXE first must keep
// reaching its disk until the provisioning action ends.
#[test]
fn the_disk_stays_the_boot_target_while_the_playbook_runs() {
    let fixture = provisioned();
    let key = applied(&fixture);
    let mut db = fixture.database.open();
    assert!(ready(&mut db, &key, TARGET, format!("ready\n{}\n", host_key()).as_bytes()).unwrap());

    let target = super::boot_target(&db).unwrap().expect("disk boot");
    assert!(target.media.is_none(), "nothing left to install");
    db.execute("UPDATE actions SET status='success' WHERE machine_id=7", []).unwrap();
    assert!(super::boot_target(&db).unwrap().is_none());
}

#[test]
fn microsoft_loader_hands_the_script_once_to_the_scheduled_machine() {
    let fixture = Fixture::new();
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    let target = super::boot_target(&fixture.database.open()).unwrap().expect("scheduled machine");
    assert_eq!((target.mac.as_str(), target.media), ("02:00:00:00:00:07", Some(fixture._media.digest.clone())));

    let config = fixture._media.root.join("database.json");
    std::fs::write(&config, json!({"driver": "sqlite", "path": fixture.database.0}).to_string()).unwrap();
    let pin = "ab".repeat(32);
    let ask = |mac: &str, peer: IpAddr| {
        let server = Ipv4Addr::new(192, 0, 2, 1);
        native_installer(&config, &fixture._media.root, (mac, None), peer, server, 80, (8443, &pin)).unwrap()
    };
    assert!(ask("02-00-00-00-00-08", TARGET).is_none(), "another machine");
    assert!(ask("02-00-00-00-00-07", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 51))).is_none(), "another address");
    let script = html(ask("02-00-00-00-00-07", TARGET).expect("installation script"));
    let key = binding(&fixture)["plan"]["key"].as_str().unwrap().to_owned();
    assert!(script.contains(&format!("/pxe/windows/start/{key}/unattend-secure.xml")), "{script}");
    assert!(ask("02-00-00-00-00-07", TARGET).is_none(), "a restart must not erase the disk again");
}

#[test]
fn microsoft_loader_signs_for_the_scheduled_operation() {
    use futures_util::FutureExt;
    use http_body_util::BodyExt;
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};

    let fixture = Fixture::new();
    assert_eq!(fixture.post(&unattended("3")), StatusCode::SEE_OTHER);
    let mut db = fixture.database.open();
    let target = super::boot_target(&db).unwrap().expect("scheduled machine");
    let key = crate::web::windows_script_public_key(&db).unwrap();
    assert_eq!(crate::web::windows_script_public_key(&fixture.database.open()).unwrap(), key);

    let config = fixture._media.root.join("database.json");
    std::fs::write(&config, json!({"driver": "sqlite", "path": fixture.database.0}).to_string()).unwrap();
    let mac = target.mac.replace(':', "-");
    let other_peer = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 51));
    let previous_nonce = "ab".repeat(32);
    let ask = |nonce: &str, peer: IpAddr| {
        native_installer(
            &config,
            &fixture._media.root,
            (&mac, Some(nonce)),
            peer,
            Ipv4Addr::new(192, 0, 2, 1),
            80,
            (8443, &previous_nonce),
        ).unwrap()
    };
    assert!(ask(&previous_nonce, TARGET).is_none(), "a previous operation must not select the current one");
    assert!(ask(&target.script_nonce, other_peer).is_none());
    assert!(!super::bootstrap_failed(&mut db, &mac, &previous_nonce, TARGET).unwrap());
    assert!(!super::bootstrap_failed(&mut db, &mac, &target.script_nonce, other_peer).unwrap());
    let reply = ask(&target.script_nonce, TARGET).expect("signed script");
    assert_eq!(reply.headers()["Cache-Control"], "no-store");
    let mut envelope = reply.into_body().collect().now_or_never().unwrap().unwrap().to_bytes().to_vec();

    let mut point = vec![4];
    point.extend((0..key.len()).step_by(2).map(|i| u8::from_str_radix(&key[i..i+2], 16).unwrap()));
    let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, point);
    assert!(verifier.verify(&envelope[64..], &envelope[..64]).is_ok());
    assert_eq!(
        envelope[64..96].iter().map(|b| format!("{b:02x}")).collect::<String>(),
        target.script_nonce
    );
    envelope[96] ^= 1;
    assert!(verifier.verify(&envelope[64..], &envelope[..64]).is_err());
    assert!(super::bootstrap_failed(&mut db, &mac, &target.script_nonce, TARGET).unwrap());
    let level: String = db.query_row(
        "SELECT level FROM machine_events WHERE machine_id=7 AND checkpoint='winpe_script_failed'",
        [],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(level, "warning");
    assert!(ask(&target.script_nonce, TARGET).is_none(), "a restart must not erase the disk again");
}
