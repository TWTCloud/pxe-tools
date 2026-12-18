// SPDX-License-Identifier: LGPL-3.0-only

use super::serve;
use crate::web::{
    testing::{html, master_key, DatabaseFile, WindowsMedia},
    winpe::Editions,
};
use hyper::StatusCode;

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
        html(serve(&self.database.open(), &self.database.0, 7, &self.editions, None, None).unwrap())
    }

    fn post(&self, fields: &[(&str, &str)]) -> StatusCode {
        let form = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        serve(&self.database.open(), &self.database.0, 7, &self.editions, None, Some(form.as_bytes()))
            .unwrap()
            .status()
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
