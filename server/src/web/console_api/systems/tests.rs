// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::{
    assert_error, assert_same_keys, get, Bench, ATELIER, JSON, ORIGIN, ROOT,
};
use crate::web::testing::{debian_media, RoutingReply};

fn bench() -> Bench {
    debian_media();
    let bench = Bench::new();
    let db = bench.database.open();
    db.execute_batch(
        "INSERT INTO os_images(id,distro,version,version_full,arch,status,enabled,extract_method)
           VALUES(1,'debian','13.7.0','13.7.0','amd64','downloaded',1,'direct'),
                 (2,'ubuntu','24.04.1','24.04.1','amd64','downloading',1,'iso_extract'),
                 (3,'ubuntu','22.04.5','22.04.5','amd64','failed',1,'iso_extract'),
                 (4,'fedora','41','41','amd64','failed',0,'direct');
         INSERT INTO presets(id,name,distro,version_full,admin_user_login)
           VALUES(3,'Serveur','ubuntu','22.04.5','exploitant');
         INSERT INTO catalog_entries(id,distro,version_full,major,arch)
           VALUES(1,'debian','13.99',13,'amd64');
         INSERT OR REPLACE INTO settings(key,value) VALUES('pxe_enabled','on');",
    )
    .unwrap();
    db.execute(
        "INSERT INTO init_jobs(id,job_type,status) VALUES(5,?1,'running'),(6,?2,'pending')",
        [crate::alpine::JOB, crate::media::JOB],
    )
    .unwrap();
    proxmox(&bench);
    bench
}

const PROXMOX: &str = "/admin/api/media/proxmox/9.2-1/amd64";

fn proxmox(bench: &Bench) -> std::path::PathBuf {
    let folder = bench.fixture.0.join("netboot/proxmox/9.2-1/amd64");
    std::fs::create_dir_all(&folder).unwrap();
    for name in ["linux", "initrd.gz", "source.iso", ".managed-answer"] {
        std::fs::write(folder.join(name), b"x").unwrap();
    }
    folder
}

fn queued(bench: &Bench) -> i64 {
    bench
        .database
        .open()
        .query_row("SELECT COUNT(*) FROM init_jobs WHERE job_type GLOB 'image:delete:*/*'", [], |row| row.get(0))
        .unwrap()
}

#[tokio::test]
async fn un_media_importe_se_retire_une_seule_fois() {
    let bench = bench();
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    assert_eq!(list["media"][0]["title"], "Proxmox VE 9.2-1");
    assert_eq!(list["media"][0]["size_bytes"], 4);
    assert_eq!(list["media"][0]["delete"]["allowed"], true);
    let read_only = get(&bench, ATELIER, "/admin/api/systems").await;
    assert!(read_only["media"][0]["delete"].is_null());
    let refused = send(&bench, ATELIER, "DELETE", PROXMOX, "{}").await;
    assert_error(&refused, 403, "forbidden");

    let first = send(&bench, ROOT, "DELETE", PROXMOX, "{}").await;
    assert_eq!(first.status, 202, "{}", first.body);
    let second = send(&bench, ROOT, "DELETE", PROXMOX, "{}").await;
    assert_eq!(second.body, first.body);
    assert_eq!(queued(&bench), 1);
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    assert_eq!(list["media"][0]["state"], "deleting");
    // Il ne se propose déjà plus à l’installation.
    let db = bench.database.open();
    let offered = crate::web::linux_boot::available(
        &db, &bench.fixture.0, &crate::web::linux_boot::RhelRepositories::default(), "amd64", "127.0.0.1",
    )
    .unwrap();
    assert!(offered.is_empty());
}

