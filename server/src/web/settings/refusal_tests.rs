// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::web::testing::{html, DatabaseFile};

fn send(route: Route, body: &str) -> (StatusCode, String, Connection) {
    let file = DatabaseFile::new(
        r#"INSERT INTO users(username,password_hash,is_admin) VALUES('admin','unused',1);
           INSERT INTO settings(key,value) VALUES('default_dns','["192.0.2.1"]');"#,
    );
    let db = file.open();
    let admin = access::account(&db, "admin", false).unwrap().unwrap();
    let reply = route
        .serve(&db, &file.0, Some(Bytes::from(body.to_owned())), false, &admin, "")
        .unwrap();
    let status = reply.status();
    (status, html(reply), file.open())
}

fn input<'a>(page: &'a str, id: &str) -> &'a str {
    let id = format!(r#"id="{id}""#);
    page.split('<')
        .find(|tag| tag.starts_with("input") && tag.contains(&id))
        .expect("input")
}

#[test]
fn a_refused_dns_server_comes_back_with_the_other_entries() {
    let (status, page, db) = send(
        Route::Dns,
        "default_dns%5B%5D=192.0.2.53&default_dns%5B%5D=192.0.2.300&default_dns%5B%5D=",
    );

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("Rien n’a été enregistré. Corrigez le champ signalé ci-dessous."));
    assert!(page.contains("Indiquez une adresse IPv4, par exemple 192.0.2.53"));
    assert!(input(&page, "dns-1").contains(r#"value="192.0.2.53""#));
    let refused = input(&page, "dns-2");
    assert!(refused.contains(r#"value="192.0.2.300""#) && refused.contains(r#"aria-invalid="true""#));
    assert!(!input(&page, "dns-1").contains("aria-invalid"));
    assert_eq!(setting(&db, "default_dns").unwrap(), r#"["192.0.2.1"]"#);
}

#[test]
fn an_unreadable_settings_form_gets_a_page_of_the_console() {
    let (status, page, _) = send(Route::Ipxe, "ipxe_enabled=peut-etre");

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.to_ascii_lowercase().starts_with("<!doctype html>"));
    assert!(page.contains("Le formulaire n’a pas pu être lu"));
    assert!(page.contains(r#"href="/settings">Retour aux paramètres PXE"#));
}

#[test]
fn a_refused_reset_names_its_cause_without_flagging_a_field() {
    let file = DatabaseFile::new("INSERT INTO users(username,password_hash,is_admin) VALUES('admin','unused',1);");
    let db = file.open();
    let admin = access::account(&db, "admin", false).unwrap().unwrap();
    let draft = Draft::new(b"", Refusal::conflict("", "Une réinitialisation est déjà demandée."));
    let reply = Route::General.general(&db, false, &admin, None, &draft, None).unwrap();

    assert_eq!(reply.status(), StatusCode::CONFLICT);
    let page = html(reply);
    assert!(page.contains(r#"role="alert" tabindex="-1" autofocus>Une réinitialisation est déjà demandée."#));
    assert!(!page.contains("aria-invalid") && !page.contains("field-error"));
}
