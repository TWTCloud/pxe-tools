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

    let refused = with(debian(), "opt_directory", json!("debian"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/debian", &refused).await;
    assert_error(&reply, 422, "invalid_request");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], "opt_directory");

    let refused = with(debian(), "opt_zone", json!("invalide"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/debian", &refused).await;
    assert_eq!(reply.status, 422, "{}", reply.body);
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error, json!({"error": "invalid_request", "message": "Fuseau horaire IANA invalide"}));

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
    let image = options["linux"]["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|image| image["id"] == "proxmox-backup-4.2-1")
        .unwrap();
    assert_eq!(image["family"], "proxmox-backup");
    assert_eq!(image["version"], "4.2-1");
    assert!(image["applications_unavailable"].is_string());
    body["disk"] = json!("/dev/sda:DEMO-01");
    let ansible = with(body.clone(), "ansible_role", json!("site"));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/linux", &ansible).await;
    assert_error(&reply, 422, "invalid_request");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap()["field"],
        "ansible_role"
    );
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
async fn la_programmation_filtre_les_applications_pour_toutes_les_familles() {
    use crate::catalog::{oracle, suse, xcp_ng};

    let bench = bench();
    let db = bench.database.open();
    db.execute_batch(
        r#"UPDATE machines SET inventory_json=json_set(inventory_json,
              '$.boot_mac','02:00:00:00:00:07','$.discovery_ip','192.0.2.50',
              '$.inventory',json('{"boot_mode":"UEFI"}'));
           INSERT INTO settings(key,value) VALUES ('ansible_enabled','on'),
             ('ansible_ssh_pubkey','ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif');"#,
    )
    .unwrap();
    let root = bench.http_root();
    let write = |folder: &std::path::Path, files: &[&str]| {
        for name in files {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
    };
    let digest = "a".repeat(64);
    for (family, version, method) in [
        ("ubuntu", "26.04", "iso_extract"),
        ("fedora", "45", "direct"),
        ("almalinux", "9", "direct"),
        ("rocky", "9", "direct"),
        ("centos", "10", "direct"),
        ("oracle", "10.3", "iso_extract"),
        ("opensuse", suse::LEAP, "iso_extract"),
        (xcp_ng::FAMILY, xcp_ng::VERSION, "iso_extract"),
    ] {
        db.execute(
            "INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
             VALUES(?1,?2,?2,'amd64',?3,1,'downloaded')",
            [family, version, method],
        )
        .unwrap();
        let folder = root.join(format!("netboot/{family}/{version}/amd64"));
        match family {
            "oracle" => write(
                &folder.join(oracle::TREE),
                &[
                    "linux",
                    "initrd.gz",
                    "boot/.treeinfo",
                    "boot/images/install.img",
                    "repo/.treeinfo",
                    "repo/BaseOS/repodata/repomd.xml",
                    "repo/AppStream/repodata/repomd.xml",
                ],
            ),
            "xcp-ng" => write(&folder.join(xcp_ng::TREE), xcp_ng::FILES),
            "opensuse" | "ubuntu" => write(&folder, suse::FILES),
            _ => {
                write(&folder, &["linux", "initrd.gz"]);
                let repo = crate::catalog::rpm_repository(family, version, "amd64").unwrap();
                let marker = format!("{repo}\n{digest}  images/pxeboot/vmlinuz\n{digest}  images/pxeboot/initrd.img\n");
                std::fs::write(folder.join(".rpm-verified"), marker).unwrap();
            }
        }
    }
    for (family, version) in [("proxmox", "9.2-1"), ("proxmox-backup", "4.2-1")] {
        write(
            &root.join(format!("netboot/{family}/{version}/amd64")),
            &["linux", "initrd.gz", "source.iso", ".managed-answer"],
        );
    }
    let sles = root.join("media/sles").join(&digest);
    write(&sles, suse::FILES);
    std::fs::write(sles.join(".pxe-media.json"), br#"{"arch":"amd64"}"#).unwrap();
    let rhel = root.join("media/rhel9").join(&digest);
    write(&rhel, crate::web::linux_boot::RHEL_DVD_FILES);
    std::fs::write(
        rhel.join(".pxe-media.json"),
        br#"{"arch":"amd64","version":"10.3"}"#,
    )
    .unwrap();
    let debian_root = std::path::PathBuf::from(std::env::var_os("PXE_HTTP_ROOT").unwrap());
    write(
        &debian_root.join("netboot/debian/12.9/amd64"),
        &["linux", "initrd.gz"],
    );
    db.execute_batch(
        "INSERT INTO os_images(id,distro,version,version_full,arch,codename,extract_method,status,enabled)
           VALUES(12,'debian','bookworm','12.9','amd64','bookworm','direct','downloaded',1);
         INSERT INTO presets(id,name,distro,codename,network_mode,partition_mode,root_login_mode,admin_user_login,admin_user_pwhash)
           VALUES(2,'Debian 12','debian','bookworm','dhcp','default','disabled','technique','$6$demo');",
    ).unwrap();

    let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
    for family in crate::deployment_model::SYSTEMS
        .iter()
        .map(|(family, _)| *family)
        .chain([xcp_ng::FAMILY, "debian-12"])
    {
        let linux = options["linux"]["images"].as_array().unwrap();
        let image = match family {
            "debian" | "debian-12" => {
                let id = if family == "debian" { "1" } else { "12" };
                options["debian"]["images"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|image| image["id"] == id)
                    .unwrap()
            }
            "windows" => &Value::Null,
            _ => linux
                .iter()
                .find(|image| image["family"] == family)
                .unwrap_or_else(|| panic!("image absente : {family}")),
        };
        let compatible = matches!(family, "debian" | "ubuntu" | "fedora");
        if family != "windows" {
            assert_eq!(
                image.get("applications_unavailable") == Some(&Value::Null),
                compatible,
                "{family}"
            );
        }
        let mut body = match family {
            "debian" => debian(),
            "debian-12" => with(with(debian(), "image", json!("12")), "preset", json!("2")),
            "windows" => json!({}),
            _ => json!({
                "system": family, "image": image["id"], "disk": "/dev/sda:DEMO-01",
                "hostname": "srv-demo", "confirm": true, "login": "technique",
                "password": "un-mot-de-passe-de-test", "password_confirm": "un-mot-de-passe-de-test",
            }),
        };
        if body.get("system").is_some() {
            assert_eq!(
                image["supports_ansible"],
                family == "ubuntu" || crate::deployment_model::kickstart(family),
                "{family}"
            );
            if let Some(message) = image["single_disk_unavailable"].as_str() {
                let inventory: String = db
                    .query_row("SELECT inventory_json FROM machines WHERE id=7", [], |row| row.get(0))
                    .unwrap();
                db.execute(
                    "UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',json(?1)) WHERE id=7",
                    [r#"[{"name":"sda","size_bytes":64000000000,"identity":{"kind":"single","value":"64000000000","status":"valid"}}]"#],
                )
                .unwrap();
                let request = with(body.clone(), "disk", json!("/dev/sda:64000000000"));
                let reply = call(&bench, ROOT, "POST", "/devices/7/install/linux", &request).await;
                assert_error(&reply, 409, "refused");
                let error: Value = serde_json::from_str(&reply.body).unwrap();
                assert_eq!(error["field"], "disk", "{family}: {error}");
                assert_eq!(error["message"], message, "{family}");
                db.execute("UPDATE machines SET inventory_json=?1 WHERE id=7", [inventory]).unwrap();
            } else {
                assert!(!matches!(family, "rhel" | "opensuse" | "sles" | "xcp-ng" | "proxmox" | "proxmox-backup"), "{family}");
            }
        }
        body["applications"] = json!([{
            "application": "docuseal", "facade": {"mode": "behind"},
            "settings": {"hostname": "signature.exemple.test", "admin_name": "Compte exemple",
                         "admin_email": "exemple@exemple.test", "company": "Société exemple"}
        }]);
        let route = match family {
            "debian" | "debian-12" => "/devices/7/install/debian",
            "windows" => "/devices/7/install/windows",
            _ => "/devices/7/install/linux",
        };
        if compatible {
            accepted(&bench, "POST", route, body, 201).await;
            installed(&bench);
            let applications = get(&bench, ROOT, "/admin/api/devices/7/applications").await;
            assert_eq!(
                applications["items"][0]["application"], "docuseal",
                "{family}"
            );
        } else {
            db.execute_batch(
                "CREATE TRIGGER no_install BEFORE INSERT ON actions BEGIN SELECT RAISE(ABORT,'unexpected write'); END;
                 CREATE TRIGGER no_update BEFORE UPDATE ON machines BEGIN SELECT RAISE(ABORT,'unexpected write'); END;
                 CREATE TRIGGER no_app BEFORE INSERT ON application_installs BEGIN SELECT RAISE(ABORT,'unexpected write'); END;",
            ).unwrap();
            let reply = call(&bench, ROOT, "POST", route, &body).await;
            assert_eq!(reply.status, 422, "{family}: {}", reply.body);
            let error: Value = serde_json::from_str(&reply.body).unwrap();
            assert_eq!(error["field"], "applications", "{family}: {error}");
            assert!(
                !error["message"].as_str().unwrap().trim().is_empty(),
                "{family}"
            );
            if family != "windows" {
                assert_eq!(
                    error["message"], image["applications_unavailable"],
                    "{family}"
                );
            }
            db.execute_batch(
                "DROP TRIGGER no_install; DROP TRIGGER no_update; DROP TRIGGER no_app;",
            )
            .unwrap();
        }
    }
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
async fn la_cle_ansible_manquante_bloque_l_application_jointe_a_debian() {
    let bench = bench();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO settings(key,value) VALUES ('ansible_enabled','on')
             ON CONFLICT(key) DO UPDATE SET value=excluded.value;",
        )
        .unwrap();
    let route = "/devices/7/install/debian";
    let body = with(
        debian(),
        "applications",
        json!([{
            "application":"docuseal", "facade":{"mode":"behind"},
            "settings":{"hostname":"signature.exemple.test","admin_name":"Compte exemple",
                        "admin_email":"exemple@exemple.test","company":"Société exemple"}
        }]),
    );
    let before = scheduled(&bench);
    let reply = call(&bench, ROOT, "POST", route, &body).await;
    assert_error(&reply, 422, "invalid_request");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], "applications");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("clé publique SSH"));
    assert!(action_types(&bench).is_empty());
    assert_eq!(scheduled(&bench), before);

    accepted(&bench, "POST", route, debian(), 201).await;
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

    let db = bench.database.open();
    db.execute_batch("INSERT INTO settings(key,value) VALUES ('ansible_enabled','on')
                      ON CONFLICT(key) DO UPDATE SET value=excluded.value;").unwrap();
    let confirmed = with(confirmed, "applications", json!([{
        "application":"docuseal", "facade":{"mode":"behind"},
        "settings":{"hostname":"signature.exemple.test","admin_name":"Compte exemple",
                    "admin_email":"exemple@exemple.test","company":"Société exemple"}
    }]));
    let reply = call(&bench, ROOT, "POST", "/devices/7/install/partition", &confirmed).await;
    assert_error(&reply, 422, "invalid_request");
    let error: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(error["field"], "applications");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("clé publique SSH"));
    assert!(action_types(&bench).is_empty());

    db.execute_batch(
        "INSERT INTO settings(key,value)
         VALUES ('ansible_ssh_pubkey','ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif')
         ON CONFLICT(key) DO UPDATE SET value=excluded.value;",
    )
    .unwrap();
    let done = accepted(&bench, "POST", "/devices/7/install/partition", confirmed, 201).await;
    assert_same_keys(&done, include_str!("../../../../../console/contract/device-operation.json"));
    assert_eq!(action_types(&bench), ["reinstall"]);
    let applications = get(&bench, ROOT, "/admin/api/devices/7/applications").await;
    assert_eq!(applications["items"][0]["application"], "docuseal");
    assert_eq!(applications["items"][0]["status"], "pending");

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

#[tokio::test]
async fn kickstart_review_lists_both_erased_disks_and_binds_their_identities() {
    let bench = manual_bench();
    let media = bench.fixture.0.join("media/rhel9").join("a".repeat(64));
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(
        media.join(".pxe-media.json"),
        r#"{"arch":"amd64","version":"9.6"}"#,
    )
    .unwrap();
    let db = bench.database.open();
    db.execute_batch(r#"UPDATE machines SET inventory_json=json_patch(inventory_json,
        '{"inventory":{"boot_mode":"UEFI"},"boot_mac":"02:00:00:00:00:07","discovery_ip":"192.0.2.50"}')
        WHERE id=7;"#).unwrap();
    let disks = ["/dev/sda", "/dev/sdb"]
        .iter()
        .enumerate()
        .map(|(i, path)| {
            json!({
                "path":path,"partitions":[
                    {"id":format!("esp{i}"),"fs":"efi","mount":"/boot/efi","size_mb":650},
                    {"id":format!("data{i}"),"fs":"raid-member","fill":true}
                ]
            })
        })
        .collect::<Vec<_>>();
    let recipe = json!({
        "target_disks":["/dev/sda","/dev/sdb"],
        "disks": disks,
        "raid_arrays":[{"name":"md0","level":1,"members":["data0","data1"]}]
    });
    let body = json!({
        "system":"rhel", "image":format!("rhel9-{}", "a".repeat(64)), "hostname":"srv-demo",
        "login":"exploitant", "preset":"", "partition_recipe":recipe.to_string()
    });
    let review_path = "/devices/7/partition-review";
    let schedule_path = "/devices/7/install/partition";
    let mut unsupported = recipe.clone();
    unsupported["disks"][0]["partitions"][1]["encrypted"] = json!(true);
    let refused = call(
        &bench,
        ROOT,
        "POST",
        review_path,
        &with(
            body.clone(),
            "partition_recipe",
            json!(unsupported.to_string()),
        ),
    )
    .await;
    assert_error(&refused, 422, "invalid_request");
    assert_eq!(
        serde_json::from_str::<Value>(&refused.body).unwrap()["field"],
        "partition_recipe"
    );
    let review = accepted(&bench, "POST", review_path, body.clone(), 200).await;
    assert_eq!(review["targets"][0]["path"], "/dev/sda");
    assert_eq!(review["targets"][1]["path"], "/dev/sdb");
    assert_eq!(review["bootloader"], "/dev/sda");
    assert_eq!(review["password_required"], true);
    assert_eq!(scheduled(&bench).0, "discovered");

    let mut confirmation = body;
    confirmation["review"] = review["fingerprint"].clone();
    confirmation["confirm"] = json!(true);
    confirmation["password"] = json!("phrase-de-demo");
    confirmation["password_confirm"] = json!("phrase-de-demo");

    db.execute_batch("UPDATE machines SET inventory_json=replace(inventory_json,'DEMO-02','DEMO-03') WHERE id=7;").unwrap();
    let refused = call(&bench, ROOT, "POST", schedule_path, &confirmation).await;
    assert_error(&refused, 409, "refused");
    assert_eq!(
        serde_json::from_str::<Value>(&refused.body).unwrap()["field"],
        "partition_recipe"
    );
    assert_eq!(scheduled(&bench).0, "discovered");
    db.execute_batch("UPDATE machines SET inventory_json=replace(inventory_json,'DEMO-03','DEMO-02') WHERE id=7;").unwrap();

    accepted(&bench, "POST", schedule_path, confirmation, 201).await;
    assert_eq!(scheduled(&bench), ("configured".to_owned(), None, 0));
    let stored = plan(&bench);
    assert_eq!(stored["linux_deployment"]["disk"], "/dev/sda");
    assert_eq!(
        stored["linux_deployment"]["storage"]["second"]["value"],
        "DEMO-02"
    );
    assert_eq!(stored["linux_deployment"]["storage"]["recipe"], recipe);
}

#[tokio::test]
async fn kickstart_fedora_combine_langue_cles_disque_partitions_et_application() {
    let bench = manual_bench();
    let db = bench.database.open();
    db.execute_batch(
        r#"UPDATE machines SET inventory_json=json_patch(inventory_json,
           '{"inventory":{"boot_mode":"UEFI"},"boot_mac":"02:00:00:00:00:07","discovery_ip":"192.0.2.50"}')
           WHERE id=7;
           INSERT INTO settings(key,value) VALUES ('ansible_enabled','on'),
             ('ansible_ssh_pubkey','ssh-ed25519 CCCC');"#,
    )
    .unwrap();
    let recipe = json!({
        "target_disks": ["/dev/sdb"],
        "disks": [{"path": "/dev/sdb", "partitions": [
            {"id":"efi", "fs":"efi", "mount":"/boot/efi", "size_mb":650},
            {"id":"boot", "fs":"xfs", "mount":"/boot", "size_mb":1000},
            {"id":"root", "fs":"xfs", "mount":"/", "fill":true}
        ]}]
    });
    let keys = "ssh-ed25519 AAAA\nssh-rsa BBBB";
    for version in ["43", "44", "45"] {
        db.execute(
            "INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
             VALUES('fedora',?1,?1,'amd64','direct',1,'downloaded')",
            [version],
        )
        .unwrap();
        let media = bench
            .http_root()
            .join(format!("netboot/fedora/{version}/amd64"));
        std::fs::create_dir_all(&media).unwrap();
        for file in ["linux", "initrd.gz"] {
            std::fs::write(media.join(file), b"x").unwrap();
        }
        let repo = crate::catalog::rpm_repository("fedora", version, "amd64").unwrap();
        let digest = "a".repeat(64);
        std::fs::write(
            media.join(".rpm-verified"),
            format!(
                "{repo}\n{digest}  images/pxeboot/vmlinuz\n{digest}  images/pxeboot/initrd.img\n"
            ),
        )
        .unwrap();

        let options = get(&bench, ROOT, "/admin/api/devices/7/install-options").await;
        let image_id = format!("fedora-{version}");
        let image = options["linux"]["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|image| image["id"] == image_id)
            .unwrap();
        assert_eq!(image.get("applications_unavailable"), Some(&Value::Null));
        assert_eq!(image["supports_ansible"], true);

        let mut body = json!({
            "system": "fedora", "image": image_id, "hostname": "srv-demo",
            "login": "exploitant", "locale": "fr_FR.UTF-8", "admin_user_pubkeys": keys,
            "partition_recipe": recipe.to_string(),
            "applications": [{
                "application": "docuseal", "facade": {"mode": "behind"},
                "settings": {"hostname": "signature.exemple.test", "admin_name": "Compte exemple",
                             "admin_email": "exemple@exemple.test", "company": "Société exemple"}
            }]
        });
        let review = accepted(
            &bench,
            "POST",
            "/devices/7/partition-review",
            body.clone(),
            200,
        )
        .await;
        assert_eq!(review["targets"].as_array().unwrap().len(), 1);
        assert_eq!(review["targets"][0]["path"], "/dev/sdb");
        assert_eq!(review["targets"][0]["serial"], "DEMO-02");
        body["review"] = review["fingerprint"].clone();
        body["confirm"] = json!(true);
        body["password"] = json!("phrase-de-demo");
        body["password_confirm"] = json!("phrase-de-demo");

        let operation = accepted(&bench, "POST", "/devices/7/install/partition", body, 201).await;
        let stored = plan(&bench);
        let linux = &stored["linux_deployment"];
        assert_eq!(linux["disk"], "/dev/sdb");
        assert_eq!(linux["storage"]["recipe"], recipe);
        assert_eq!(linux["admin_user_pubkeys"], keys);
        assert_eq!(linux["ansible"]["user"], "ansible");
        let answer = serde_json::from_value::<crate::linux_install::Plan>(linux.clone())
            .unwrap()
            .configuration(
                "02:00:00:00:00:07",
                &digest,
                "192.0.2.1".parse().unwrap(),
                80,
                version,
            )
            .unwrap();
        assert!(answer.contains("lang fr_FR.UTF-8\n"));
        assert!(answer.contains("sshkey --username=exploitant \"ssh-ed25519 AAAA\"\n"));
        assert!(answer.contains("sshkey --username=exploitant \"ssh-rsa BBBB\"\n"));
        assert!(answer.contains("%include /tmp/twt-deploy-storage.ks"));

        let (action, application, status): (i64, String, String) = db
            .query_row(
                "SELECT machine_action_id, application, status FROM application_installs
             WHERE machine_id=7 ORDER BY id DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(operation["action_id"], action.to_string());
        assert_eq!(application, "docuseal");
        assert_eq!(status, "pending");
        installed(&bench);
        db.execute("DELETE FROM application_installs WHERE machine_id=7", [])
            .unwrap();
    }
}
