// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::web::testing::{html, DatabaseFile};

fn send(file: &DatabaseFile, form: &str, unavailable: Option<&str>) -> (u16, Value) {
    let reply = save(&file.0, form.as_bytes(), unavailable).unwrap();
    (reply.status().as_u16(), serde_json::from_str(&html(reply)).unwrap())
}

fn jobs(file: &DatabaseFile) -> i64 {
    file.open()
        .query_row("SELECT COUNT(*) FROM init_jobs WHERE job_type=?1", [iso_share::JOB], |row| row.get(0))
        .unwrap()
}

#[test]
fn the_share_is_off_until_an_address_is_allowed() {
    let file = DatabaseFile::new("");
    let initial = state(&file.open(), None).unwrap();
    assert_eq!(
        initial,
        json!({"enabled": false, "clients": [], "unavailable": null, "export": "/var/lib/pxe-tools-share",
               "mount_options": "vers=4.2", "keep_debian_iso": false, "job": null})
    );
    for form in ["enabled=on", "enabled=on&clients=", "enabled=on&clients=+"] {
        let (status, body) = send(&file, form, None);
        assert_eq!((status, &body["field"]), (422, &json!("clients")), "{form}");
    }
    assert_eq!(state(&file.open(), None).unwrap(), initial);
}

#[test]
fn allowed_addresses_are_stored_then_applied() {
    let file = DatabaseFile::new("");
    let form = "enabled=on&clients=192.0.2.0%2F24&clients=198.51.100.7&clients=198.51.100.7%2F32";
    let (status, body) = send(&file, form, None);
    assert_eq!(status, 202);
    assert_eq!(body["clients"], json!(["192.0.2.0/24", "198.51.100.7"]));
    assert_eq!((&body["enabled"], &body["job"]["status"]), (&json!(true), &json!("pending")));
    assert_eq!(state(&file.open(), None).unwrap(), body);

    // One pending job reads the latest settings, including a stop.
    let (status, body) = send(&file, "enabled=off&clients=192.0.2.0%2F24", None);
    assert_eq!((status, &body["enabled"]), (202, &json!(false)));
    assert_eq!(jobs(&file), 1);
    let (status, _) = send(&file, "enabled=off", None);
    assert_eq!((status, jobs(&file)), (200, 1));
}

#[test]
fn a_refused_request_changes_nothing() {
    let file = DatabaseFile::new("");
    send(&file, "enabled=on&clients=192.0.2.10", None);
    let before = state(&file.open(), None).unwrap();
    let many: String = (1..=33).map(|host| format!("&clients=192.0.2.{host}")).collect();
    for form in [
        "clients=192.0.2.11", "enabled=oui", "enabled=on&enabled=off", "enabled=on&clients=192.0.2.11&path=%2F",
        "enabled=on&clients=0.0.0.0%2F0", "enabled=on&clients=*", "enabled=on&clients=192.0.2.11(rw)",
        &format!("enabled=on{many}"),
    ] {
        assert_eq!(send(&file, form, None).0, 422, "{form}");
    }
    let (status, body) = send(&file, "enabled=on&clients=192.0.2.11", Some("Installez le serveur NFS."));
    assert_eq!((status, &body["message"]), (409, &json!("Installez le serveur NFS.")));
    assert_eq!(state(&file.open(), None).unwrap(), before);
    // A share must stop even when the NFS server was removed.
    assert_eq!(send(&file, "enabled=off", Some("Installez le serveur NFS.")).0, 202);
}

#[test]
fn a_failed_job_gives_its_reason() {
    let file = DatabaseFile::new("");
    file.open()
        .execute(
            "INSERT INTO init_jobs(id,job_type,status,log) VALUES(4,?1,'failed',?2)",
            [iso_share::JOB, "[worker] $ script\nERREUR : volume absent\n\n[worker] exit code = 1\n"],
        )
        .unwrap();
    assert_eq!(
        state(&file.open(), None).unwrap()["job"],
        json!({"id": "4", "status": "failed", "error": "volume absent"})
    );
    assert_eq!(send(&file, "enabled=off", None).0, 202);
}

#[test]
fn keeping_debian_isos_is_optional_and_independent_of_enabling_nfs() {
    let file = DatabaseFile::new("");
    let (status, body) = send(&file, "enabled=off&keep_debian_iso=on", None);
    assert_eq!(status, 200);
    assert_eq!(body["keep_debian_iso"], true);
    assert_eq!(setting(&file.open(), "keep_iso").unwrap(), "on");
    assert_eq!(send(&file, "enabled=off", None).1["keep_debian_iso"], true);
    assert_eq!(send(&file, "enabled=off&keep_debian_iso=off", None).1["keep_debian_iso"], false);
}