#[tokio::test]
async fn une_adresse_de_media_ne_mene_nulle_part_ailleurs() {
    let bench = bench();
    for path in [
        "/admin/api/media/proxmox/../amd64",
        "/admin/api/media/proxmox/%2e%2e/amd64",
        "/admin/api/media/proxmox/9.2-1/..",
        "/admin/api/media/proxmox/9.2-9/amd64",
        "/admin/api/media/winpe/..",
        "/admin/api/media/rhel9/../../netboot",
    ] {
        let reply = send(&bench, ROOT, "DELETE", path, "{}").await;
        assert!(matches!(reply.status, 400 | 404), "{path} : {} {}", reply.status, reply.body);
    }
    let reply = send(&bench, ROOT, "PUT", PROXMOX, "{}").await;
    assert_error(&reply, 405, "method_not_allowed");
    assert_eq!(queued(&bench), 0);
}

#[tokio::test]
async fn un_media_utilise_ou_etranger_reste() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            r#"INSERT INTO presets(id,name,distro,variant,version_full,admin_user_login) VALUES(8,'Hyperviseur','proxmox','netboot','9.2-1','');
               INSERT INTO machines(id,mac,hostname,status,install_config_json) VALUES(9,'02:00:00:00:00:09','srv-demo','installing',
                 '{"linux_deployment":{"source":{"Proxmox":"9.2-1"},"arch":"amd64"}}');"#,
        )
        .unwrap();
    let used = send(&bench, ROOT, "DELETE", PROXMOX, "{}").await;
    assert_error(&used, 409, "media_in_use");
    assert!(used.body.contains("srv-demo"), "{}", used.body);
    let usages = get(&bench, ROOT, &format!("{PROXMOX}/usages")).await;
    assert_eq!(usages["models"][0]["name"], "Hyperviseur");
    assert_eq!(usages["devices"][0]["label"], "srv-demo");

    // Un modèle seul ne retient pas son média.
    bench.database.open().execute_batch("UPDATE machines SET status='installed' WHERE id=9;").unwrap();
    std::fs::remove_file(proxmox(&bench).join(".managed-answer")).unwrap();
    let foreign = send(&bench, ROOT, "DELETE", PROXMOX, "{}").await;
    assert_error(&foreign, 409, "media_not_managed");
    proxmox(&bench);
    assert!(get(&bench, ROOT, "/admin/api/presets/8").await["media"].is_null());
    let removed = send(&bench, ROOT, "DELETE", PROXMOX, "{}").await;
    assert_eq!(removed.status, 202, "{}", removed.body);
    // Le modèle reste, à compléter.
    let model = get(&bench, ROOT, "/admin/api/presets/8").await;
    assert_eq!(model["media"], serde_json::json!({"ready": false, "missing": []}));
}

#[tokio::test]
async fn un_dvd_retire_redevient_disponible_au_catalogue() {
    let bench = bench();
    let dvd = &crate::media::RHEL_DVDS[0];
    let db = bench.database.open();
    db.execute("INSERT INTO init_jobs(id,job_type,status) VALUES(20,?1,'success')", [crate::media::REDHAT_JOB]).unwrap();
    db.execute("INSERT INTO settings(key,value) VALUES('rhel_dvd_job_20',?1)", [dvd.sha256]).unwrap();
    let states = async || get(&bench, ROOT, "/admin/api/media/offers").await["redhat"][0]["state"].clone();
    assert_eq!(states().await, "failed");
    let job = format!("image:delete:rhel9/{}", dvd.sha256);
    db.execute("INSERT INTO init_jobs(id,job_type,status) VALUES(21,?1,'running')", [&job]).unwrap();
    assert_eq!(states().await, "deleting");
    db.execute("UPDATE init_jobs SET status='success' WHERE id=21", []).unwrap();
    assert_eq!(states().await, "available");
}

async fn send(bench: &Bench, user: &str, method: &str, path: &str, body: &str) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, path, &headers, body).await
}

