// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::web::testing::{html, DatabaseFile};

const SEED: &str = r#"
    INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
    INSERT INTO presets(id,name,distro,codename,network_mode,partition_mode,root_login_mode,admin_user_login,admin_user_pwhash)
      VALUES(1,'Debian 13','debian','trixie','dhcp','default','disabled','technique','$6$demo');
    INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64',
      '{"disks":[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#;

fn install(fields: &[(&str, &str)]) -> (StatusCode, String) {
    let file = DatabaseFile::new(SEED);
    let mut values = vec![
        ("hostname", "srv-demo"),
        ("disk", "/dev/sda:DEMO-01"),
        ("image", "1"),
        ("preset", "1"),
        ("confirm", "yes"),
    ];
    for (key, value) in fields {
        values.retain(|(name, _)| name != key);
        values.push((key, value));
    }
    let body = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(values)
        .finish();
    let reply = schedule(&file.0, 7, body.as_bytes(), "operator", false).unwrap();
    (reply.status(), html(reply))
}

fn field<'a>(page: &'a str, name: &str) -> &'a str {
    let name = format!(r#"name="{name}""#);
    page.split('<')
        .find(|tag| (tag.starts_with("input") || tag.starts_with("select")) && tag.contains(&name))
        .expect("form field")
}

#[test]
fn a_refused_hostname_comes_back_in_the_form_with_its_rule() {
    let (status, page) = install(&[("hostname", "Srv_Demo <01>")]);

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains(r#"action="/admin/inventaire/7/install""#));
    assert!(page.contains(r#"value="Srv_Demo &lt;01&gt;""#));
    assert!(page.contains("lettres sans accent, des chiffres et des tirets"));
    let field = field(&page, "hostname");
    assert!(field.contains(r#"aria-invalid="true""#));
    assert!(field.contains(r#"aria-describedby="form-problem install-hostname-help""#));
}

#[test]
fn the_rest_of_the_entry_is_kept_but_the_erasure_must_be_confirmed_again() {
    let (_, page) = install(&[
        ("hostname", "-"),
        ("network_mode", "static"),
        ("static_ip", "192.0.2.80"),
    ]);

    assert!(page.contains(r#"<option value="/dev/sda:DEMO-01" selected>"#));
    assert!(page.contains(r#"<option value="1" selected data-system="debian""#));
    assert!(page.contains(r#"<option value="static" selected>"#));
    assert!(page.contains(r#"name="static_ip" value="192.0.2.80""#));
    assert!(!field(&page, "confirm").contains("checked"));
}

#[test]
fn each_refusal_points_to_its_field() {
    for (change, status, name) in [
        (("disk", "/dev/sda:AUTRE"), 409, "disk"),
        (("disk", ""), 422, "disk"),
        (("image", ""), 422, "image"),
        (("preset", "x"), 422, "preset"),
        (("confirm", "no"), 422, "confirm"),
        (("image", "99"), 409, "image"),
    ] {
        let (found, page) = install(&[change]);
        assert_eq!(found.as_u16(), status, "{change:?}");
        let tag = field(&page, name);
        assert!(tag.contains(r#"aria-invalid="true""#), "{change:?}: {tag}");
    }
}

#[test]
fn a_static_address_outside_the_pxe_network_is_explained() {
    let file = DatabaseFile::new(SEED);
    let selection = |address: &str, prefix: &str| Selection {
        network_mode: "static".into(),
        static_ip: address.into(),
        static_cidr: prefix.into(),
        ..selection(b"hostname=a&disk=b&image=1&preset=1&confirm=yes").unwrap()
    };
    let field = |choice: Selection| choice.network(&file.open()).unwrap().unwrap_err().field;

    assert_eq!(field(selection("203.0.113.80", "24")), "static_ip");
    assert_eq!(field(selection("adresse", "24")), "static_ip");
    assert_eq!(field(selection("192.0.2.80", "33")), "static_cidr");
    assert!(selection("192.0.2.80", "24")
        .network(&file.open())
        .unwrap()
        .is_ok());
}

fn diagnose(body: &str) -> (StatusCode, String) {
    let file = DatabaseFile::new(SEED);
    let route = diagnostics::Route::Start;
    let reply = diagnostics::submit(&route, &file.0, 7, body.as_bytes(), "operator", true).unwrap();
    (reply.status(), html(reply))
}

#[test]
fn a_refused_diagnostic_keeps_the_chosen_tests() {
    let (status, page) =
        diagnose("mode%3A%2Fdev%2Fsda%3ADEMO-01=badblocks_fixed_rw&parallel=1&confirm=oui");

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("Saisissez DETRUIRE en majuscules"));
    assert!(page.contains(r#"<option value="badblocks_fixed_rw" selected>"#));
    assert!(page.contains(r#"<option value="1" selected>"#));
    assert!(!page.contains(r#"value="oui""#));
}

#[test]
fn a_diagnostic_without_any_test_or_with_a_changed_disk_is_explained() {
    let (status, page) = diagnose("mode%3A%2Fdev%2Fsda%3ADEMO-01=");
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("Choisissez un test pour au moins un disque"));

    let (status, page) = diagnose("mode%3A%2Fdev%2Fsda%3AAUTRE=smart_short");
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("Un disque sélectionné a changé"));
    assert!(page.contains(r#"action="/admin/inventaire/7/disktest""#));
}

#[test]
fn a_name_ansible_reads_as_other_hosts_is_neither_scheduled_nor_registered() {
    for name in ["all", "Localhost"] {
        let (status, page) = install(&[("hostname", name)]);
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
        assert!(field(&page, "hostname").contains(r#"aria-invalid="true""#), "{name}");
        assert!(page.contains(crate::ansible_hosts::RULE), "{name}");
    }

    let file = DatabaseFile::new(
        r#"INSERT INTO settings(key,value) VALUES('ansible_enabled','on'),('ansible_inventory_groups','["serveurs-web"]');"#,
    );
    // Le formulaire d’ajout, que l’API publique emprunte aussi, n’a pas d’autre contrôle du nom.
    for name in ["all", "web*", "a,b", "serveurs-web"] {
        let body = form_urlencoded::Serializer::new(String::new())
            .append_pair("mac", "02:00:00:00:00:01")
            .append_pair("hostname", name)
            .finish();
        let reply = register(&file.0, Some(body.as_bytes())).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY, "{name}");
    }
    let devices: i64 = file
        .open()
        .query_row("SELECT COUNT(*) FROM machines", [], |row| row.get(0))
        .unwrap();
    assert_eq!(devices, 0);
}
