// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT,
};
use crate::web::{access::Permission, testing::RoutingReply};
use serde_json::{json, Value};

const STORAGE: &str = "/admin/api/storage";
const FOLDERS: &str = "/admin/api/storage/folders";

async fn write(bench: &Bench, user: &str, method: &str, path: &str, body: &str) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, path, &headers, body).await
}

async fn save(bench: &Bench, directory: &str) -> RoutingReply {
    write(bench, ROOT, "PUT", STORAGE, &json!({ "directory": directory }).to_string()).await
}

async fn create(bench: &Bench, parent: &str, name: &str) -> RoutingReply {
    let body = json!({ "parent": parent, "name": name }).to_string();
    write(bench, ROOT, "POST", FOLDERS, &body).await
}

fn count(bench: &Bench, sql: &str) -> i64 {
    bench.database.open().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn chosen(bench: &Bench) -> String {
    bench
        .database
        .open()
        .query_row(
            "SELECT COALESCE((SELECT value FROM settings WHERE key='iso_storage_path'),'')",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

#[tokio::test]
async fn le_stockage_et_le_selecteur_respectent_leurs_contrats() {
    let bench = Bench::new();
    let storage = get(&bench, ROOT, STORAGE).await;
    assert_same_keys(&storage, include_str!("../../../../../console/contract/storage.json"));
    assert_eq!(storage["directory"], "");
    assert_eq!(storage["inbox"], storage["default_inbox"]);
    assert_eq!(storage["isos"], Value::Null);

    let roots = get(&bench, ROOT, FOLDERS).await;
    assert_same_keys(&roots, include_str!("../../../../../console/contract/storage-folders.json"));
    assert_eq!(roots["can_create"], false);

    let srv = get(&bench, ROOT, "/admin/api/storage/folders?path=%2Fsrv").await;
    assert_eq!(srv["path"], "/srv");
    assert_eq!(srv["parent"], Value::Null);
    assert_eq!(srv["can_create"], true);
    assert_eq!(srv["selectable"], false);
}

#[tokio::test]
async fn le_stockage_reste_aux_administrateurs_de_la_console() {
    let bench = Bench::new();
    use Permission::*;
    let all = [
        DevicesRead, DevicesEdit, DevicesDelete, Power, Deploy, Disks, Wipe, Ansible, ActivityRead,
        ActivityClose, JobsRead, PresetsRead, PresetsEdit, ImagesRead, ImagesEdit, SettingsRead,
        SettingsEdit, Logs,
    ];
    account(&bench, "tous-les-droits", &all);
    let requests = [
        ("PUT", STORAGE, r#"{"directory":""}"#),
        ("POST", FOLDERS, r#"{"parent":"/srv","name":"isos"}"#),
    ];
    for path in [STORAGE, FOLDERS] {
        let refused = bench.send("GET", path, &bench.cookie("tous-les-droits"), "").await;
        assert_error(&refused, 403, "forbidden");
        assert_error(&bench.send("GET", path, "", "").await, 401, "login_required");
    }
    for (method, path, body) in requests {
        assert_error(&write(&bench, "tous-les-droits", method, path, body).await, 403, "forbidden");
        let anonymous = format!("{JSON}{ORIGIN}");
        assert_error(&bench.send(method, path, &anonymous, body).await, 401, "login_required");
        let cookie = bench.cookie(ROOT);
        for origin in ["", "Origin: https://attaque.test\r\n", "Origin: null\r\n"] {
            let headers = format!("{cookie}{JSON}{origin}");
            assert_error(&bench.send(method, path, &headers, body).await, 403, "invalid_origin");
        }
        let form = format!("{cookie}{ORIGIN}Content-Type: text/plain\r\n");
        assert_error(&bench.send(method, path, &form, body).await, 415, "unsupported_media_type");
    }
    assert_error(&write(&bench, ROOT, "DELETE", STORAGE, "{}").await, 405, "method_not_allowed");
    assert_eq!(count(&bench, "SELECT COUNT(*) FROM init_jobs"), 0);
}

#[tokio::test]
async fn le_selecteur_refuse_les_chemins_hostiles() {
    let bench = Bench::new();
    let long = format!("%2Fsrv%2F{}", "a".repeat(1024));
    for path in [
        "%2Fetc",
        "%2F",
        "%2Fproc%2Fself%2Froot",
        "srv",
        "..%2F..%2Fetc",
        "%2Fsrv%2F..%2Fetc",
        "%2Fmnt%2F..%2F..%2Fetc",
        "%2Fsrv%00",
        "%2Fsrv%0A",
        long.as_str(),
    ] {
        let url = format!("{FOLDERS}?path={path}");
        let reply = bench.send("GET", &url, &bench.cookie(ROOT), "").await;
        assert_error(&reply, 404, "folder_unavailable");
    }
    for query in ["path=%2Fsrv&path=%2Fetc", "dossier=%2Fetc", "path=%2Fsrv&suivant=1"] {
        let url = format!("{FOLDERS}?{query}");
        let reply = bench.send("GET", &url, &bench.cookie(ROOT), "").await;
        assert_error(&reply, 422, "invalid_request");
    }
}

#[tokio::test]
async fn seul_un_dossier_autorise_peut_etre_retenu() {
    let bench = Bench::new();
    // Un fichier d’autorisation ne suffit pas sous un dossier que root ne protège pas.
    let forged = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("pxe-tools-stockage-{}", crate::random_hex::<16>().unwrap()));
    std::fs::create_dir(&forged).unwrap();
    std::fs::write(forged.join(".pxe-iso-storage-v1"), "pxe-iso-storage-v1\n").unwrap();
    let forged_path = forged.to_str().unwrap().to_owned();

    let long = format!("/srv/{}", "a".repeat(1024));
    for directory in [
        "/", "/etc", "/proc/self/root", "srv/isos", "../etc", "/srv/../etc", "/srv\u{0}", "/srv\n/isos",
        "/srv/pxe-absent-fictif", long.as_str(), forged_path.as_str(),
    ] {
        let reply = save(&bench, directory).await;
        assert_error(&reply, 422, "storage_refused");
        assert_eq!(chosen(&bench), "", "{directory:?}");
    }
    for body in [r#"{}"#, r#"{"directory":1}"#, r#"{"directory":"","autre":""}"#, r#"[""]"#] {
        let reply = write(&bench, ROOT, "PUT", STORAGE, body).await;
        assert_error(&reply, 422, "invalid_request");
    }
    std::fs::remove_dir_all(forged).unwrap();
}

#[tokio::test]
async fn une_preparation_en_cours_bloque_le_changement() {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(&format!(
            "INSERT INTO settings(key,value) VALUES('iso_storage_path','/srv/ancien-fictif');
             INSERT INTO init_jobs(job_type,status) VALUES('{}','pending');",
            crate::media::JOB
        ))
        .unwrap();
    let storage = get(&bench, ROOT, STORAGE).await;
    assert_eq!(storage["inbox"], "/srv/ancien-fictif/inbox");
    assert_eq!(storage["isos"], "/srv/ancien-fictif/pxe-netboot-iso");

    assert_error(&save(&bench, "").await, 409, "storage_refused");
    assert_eq!(chosen(&bench), "/srv/ancien-fictif");

    bench.database.open().execute("UPDATE init_jobs SET status='success'", []).unwrap();
    let reply = save(&bench, "  ").await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(chosen(&bench), "");
}

#[tokio::test]
async fn un_dossier_n_est_demande_que_sous_un_emplacement_de_stockage() {
    let bench = Bench::new();
    let long = "a".repeat(129);
    for name in [
        "", ".", "..", ".cache", "a/b", "../etc", "a\\b", " isos", "isos ", "a\u{0}b", "a\nb",
        long.as_str(),
    ] {
        assert_error(&create(&bench, "/srv", name).await, 422, "folder_refused");
    }
    for parent in [
        "/", "/etc", "/var/tmp", "srv", "/srv/http", "/srv/tftp/pxelinux.cfg", "/srv/../etc",
        "/mnt/../../etc", "/srv/pxe-absent-fictif", "/srv\n",
    ] {
        assert_error(&create(&bench, parent, "isos").await, 422, "folder_refused");
    }
    for body in [r#"{}"#, r#"{"parent":"/srv"}"#, r#"{"parent":"/srv","name":"isos","mode":"777"}"#] {
        let reply = write(&bench, ROOT, "POST", FOLDERS, body).await;
        assert_error(&reply, 422, "invalid_request");
    }
    assert_eq!(count(&bench, "SELECT COUNT(*) FROM init_jobs"), 0);

    // Le service de traitement crée le dossier : l’API ne fait que le demander, une seule fois.
    let first = create(&bench, "/srv", "isos-fictives").await;
    assert_eq!(first.status, 202, "{}", first.body);
    let second = create(&bench, "/srv", "isos-fictives").await;
    let first: Value = serde_json::from_str(&first.body).unwrap();
    let second: Value = serde_json::from_str(&second.body).unwrap();
    assert_same_keys(&first, include_str!("../../../../../console/contract/storage-creation.json"));
    assert_eq!(first["path"], "/srv/isos-fictives");
    assert_eq!(first, second);
    assert_eq!(count(&bench, "SELECT COUNT(*) FROM init_jobs"), 1);
}