#[tokio::test]
async fn liste_reunit_les_sources() {
    let bench = bench();
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    assert_same_keys(&list, include_str!("../../../../../console/contract/systems.json"));
    assert_eq!(list["active"], true);
    assert_eq!(list["images"].as_array().unwrap().len(), 4);
    assert_eq!(list["preparations"][0]["job"], "6");
    assert_eq!(list["preparations"][0]["followable"], false);

    // Un compte qui ne peut que consulter ne se voit proposer aucune action.
    let read_only = get(&bench, ATELIER, "/admin/api/systems").await;
    assert!(read_only["images"]
        .as_array()
        .unwrap()
        .iter()
        .all(|image| image["actions"].is_null()));
    let refused = send(&bench, ATELIER, "DELETE", "/admin/api/systems/4", "{}").await;
    assert_error(&refused, 403, "forbidden");
}

#[tokio::test]
async fn rhel_10_and_9_share_the_imported_media_addresses() {
    use crate::web::linux_boot::{self, RhelRepositories};

    let bench = bench();
    for (version, arch, digit) in [
        ("9.9", "amd64", "1"),
        ("10.3", "amd64", "2"),
        ("10.3", "arm64", "3"),
    ] {
        let key = format!("rhel9/{}", digit.repeat(64));
        let tree = bench.fixture.0.join("media").join(&key);
        for name in linux_boot::RHEL_DVD_FILES {
            let file = tree.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"fixture").unwrap();
        }
        std::fs::write(
            tree.join(".pxe-media.json"),
            format!(r#"{{"version":"{version}","arch":"{arch}"}}"#),
        )
        .unwrap();
        let list = get(&bench, ROOT, "/admin/api/systems").await;
        let medium = list["media"]
            .as_array()
            .unwrap()
            .iter()
            .find(|medium| medium["key"] == key)
            .expect("DVD RHEL dans la bibliothèque");
        assert_eq!(
            medium["title"],
            format!("Red Hat Enterprise Linux {version}")
        );
        assert_eq!(medium["arch"], arch);
        assert_eq!(medium["state"], "ready");
    }
    let incomplete = bench.fixture.0.join("media/rhel9").join("3".repeat(64));
    std::fs::remove_file(incomplete.join("images/install.img")).unwrap();
    let offered = linux_boot::available(
        &bench.database.open(),
        &bench.fixture.0,
        &RhelRepositories::default(),
        "arm64",
        "127.0.0.1",
    )
    .unwrap();
    assert!(offered.is_empty());
}

#[tokio::test]
async fn un_transfert_muet_ne_se_relance_pas_en_lecture_seule() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch("UPDATE os_images SET updated_at=datetime('now','-10 minutes') WHERE id=2;")
        .unwrap();
    let list = get(&bench, ATELIER, "/admin/api/systems").await;
    let stalled = list["images"].as_array().unwrap().iter().find(|image| image["id"] == "2").unwrap();
    assert_eq!(stalled["state"], "stalled");
    assert!(stalled["actions"].is_null());
    let refused = send(&bench, ATELIER, "POST", "/admin/api/systems/2/download", "{}").await;
    assert_error(&refused, 403, "forbidden");
}

#[tokio::test]
async fn suppression_refusee_dit_pourquoi() {
    let bench = bench();
    let rescue = send(&bench, ROOT, "DELETE", "/admin/api/systems/1", "{}").await;
    assert_error(&rescue, 409, "last_rescue");
    let transfer = send(&bench, ROOT, "DELETE", "/admin/api/systems/2", "{}").await;
    assert_error(&transfer, 409, "image_transferring");
    let required = send(&bench, ROOT, "DELETE", "/admin/api/systems/3", "{}").await;
    assert_error(&required, 409, "required_by_models");
    let usages = get(&bench, ROOT, "/admin/api/systems/3/usages").await;
    assert_eq!(usages["models"][0]["name"], "Serveur");

    let removed = send(&bench, ROOT, "DELETE", "/admin/api/systems/4", "{}").await;
    assert_eq!(removed.status, 202, "{}", removed.body);
    let unknown = send(&bench, ROOT, "DELETE", "/admin/api/systems/99", "{}").await;
    assert_error(&unknown, 404, "not_found");
}

