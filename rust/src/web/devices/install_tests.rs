// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::web::testing::{database, html};

fn device(hostname: &str) -> Device {
    Device {
        mac: "02:00:00:00:00:01".into(),
        hostname: hostname.into(),
        domain: None,
        status: "discovered".into(),
        arch: Some("amd64".into()),
        rescue: false,
        inventory: json!({"disks": [{"name": "/dev/sda", "serial": "DEMO-1"}]}),
    }
}

fn install_page(hostname: &str) -> String {
    html(install_form(&database(), 7, &device(hostname), false).unwrap())
}

#[test]
fn install_consent_announces_the_data_loss_and_names_the_device() {
    let page = install_page("<srv>&demo");

    assert!(page.contains(
        "Toutes les données <span data-erase-target>du disque cible</span> sur <strong>&lt;srv&gt;&amp;demo</strong> seront effacées au prochain démarrage PXE"
    ));
    assert!(!page.contains("repartitionnement"));
}

// The page script replaces the target with the selected disk and asks for the consent again.
#[test]
fn install_consent_is_tied_to_the_disk_selection() {
    let page = install_page("srv-demo");

    assert_eq!(page.matches(r#"<select id="install-disk" name="disk" data-erase-disk"#).count(), 1);
    assert_eq!(page.matches("<span data-erase-target>").count(), 1);
}

#[test]
fn install_consent_falls_back_to_the_mac_address() {
    assert!(install_page("").contains("<strong>02:00:00:00:00:01</strong> seront effacées"));
}

#[test]
fn install_form_flags_the_danger_and_offers_a_way_out() {
    let page = install_page("srv-demo");

    assert!(page.contains(r#"<button class="button--danger""#));
    assert!(page.contains(r#"<a class="button button--quiet" href="/admin/inventaire/7">Annuler</a>"#));
    assert!(page.contains(r#"<label for="install-disk">Disque cible</label>"#));
}