#[tokio::test]
async fn un_transfert_muet_se_signale_et_se_relance() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch("UPDATE os_images SET updated_at=datetime('now','-10 minutes'),progress_percent=42 WHERE id=2;")
        .unwrap();
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    let stalled = list["images"].as_array().unwrap().iter().find(|image| image["id"] == "2").unwrap();
    assert_eq!(stalled["state"], "stalled");
    assert_eq!(stalled["progress"], 42);
    assert!(stalled["error"].as_str().unwrap().starts_with("Aucune progression"));
    assert_eq!(stalled["actions"]["download"]["allowed"], true);
    assert_eq!(stalled["actions"]["enable"]["allowed"], false);
    assert_eq!(stalled["actions"]["delete"]["allowed"], false);
    assert_eq!(list["active"], true);

    let relaunched = send(&bench, ROOT, "POST", "/admin/api/systems/2/download", "{}").await;
    assert_eq!(relaunched.status, 200, "{}", relaunched.body);
    let status: String = bench
        .database
        .open()
        .query_row("SELECT status FROM os_images WHERE id=2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(status, "pending");
}

#[tokio::test]
async fn seuls_les_telechargements_avant_la_finalisation_peuvent_etre_annules() {
    let bench = bench();
    let db = bench.database.open();
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    let can_cancel = |list: &serde_json::Value| {
        list["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|image| image["id"] == "2")
            .unwrap()["can_cancel_download"]
            .as_bool()
            .unwrap()
    };
    assert!(can_cancel(&list));
    assert!(!can_cancel(
        &get(&bench, ATELIER, "/admin/api/systems").await
    ));
    let cancel = "/admin/api/systems/2/download/cancel";
    let confirmed = r#"{"confirmed":true}"#;
    assert_error(
        &send(&bench, ATELIER, "POST", cancel, confirmed).await,
        403,
        "forbidden",
    );
    assert_error(
        &send(&bench, ROOT, "POST", cancel, "{}").await,
        422,
        "confirmation_required",
    );
    assert_error(
        &send(&bench, ROOT, "POST", cancel, r#"{"confirmed":false}"#).await,
        422,
        "confirmation_required",
    );

    db.execute("UPDATE os_images SET status='finalizing' WHERE id=2", [])
        .unwrap();
    assert!(!can_cancel(&get(&bench, ROOT, "/admin/api/systems").await));
    assert_error(
        &send(&bench, ROOT, "POST", cancel, confirmed).await,
        409,
        "download_finalizing",
    );
    assert_error(
        &send(
            &bench,
            ROOT,
            "POST",
            "/admin/api/systems/1/download/cancel",
            confirmed,
        )
        .await,
        409,
        "no_download_to_cancel",
    );
    let status = |id| {
        db.query_row("SELECT status FROM os_images WHERE id=?1", [id], |row| {
            row.get::<_, String>(0)
        })
        .unwrap()
    };
    assert_eq!(status(1), "downloaded");
    assert_eq!(status(2), "finalizing");

    db.execute("UPDATE os_images SET status='downloading' WHERE id=2", [])
        .unwrap();
    assert_eq!(
        send(&bench, ROOT, "POST", cancel, confirmed).await.status,
        202
    );
    assert_eq!(status(2), "cancelling");
    assert_eq!(
        send(&bench, ROOT, "POST", cancel, confirmed).await.status,
        202
    );
    assert_error(
        &send(&bench, ROOT, "DELETE", "/admin/api/systems/2", "{}").await,
        409,
        "image_transferring",
    );
    assert_error(
        &send(&bench, ROOT, "POST", "/admin/api/systems/2/download", "{}").await,
        409,
        "image_transferring",
    );

    db.execute("UPDATE os_images SET status='pending' WHERE id=3", [])
        .unwrap();
    assert_eq!(
        send(
            &bench,
            ROOT,
            "POST",
            "/admin/api/systems/3/download/cancel",
            confirmed
        )
        .await
        .status,
        202
    );
    assert_eq!(status(3), "cancelled");
}

#[tokio::test]
async fn oracle_figure_au_catalogue_et_se_telecharge_par_la_selection_commune() {
    let bench = bench();
    let db = bench.database.open();
    for (id, version, arch, major) in [
        (31, "9.9", "amd64", 9),
        (32, "9.9", "arm64", 9),
        (33, "10.3", "amd64", 10),
        (34, "10.3", "arm64", 10),
    ] {
        let iso = crate::catalog::oracle::media(version, arch).unwrap().dvd;
        db.execute(
            "INSERT INTO catalog_entries(id,distro,version_full,major,arch,extract_method,iso_url)
             VALUES(?1,'oracle',?2,?3,?4,'iso_extract',?5)",
            rusqlite::params![id, version, major, arch, iso],
        )
        .unwrap();
    }
    let catalog = get(&bench, ROOT, "/admin/api/catalog").await;
    assert_eq!(
        catalog["rhel_import"],
        serde_json::json!({"versions": ["9", "10"], "arches": ["amd64", "arm64"]}),
    );
    let oracle = catalog["families"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "oracle")
        .unwrap();
    assert_eq!(oracle["title"], "Oracle Linux");
    let series = oracle["series"].as_array().unwrap();
    assert_eq!(series.len(), 2);
    for (index, version) in ["10.3", "9.9"].iter().enumerate() {
        let release = &series[index]["versions"][0];
        assert_eq!(release["version"], *version);
        assert!(release["cells"]
            .as_array()
            .unwrap()
            .iter()
            .all(|cell| cell["state"] == "available"));
    }
    let selected = send(
        &bench,
        ROOT,
        "POST",
        "/admin/api/catalog/selection",
        r#"{"images":["31","32","33","34"]}"#,
    )
    .await;
    assert_eq!(selected.status, 202, "{}", selected.body);
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    let oracle: Vec<_> = list["images"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|image| image["distro"] == "oracle")
        .collect();
    assert_eq!(oracle.len(), 4);
    assert!(oracle.iter().all(|image| image["state"] == "pending"
        && image["title"]
            .as_str()
            .unwrap()
            .starts_with("Oracle Linux ")));
}

#[tokio::test]
async fn xcp_ng_catalog_and_selection_only_offer_8_3_amd64() {
    let bench = bench();
    let db = bench.database.open();
    for (id, version, major, arch) in [
        (31, "8.3", 8, "amd64"),
        (32, "8.3", 8, "arm64"),
        (33, "9.0", 9, "amd64"),
    ] {
        db.execute(
            "INSERT INTO catalog_entries(id,distro,version_full,major,arch,extract_method,iso_url)
             VALUES(?1,'xcp-ng',?2,?3,?4,'iso_extract',?5)",
            rusqlite::params![id, version, major, arch, crate::catalog::xcp_ng::ISO],
        )
        .unwrap();
    }
    let catalog = get(&bench, ROOT, "/admin/api/catalog").await;
    let family = catalog["families"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "xcp-ng")
        .unwrap();
    assert_eq!(family["title"], "XCP-ng");
    let series = family["series"].as_array().unwrap();
    assert_eq!(series.len(), 1);
    let version = &series[0]["versions"][0];
    assert_eq!(version["version"], "8.3");
    assert_eq!(version["cells"][0]["state"], "available");
    assert!(version["cells"][1].is_null());
    let selected = send(
        &bench,
        ROOT,
        "POST",
        "/admin/api/catalog/selection",
        r#"{"images":["31"]}"#,
    )
    .await;
    assert_eq!(selected.status, 202, "{}", selected.body);
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    let image = list["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["distro"] == "xcp-ng")
        .unwrap();
    assert_eq!(image["title"], "XCP-ng 8.3");
    assert_eq!(image["state"], "pending");
}

#[tokio::test]
async fn suse_leap_se_telecharge_et_sles_demande_le_media_full_et_son_empreinte() {
    let bench = bench();
    let db = bench.database.open();
    for (id, arch) in [(31, "amd64"), (32, "arm64")] {
        db.execute(
            "INSERT INTO catalog_entries(id,distro,version_full,major,arch,extract_method,iso_url)
             VALUES(?1,'opensuse','16.1',16,?2,'iso_extract','https://download.opensuse.org/leap.iso')",
            rusqlite::params![id, arch],
        ).unwrap();
    }
    let catalog = get(&bench, ROOT, "/admin/api/catalog").await;
    assert_eq!(
        catalog["sles_import"],
        serde_json::json!({"versions": ["16.0"], "arches": ["amd64", "arm64"]}),
    );
    let leap = catalog["families"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "opensuse")
        .unwrap();
    assert_eq!(leap["title"], "openSUSE Leap");
    let cells = leap["series"][0]["versions"][0]["cells"]
        .as_array()
        .unwrap();
    assert_eq!(cells.len(), 2);
    assert!(cells.iter().all(|cell| cell["state"] == "available"));
    let selected = send(
        &bench,
        ROOT,
        "POST",
        "/admin/api/catalog/selection",
        r#"{"images":["31","32"]}"#,
    )
    .await;
    assert_eq!(selected.status, 202, "{}", selected.body);

    let sha256 = "a".repeat(64);
    for (source, digest, confirmed, status) in [
        ("sles-full.iso", "", true, 422),
        ("sles-full.iso", sha256.as_str(), false, 422),
        ("https://example.test/sles.iso", sha256.as_str(), true, 422),
        ("sles-full.iso", sha256.as_str(), true, 202),
    ] {
        let body = serde_json::json!({"kind":"sles", "source":source, "sha256":digest, "confirmed":confirmed});
        let reply = send(&bench, ROOT, "POST", "/admin/api/media", &body.to_string()).await;
        assert_eq!(reply.status, status, "{}", reply.body);
    }
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    assert_eq!(
        list["preparations"][0]["title"],
        "Média SUSE Linux Enterprise Server"
    );
    let images = list["images"].as_array().unwrap();
    assert_eq!(
        images
            .iter()
            .filter(|image| image["distro"] == "opensuse" && image["state"] == "pending")
            .count(),
        2
    );

    let folder = bench.fixture.0.join("media/sles").join(&sha256);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".pxe-media.json"), r#"{"arch":"arm64"}"#).unwrap();
    for file in ["linux", "initrd.gz", "source.iso"] {
        std::fs::write(folder.join(file), b"x").unwrap();
    }
    let job = list["preparations"][0]["job"].as_str().unwrap();
    db.execute("UPDATE init_jobs SET status='success' WHERE id=?1", [job])
        .unwrap();
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    let key = format!("sles/{sha256}");
    let sles = list["media"]
        .as_array()
        .unwrap()
        .iter()
        .find(|medium| medium["key"] == key)
        .unwrap();
    assert_eq!(sles["family"], "sles");
    assert_eq!(sles["arch"], "arm64");
    assert_eq!(sles["state"], "ready");
    let reply = send(
        &bench,
        ROOT,
        "DELETE",
        &format!("/admin/api/media/{key}"),
        "{}",
    )
    .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
}

#[tokio::test]
async fn proxmox_backup_a_son_catalogue_et_son_media() {
    let bench = bench();
    let db = bench.database.open();
    let cache = serde_json::json!({"checked": true, "unavailable": false, "images": [
        {"version": "9.3-1", "arch": "amd64", "sha256": "a".repeat(64)},
        {"product": "backup", "version": "4.2-1", "arch": "amd64", "sha256": "b".repeat(64)}
    ]});
    db.execute(
        "INSERT INTO settings(key,value) VALUES('proxmox_iso_catalog',?1)",
        [cache.to_string()],
    )
    .unwrap();
    let catalog = get(&bench, ROOT, "/admin/api/catalog").await;
    let families = catalog["families"].as_array().unwrap();
    let backup = families
        .iter()
        .find(|f| f["code"] == "proxmox-backup")
        .unwrap();
    let ve = families.iter().find(|f| f["code"] == "proxmox").unwrap();
    assert_eq!(backup["title"], "Proxmox Backup Server");
    let cells = &backup["series"][0]["versions"][0]["cells"];
    assert_eq!(cells[0]["value"], "proxmox-backup:4.2-1/amd64");
    assert!(cells[1].is_null());
    assert_eq!(ve["series"][0]["versions"][0]["version"], "9.3-1");

    let configuration = format!("192.0.2.1:8443:{}", "a".repeat(64));
    for (choice, status) in [
        ("proxmox:4.2-1/amd64", 409),
        ("proxmox-backup:4.2-1/arm64", 409),
        ("proxmox-backup:4.2-1/amd64", 202),
    ] {
        let reply =
            super::select(&bench.database.0, &[choice.into()], Some(&configuration)).unwrap();
        assert_eq!(reply.status(), status, "{choice}");
    }
    let request: String = db
        .query_row(
            "SELECT value FROM settings WHERE key GLOB 'media_import_request_*'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let request: crate::media::Import = serde_json::from_str(&request).unwrap();
    assert!(request.valid());
    assert_eq!(request.kind, "proxmox-backup");
    assert_eq!(request.sha256, "b".repeat(64));
    assert_eq!(request.proxmox_version.as_deref(), Some("4.2-1"));

    let pbs = bench.fixture.0.join("netboot/proxmox-backup/4.2-1/amd64");
    std::fs::create_dir_all(&pbs).unwrap();
    for name in ["linux", "initrd.gz", "source.iso", ".managed-answer"] {
        std::fs::write(pbs.join(name), b"x").unwrap();
    }
    let list = get(&bench, ROOT, "/admin/api/systems").await;
    let media = list["media"].as_array().unwrap();
    let pbs = media
        .iter()
        .find(|m| m["family"] == "proxmox-backup")
        .unwrap();
    assert_eq!(pbs["key"], "proxmox-backup/4.2-1/amd64");
    assert_eq!(pbs["title"], "Proxmox Backup Server 4.2-1");
    assert_eq!(pbs["state"], "ready");
    assert_eq!(pbs["delete"]["allowed"], false);
}

#[tokio::test]
async fn le_catalogue_se_lit_et_se_choisit() {
    let bench = bench();
    let catalog = get(&bench, ROOT, "/admin/api/catalog").await;
    assert_same_keys(&catalog, include_str!("../../../../../console/contract/catalog.json"));

    let empty = send(&bench, ROOT, "POST", "/admin/api/catalog/selection", r#"{"images":[]}"#).await;
    assert_error(&empty, 422, "invalid_selection");
    let unknown =
        send(&bench, ROOT, "POST", "/admin/api/catalog/selection", r#"{"images":["1","99"]}"#).await;
    assert_error(&unknown, 422, "image_unavailable");
    let queued = |bench: &Bench| -> i64 {
        bench
            .database
            .open()
            .query_row("SELECT COUNT(*) FROM os_images WHERE version_full='13.99'", [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    // Une sélection refusée ne laisse rien derrière elle.
    assert_eq!(queued(&bench), 0);
    let chosen =
        send(&bench, ROOT, "POST", "/admin/api/catalog/selection", r#"{"images":["1"]}"#).await;
    assert_eq!(chosen.status, 202, "{}", chosen.body);
    assert_eq!(queued(&bench), 1);

    let interval = send(
        &bench,
        ROOT,
        "PUT",
        "/admin/api/catalog/auto",
        r#"{"enabled":true,"interval_hours":5}"#,
    )
    .await;
    assert_error(&interval, 422, "invalid_interval");
    let media = send(
        &bench,
        ROOT,
        "POST",
        "/admin/api/media",
        r#"{"kind":"winpe","source":"../secret"}"#,
    )
    .await;
    assert_error(&media, 422, "invalid_media");
    // Une empreinte RHEL saisie ne fait signer un DVD que si la personne l’a confirmée.
    let dvd = |confirmed: bool| {
        format!(
            r#"{{"kind":"rhel9","source":"rhel.iso","sha256":"{}","confirmed":{confirmed}}}"#,
            "a".repeat(64)
        )
    };
    let unconfirmed = send(&bench, ROOT, "POST", "/admin/api/media", &dvd(false)).await;
    assert_error(&unconfirmed, 422, "invalid_media");
    let confirmed = send(&bench, ROOT, "POST", "/admin/api/media", &dvd(true)).await;
    assert_eq!(confirmed.status, 202, "{}", confirmed.body);
}

#[tokio::test]
async fn les_telechargements_chez_l_editeur_suivent_les_refus_des_pages() {
    crate::web::testing::master_key();
    let bench = bench();
    let offers = get(&bench, ROOT, "/admin/api/media/offers").await;
    assert_same_keys(&offers, include_str!("../../../../../console/contract/media-offers.json"));
    assert_eq!(offers["redhat"].as_array().unwrap().len(), 4);
    let refused = bench.send("GET", "/admin/api/media/offers", &bench.cookie(ATELIER), "").await;
    assert_error(&refused, 403, "forbidden");

    let count = |sql: &str| -> i64 {
        bench.database.open().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let before = count("SELECT COUNT(*) FROM init_jobs");
    for (path, body) in [
        ("/admin/api/media/rhel", r#"{"images":[],"token":"jeton-fictif"}"#),
        ("/admin/api/media/rhel", r#"{"images":["9.9-ppc64"],"token":"jeton-fictif"}"#),
        ("/admin/api/media/rhel", r#"{"images":["9.9-amd64","9.9-amd64"],"token":"jeton-fictif"}"#),
        ("/admin/api/media/rhel", r#"{"images":["9.9-amd64"],"token":""}"#),
        ("/admin/api/media/rhel", r#"{"images":["9.9-amd64"],"token":"jeton avec espaces"}"#),
        ("/admin/api/media/windows-evaluation", r#"{"versions":[],"language":"fr-fr"}"#),
        ("/admin/api/media/windows-evaluation", r#"{"versions":["1999"],"language":"fr-fr"}"#),
        ("/admin/api/media/windows-evaluation", r#"{"versions":["2025"],"language":"xx-xx"}"#),
        ("/admin/api/media/windows-evaluation", r#"{"versions":["2025","2025"],"language":"fr-fr"}"#),
    ] {
        let reply = send(&bench, ROOT, "POST", path, body).await;
        assert_error(&reply, 422, "invalid_media");
    }
    for (path, body) in [
        ("/admin/api/media/rhel", r#"{"images":["9.9-amd64"]}"#),
        ("/admin/api/media/rhel", r#"{"images":["9.9-amd64"],"token":"t","source":"x.iso"}"#),
        ("/admin/api/media/windows-evaluation", r#"{"versions":"2025","language":"fr-fr"}"#),
    ] {
        let reply = send(&bench, ROOT, "POST", path, body).await;
        assert_error(&reply, 422, "invalid_request");
    }
    let refused = send(&bench, ATELIER, "POST", "/admin/api/media/rhel", "{}").await;
    assert_error(&refused, 403, "forbidden");
    assert_eq!(count("SELECT COUNT(*) FROM init_jobs"), before);

    let body = r#"{"images":["9.9-amd64","9.9-arm64"],"token":"jeton-fictif"}"#;
    for _ in 0..2 {
        let reply = send(&bench, ROOT, "POST", "/admin/api/media/rhel", body).await;
        assert_eq!(reply.status, 202, "{}", reply.body);
    }
    let body = r#"{"versions":["2025"],"language":"fr-fr"}"#;
    for _ in 0..2 {
        let reply = send(&bench, ROOT, "POST", "/admin/api/media/windows-evaluation", body).await;
        assert_eq!(reply.status, 202, "{}", reply.body);
    }
    // Deux DVD et une évaluation, sans doublon, et jamais le jeton en clair.
    assert_eq!(count("SELECT COUNT(*) FROM init_jobs"), before + 3);
    assert_eq!(count("SELECT COUNT(*) FROM settings WHERE value LIKE '%jeton-fictif%'"), 0);
}
