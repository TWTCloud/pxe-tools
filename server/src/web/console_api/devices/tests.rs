// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{
    account, assert_error, assert_same_keys, get, submit, Bench, ATELIER, FORM, JSON, LIST, ORIGIN, ROOT,
};
use crate::web::{access::Permission, admin::DEVICE_STATES};
use rusqlite::params;
use serde_json::{json, Value};

const REPORT: &str = r#"{"inventory":{"vendor":"Atelier Démo"},"disks":[]}"#;

async fn device(bench: &Bench, user: &str, id: i64) -> Value {
    get(bench, user, &format!("{LIST}/{id}")).await
}

async fn post(bench: &Bench, user: &str, body: Value) -> crate::web::testing::RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send("POST", LIST, &headers, &body.to_string()).await
}

#[tokio::test]
async fn etat_affiche_par_statut() {
    let bench = Bench::new();
    let db = bench.database.open();
    let mut expected = Vec::new();
    for (index, (status, _)) in DEVICE_STATES.iter().chain(&[("ancien-statut", "")]).enumerate() {
        let fixed = match *status {
            "inventorying" => Some("inventaire"),
            "installing" => Some("installation"),
            "wiping" => Some("effacement"),
            "testing" => Some("diagnostic"),
            "failed" => Some("echec"),
            "configured" => Some("programmee"),
            "installed" | "provisioned" => Some("installe"),
            _ => None,
        };
        let surveyed = if *status == "unknown" { "aInventorier" } else { "pret" };
        for (variant, seen, booted, report, state) in [
            (0, false, false, None, "attendu"),
            (1, true, false, None, "aInventorier"),
            (2, false, true, None, "aInventorier"),
            (3, false, false, Some(REPORT), surveyed),
            // Un relevé illisible, ou sans matériel, ne compte pas.
            (4, true, false, Some("{"), "aInventorier"),
            (5, true, false, Some(r#"{"boot_mac":"02:00:00:00:00:01"}"#), "aInventorier"),
        ] {
            let id = (index * 10 + variant + 1) as i64;
            db.execute(
                "INSERT INTO machines(id,mac,status,last_seen_at,inventory_json)
                 VALUES(?1,?2,?3,CASE WHEN ?4 THEN CURRENT_TIMESTAMP END,?5)",
                params![id, format!("02:00:00:00:01:{id:02x}"), status, seen, report],
            )
            .unwrap();
            if booted {
                db.execute(
                    "INSERT INTO boot_sessions(machine_id,mac,default_menu,token) VALUES(?1,'','local',?1)",
                    [id],
                )
                .unwrap();
            }
            expected.push((id.to_string(), fixed.unwrap_or(state), *status));
        }
    }
    let list = get(&bench, ATELIER, &format!("{LIST}?per_page=100")).await;
    let devices = list["devices"].as_array().unwrap();
    assert_eq!(devices.len(), expected.len());
    for (id, state, status) in &expected {
        let listed = devices.iter().find(|device| device["id"] == **id).unwrap();
        assert_eq!(listed["display_state"], *state, "{status} {id}");
    }
    for (id, state, status) in expected.iter().step_by(5) {
        let sheet = device(&bench, ATELIER, id.parse().unwrap()).await;
        assert_eq!(sheet["display_state"], *state, "{status} {id}");
    }
    let count = |group: &[&str]| expected.iter().filter(|(_, state, _)| group.contains(state)).count();
    assert_eq!(
        list["counts"],
        json!({
            "all": expected.len(),
            "ready": count(&["pret"]),
            "attention": count(&["echec", "inconnu", "aInventorier", "programmee"]),
            "running": count(&["installation", "inventaire", "effacement", "diagnostic"]),
            "installed": count(&["installe"]),
            "failed": count(&["echec"]),
        })
    );
}

#[tokio::test]
async fn resultat_inconnu_apres_cloture() {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            r#"INSERT INTO machines(id,mac,status,install_config_json)
                 VALUES(1,'02:00:00:00:00:01','installing','{"distro":"debian","version_full":"13.7.0","_pending_action_id":5}');
               INSERT INTO actions(id,machine_id,type,status,token) VALUES(5,1,'install_only','running','jeton');
               INSERT INTO installations(machine_id,action_id,install_status) VALUES(1,5,'in_progress');"#,
        )
        .unwrap();
    let before = device(&bench, ROOT, 1).await;
    assert_eq!(before["display_state"], "installation");
    assert_eq!(before["last_operation"]["outcome"], "running");

    submit(&bench, "/actions/5/force-complete", "").await;
    let closed = device(&bench, ROOT, 1).await;
    assert_eq!(closed["display_state"], "inconnu");
    assert_eq!(closed["last_operation"]["outcome"], "closed");
    assert_eq!(
        closed["planned_system"],
        json!({"family": "debian", "version": "13.7.0", "installed_at": null})
    );
    let list = get(&bench, ROOT, &format!("{LIST}?state=inconnu&group=attention")).await;
    assert_eq!(list["devices"][0]["display_state"], "inconnu");
    assert_eq!(list["counts"]["running"], 0);

    submit(&bench, "/admin/inventaire/1/status", "status=installing").await;
    let corrected = device(&bench, ROOT, 1).await;
    assert_eq!(corrected["display_state"], "installation");
    // La clôture reste un fait de l’opération, même après la correction de l’état.
    assert_eq!(corrected["last_operation"]["outcome"], "closed");
}

#[tokio::test]
async fn recherche_par_numero() {
    let bench = Bench::new();
    let db = bench.database.open();
    for (id, mac, hostname, ip, serial) in [
        (7, "02:00:00:00:00:07", "bureau", "192.0.2.42", "A"),
        (8, "02:00:00:00:00:42", "cave", "192.0.2.8", "B"),
        (9, "02:00:00:00:00:09", "atelier", "192.0.2.9", "SN42X"),
        (10, "02:00:00:00:00:0a", "poste-42", "192.0.2.10", "C"),
        (42, "02:00:00:00:00:2a", "zinc", "192.0.2.11", "D"),
    ] {
        let report = json!({"discovery_ip": ip, "inventory": {"serial": serial}});
        db.execute(
            "INSERT INTO machines(id,mac,hostname,status,inventory_json) VALUES(?1,?2,?3,'discovered',?4)",
            params![id, mac, hostname, report.to_string()],
        )
        .unwrap();
    }
    for (query, expected) in [
        ("q=42&sort=name", &["42", "9", "7", "8", "10"][..]),
        ("q=42&sort=name&per_page=25", &["42", "9", "7", "8", "10"]),
        ("q=%2342", &["42"]),
        ("q=+%237+", &["7"]),
        ("q=%23999", &[]),
        ("q=%234&group=ready", &[]),
        ("q=%2342x", &[]),
        ("q=POSTE-42", &["10"]),
    ] {
        let list = get(&bench, ATELIER, &format!("{LIST}?{query}")).await;
        let ids: Vec<_> = list["devices"].as_array().unwrap().iter().map(|device| device["id"].as_str().unwrap()).collect();
        assert_eq!(ids, expected, "{query}");
        assert_eq!(list["total"], expected.len(), "{query}");
    }
    let sheet = device(&bench, ATELIER, 42).await;
    assert_eq!(sheet["number"], 42);
}

#[tokio::test]
async fn tri_par_derniere_apparition() {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO machines(id,mac,status,last_seen_at) VALUES
               (1,'02:00:00:00:00:01','discovered','2026-12-26 10:00:00'),
               (2,'02:00:00:00:00:02','discovered',NULL),
               (3,'02:00:00:00:00:03','discovered','2026-12-26 09:00:00'),
               (4,'02:00:00:00:00:04','discovered','2026-12-26 08:00:00');
             INSERT INTO boot_sessions(machine_id,mac,default_menu,token,served_at)
               VALUES(4,'','local','jeton','2026-12-26 11:00:00');",
        )
        .unwrap();
    let list = get(&bench, ATELIER, &format!("{LIST}?sort=seen")).await;
    let ids: Vec<_> = list["devices"].as_array().unwrap().iter().map(|device| device["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["4", "1", "3", "2"]);
}

#[tokio::test]
async fn liste_filtree_et_paginee() {
    let bench = Bench::new();
    let db = bench.database.open();
    for id in 1..=30 {
        let hostname = (id != 30).then(|| format!("poste-{id:02}"));
        let report = json!({
            "discovery_ip": format!("192.0.2.{id}"),
            "inventory": {
                "vendor": if id == 7 { "Démo_100%" } else { "Atelier" },
                "product": format!("Nœud {id}"),
                "serial": if id == 8 { json!(770_008) } else { json!(format!("DEMO-{id:04}")) },
            },
        });
        let status = match id {
            1..=3 => "installed",
            4 => "failed",
            5 => "testing",
            6 => "configured",
            _ => "discovered",
        };
        db.execute(
            "INSERT INTO machines(id,mac,hostname,status,inventory_json,created_at)
             VALUES(?1,?2,?3,?4,?5,datetime('2026-12-01',?1||' minutes'))",
            params![id, format!("02:00:00:00:00:{id:02x}"), hostname, status, report.to_string()],
        )
        .unwrap();
    }
    let find = |query: &str| {
        let path = format!("{LIST}?{query}");
        let bench = &bench;
        async move {
            let list = get(bench, ATELIER, &path).await;
            let ids: Vec<i64> = list["devices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|device| device["id"].as_str().unwrap().parse().unwrap())
                .collect();
            (list, ids)
        }
    };

    let (first, ids) = find("").await;
    assert_eq!((&first["total"], &first["page"], &first["per_page"]), (&json!(30), &json!(1), &json!(25)));
    assert_eq!(ids[..4], [4, 6, 5, 30], "échec, programmée, diagnostic, puis prêts par nom");
    assert_eq!(ids.len(), 25);
    let counts = json!({"all": 30, "ready": 24, "attention": 2, "running": 1, "installed": 3, "failed": 1});
    assert_eq!(first["counts"], counts);
    let (last, ids) = find("page=99").await;
    assert_eq!(last["page"], 2);
    assert_eq!(ids, [28, 29, 1, 2, 3]);

    for (query, expected) in [
        ("q=POSTE-09", vec![9]),
        ("q=02:00:00:00:00:1e", vec![30]),
        ("q=192.0.2.12", vec![12]),
        ("q=atelier+N%C5%93ud+15", vec![15]),
        ("q=demo-0021", vec![21]),
        ("q=770008", vec![8]),
        ("q=_100%25", vec![7]),
        ("q=100!", vec![]),
        ("q=%25", vec![7]),
        ("group=installed", vec![1, 2, 3]),
        ("group=attention&sort=name", vec![4, 6]),
        ("group=failed", vec![4]),
        ("state=diagnostic", vec![5]),
        ("state=diagnostic&group=ready", vec![]),
        ("group=installed&sort=recent", vec![3, 2, 1]),
        ("group=installed&q=poste-02&page=4", vec![2]),
        ("q=++poste-03++", vec![3]),
    ] {
        let (list, ids) = find(query).await;
        assert_eq!(ids, expected, "{query}");
        assert_eq!(list["total"], expected.len(), "{query}");
        assert_eq!(list["page"], 1, "{query}");
        assert_eq!(list["counts"], counts, "{query}");
    }

    // Une valeur inconnue est ignorée.
    let (list, ids) = find("group=tous&state=perdu&sort=mac&per_page=1000&page=-3").await;
    assert_eq!((&list["total"], &list["page"], &list["per_page"]), (&json!(30), &json!(1), &json!(25)));
    assert_eq!(ids[0], 4);
    let (list, ids) = find("per_page=50&sort=recent").await;
    assert_eq!(list["per_page"], 50);
    assert_eq!(ids, (1..=30).rev().collect::<Vec<_>>());
    // La recherche s’arrête à 120 caractères.
    let (_, ids) = find(&format!("q={}poste-01", "+".repeat(200))).await;
    assert_eq!(ids, [1]);
    let (_, ids) = find(&format!("q={}", "a".repeat(121))).await;
    assert!(ids.is_empty());
}

/// Le relevé qu’enverrait l’appareil de `device.json`.
const FULL_REPORT: &str = r#"{
    "boot_mac": "02:00:00:00:00:04",
    "discovery_ip": "192.0.2.24",
    "discovered_at": "2026-12-21T16:30:00+00:00",
    "inventory": {
        "vendor": " Atelier Démo ", "product": "Nœud A200", "serial": "DEMO-0004",
        "board_vendor": "Atelier Démo", "board_name": "Carte A2", "board_serial": "hors-contrat",
        "boot_mode": "UEFI", "bios_vendor": "Atelier Démo", "bios_version": "2.03",
        "secure_boot": false, "tpm_present": true, "tpm_version": 2, "kernel": "6.12.0-demo",
        "cpu_model": "Atelier Demo 8-Core", "cpu_arch": "x86_64", "cpu_cores": "8", "cpu_sockets": 1,
        "cpu_current_mhz": 2300, "cpu_max_mhz": 3600, "cpu_virt": "vmx", "memory_kb": 33554432
    },
    "memory_modules": [{
        "locator": "DIMM_A1", "size_mb": 16384, "type": "DDR4", "speed_mts": 3200,
        "configured_speed_mts": 2933, "form_factor": "DIMM", "manufacturer": "Démo Memory",
        "part_number": "DEMO-DDR4-16", "serial": "DEMO-RAM-04"
    }],
    "interfaces": [{
        "name": "eth0", "type": "ethernet", "mac": "02:00:00:00:00:04", "ipv4": ["192.0.2.24/24"],
        "ipv6": ["2001:db8::24/64"], "driver": "igb", "pci_vendor_id": "0x8086",
        "pci_device_id": "0x1533", "speed_mbps": 1000, "link": "up", "mtu": 1500
    }],
    "gpus": [{"slot": "0000:03:00.0", "vendor": "Atelier Démo", "model": "Affichage intégré"}],
    "boot_probe": {"available": true, "candidates": [{"device": "/dev/mmcblk0p1", "kind": "linux-os"}]},
    "display_probe": {"connectors": [{
        "connector": "HDMI-A-1", "status": "connected", "first_mode": "1920x1080",
        "modes_count": 4, "edid_bytes": 128
    }]},
    "usb_devices": [{
        "class": "08", "vid": "ffff", "pid": "f001", "vendor_name": "Atelier Démo",
        "product_name": "Lecteur de service", "serial": "DEMO-USB-04", "speed_mbps": 480
    }],
    "disks": [{
        "name": "/dev/mmcblk0", "vendor": "Démo Storage", "model": "EMMC64", "serial": "DEMO-MMC-04",
        "firmware": "D1.02", "transport": "mmc", "rota": false, "size_bytes": 64000000000,
        "smart": {"verdict": "passed", "power_on_hours": 820, "temperature_c": 31, "reallocated": 0,
                  "pending": 0, "crc_errors": 0},
        "metadata_collection": {"filesystem_status": "available", "mmc_status": "available"},
        "filesystem": {"fstype": "", "uuid": "", "partuuid": "", "label": ""},
        "partitions": [{
            "name": "mmcblk0p1", "path": "/dev/mmcblk0p1", "number": 1, "size_bytes": 17179869184,
            "fstype": "ext4", "uuid": "11111111-2222-3333-4444-555555555555",
            "partuuid": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee", "label": "Système"
        }],
        "mmc": {
            "type": "MMC", "name": "EMMC64", "cid": "0123456789abcdef0123456789abcdef", "csd": "fedcba9876543210fedcba9876543210",
            "manfid": "0x15", "oemid": "0x0100", "date": "12/2026", "fwrev": "0x3",
            "life_time": "0x02 0x03", "pre_eol_info": "0x01",
            "hardware_regions": [{
                "name": "mmcblk0boot0", "path": "/dev/mmcblk0boot0", "parent_path": "/dev/mmcblk0",
                "size_bytes": 4194304, "force_ro": 1
            }]
        }
    }]
}"#;

/// Un appareil programmé, avec tout ce que la fiche peut montrer ; mêmes valeurs que `device.json`.
fn scheduled_device(bench: &Bench) {
    let config = json!({
        "distro": "trixie", "codename": "trixie", "version_full": "13.7.0", "hostname": "atelier-04",
        "_pending_action_id": 21, "ansible_role": "base",
        "admin_user_login": "demo", "root_login_mode": "disabled",
        "admin_user_pubkeys": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif demo@atelier.invalid",
    });
    let db = bench.database.open();
    db.execute_batch(
        "INSERT INTO settings(key,value) VALUES('pxe_enabled','on'),('ansible_enabled','on');
         INSERT INTO presets(id,name,description,distro,admin_user_login)
           VALUES(1,'Debian 13 · Standard','Disque entier, accès SSH.','debian','demo');",
    )
    .unwrap();
    db.execute(
        "INSERT INTO machines(id,mac,hostname,domain,status,boot_arch,notes,preset_id,next_action,
                              awaiting_action_until,last_seen_at,created_at,inventory_json,install_config_json)
         VALUES(4,'02:00:00:00:00:04','atelier-04','atelier.invalid','configured','amd64',
                'Baie du fond, deuxième étagère.',1,'reboot','2026-12-22 08:00:00','2026-12-22 09:14:00',
                '2026-11-03 08:00:00',?1,?2)",
        params![FULL_REPORT, config.to_string()],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO actions(id,machine_id,type,status,token,created_at)
           VALUES(21,4,'install_only','pending','jeton','2026-12-22 09:52:00');
         INSERT INTO boot_sessions(machine_id,mac,default_menu,token,served_at)
           VALUES(4,'02:00:00:00:00:04','local','premier','2026-12-22 09:14:00');
         INSERT INTO dhcp_reservations(machine_id,interface,subnet,address)
           VALUES(4,'eth1','192.0.2.0/24','192.0.2.24');",
    )
    .unwrap();
}

#[tokio::test]
async fn devices_respecte_le_contrat() {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(&format!(
            r#"INSERT INTO machines(mac,hostname,status,install_config_json,inventory_json,awaiting_action_until)
                 VALUES('02:00:00:00:00:01','atelier-01','installed','{{"distro":"debian","version_full":"13.7.0"}}','{REPORT}',NULL),
                       ('02:00:00:00:00:02',NULL,'discovered',NULL,'{REPORT}',datetime('now','+30 minutes'));
               INSERT INTO actions(machine_id,type,status,token) VALUES(1,'install','success','jeton');
               INSERT INTO installations(machine_id,install_status,ended_at)
                 VALUES(1,'success','2026-12-12 10:42:00'),(1,'failed','2026-12-13 10:42:00');"#
        ))
        .unwrap();
    let list = get(&bench, ATELIER, LIST).await;
    assert_same_keys(&list, include_str!("../../../../../console/contract/devices.json"));
    assert_eq!(
        list["devices"][1]["system"],
        json!({"family": "debian", "version": "13.7.0", "installed_at": "2026-12-12T10:42:00Z"})
    );
}

#[tokio::test]
async fn device_respecte_le_contrat() {
    const CONTRACT: &str = include_str!("../../../../../console/contract/device.json");
    let bench = Bench::new();
    scheduled_device(&bench);
    let sheet = device(&bench, ROOT, 4).await;
    assert_same_keys(&sheet, CONTRACT);

    // Les raisons des refus sont vérifiées par `les_refus_sont_ceux_de_l_ancienne_console`.
    let mut expected: Value = serde_json::from_str(CONTRACT).unwrap();
    for (action, state) in expected["actions"].as_object_mut().unwrap() {
        assert_eq!(sheet["actions"][action]["allowed"], state["allowed"], "{action}");
        *state = sheet["actions"][action].clone();
    }
    assert_eq!(sheet, expected);
}

#[tokio::test]
async fn device_history_respecte_le_contrat() {
    let bench = Bench::new();
    scheduled_device(&bench);
    bench
        .database
        .open()
        .execute_batch(
            r#"DELETE FROM boot_sessions;
               INSERT INTO boot_sessions(machine_id,mac,default_menu,selected_menu,token,client_ip,served_at,selected_at)
                 VALUES(4,'02:00:00:00:00:04','local','local','premier','192.0.2.24','2026-12-22 09:14:00','2026-12-22 09:14:05');
               INSERT INTO machine_events(machine_id,level,message,created_at)
                 VALUES(4,'action','Installation programmée par admin.','2026-12-22 09:52:00');
               INSERT INTO installations(id,machine_id,action_id,install_status,ansible_status,started_at,ended_at)
                 VALUES(6,4,21,'success','success','2026-12-12 10:24:00','2026-12-12 10:42:00');
               INSERT INTO disk_tests(id,machine_id,job_status,created_at,jobs_json,results_json) VALUES
                 (3,4,'success','2026-12-21 14:00:00',
                  '[{"disk":"/dev/mmcblk0","mode":"smart_short","identity":{"kind":"serial","value":"DEMO-MMC-04","status":"valid"}}]',
                  '[{"disk":"/dev/mmcblk0","mode":"smart_short","serial":"DEMO-MMC-04","verdict":"passed","completed_at":"2026-12-21T14:40:00+00:00"}]'),
                 (4,4,'running','2026-12-22 08:00:00',
                  '[{"disk":"/dev/mmcblk0","mode":"badblocks_quick_ro","identity":{"kind":"serial","value":"DEMO-MMC-04","status":"valid"}}]',NULL);"#,
        )
        .unwrap();
    let path = format!("{LIST}/4/history");
    let history = get(&bench, ATELIER, &path).await;
    let contract = include_str!("../../../../../console/contract/device-history.json");
    assert_same_keys(&history, contract);
    let expected: Value = serde_json::from_str(contract).unwrap();
    for part in ["boots", "events"] {
        assert_eq!(history[part], expected[part], "{part}");
    }
    assert_eq!(history["installations"][0]["ended_at"], "2026-12-12T10:42:00Z");
    let tests = &history["disk_history"][0]["tests"];
    assert_eq!(tests[0]["mode"], "badblocks_quick_ro");
    assert_eq!(tests[0]["at"], "2026-12-22T08:00:00Z");
    assert_eq!(tests[0]["grade"], Value::Null);
    assert_eq!(tests[0]["slowdowns_measured"], false);
    assert_eq!(tests[1]["at"], "2026-12-21T14:40:00Z");
    assert_eq!(tests[1]["slowdowns_measured"], Value::Null);

    account(&bench, "sans-activite", &[Permission::DevicesRead]);
    let history = get(&bench, "sans-activite", &path).await;
    for part in ["boots", "events", "installations"] {
        assert_eq!(history[part], Value::Null, "{part}");
    }
    assert_eq!(history["disk_history"][0]["serial"], "DEMO-MMC-04");
}

#[tokio::test]
async fn fiche_sans_secret() {
    let bench = Bench::new();
    scheduled_device(&bench);
    let secret = |name: &str| format!("secret-fictif-{name}");
    let config = json!({
        "distro": "debian", "version_full": "13.7.0", "hostname": "atelier-04",
        "admin_user_login": "demo",
        "admin_user_pwhash": secret("empreinte-du-compte"),
        "admin_user_password_cipher": secret("chiffre-du-compte"),
        "linux_deployment": {"login": "demo", "password_hash": secret("empreinte-linux")},
        "ansible_extra_vars": secret("variables-ansible"),
        "_pending_action_id": 21,
        "_previous": {"config": json!({"admin_user_pwhash": secret("empreinte-precedente")}).to_string()},
    });
    let db = bench.database.open();
    db.execute(
        "UPDATE machines SET install_config_json=?1,root_password_hash=?2,root_password_cipher=?3",
        params![config.to_string(), secret("empreinte-root"), secret("chiffre-root")],
    )
    .unwrap();
    db.execute(
        "UPDATE presets SET admin_user_pwhash=?1,admin_user_password_cipher=?2",
        params![secret("empreinte-du-modele"), secret("chiffre-du-modele")],
    )
    .unwrap();
    db.execute("UPDATE actions SET token=?1", [secret("jeton-action")]).unwrap();
    db.execute("UPDATE boot_sessions SET token=?1", [secret("jeton-demarrage")]).unwrap();

    for status in ["configured", "installing", "installed", "failed", "testing"] {
        db.execute("UPDATE machines SET status=?1", [status]).unwrap();
        for path in [LIST.to_owned(), format!("{LIST}/4"), format!("{LIST}/4/history"), format!("{LIST}/4/inventory.json")] {
            let body = get(&bench, ROOT, &path).await.to_string();
            assert!(!body.contains("secret-fictif"), "{status} {path}: {body}");
            assert!(!body.contains("install_config"), "{status} {path}");
        }
    }
}

#[tokio::test]
async fn ajout_d_un_appareil() {
    let bench = Bench::new();
    account(&bench, "ajout", &[Permission::DevicesRead, Permission::DevicesEdit]);
    let reply = post(&bench, "ajout", json!({"mac": " 02-00-00-00-00-AB ", "hostname": " srv-01 "})).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let created: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(created, json!({"id": "1"}));
    let added = device(&bench, "ajout", 1).await;
    assert_eq!(added["mac"], "02:00:00:00:00:ab");
    assert_eq!(added["hostname"], "srv-01");
    assert_eq!(added["display_state"], "attendu");
    assert_eq!(added["inventory"], Value::Null);

    for (mac, hostname) in [("02:00:00:00:00:ac", json!("  ")), ("02:00:00:00:00:ad", Value::Null)] {
        let reply = post(&bench, "ajout", json!({"mac": mac, "hostname": hostname})).await;
        assert_eq!(reply.status, 201, "{}", reply.body);
    }
    let unnamed: i64 = bench
        .database
        .open()
        .query_row("SELECT COUNT(*) FROM machines WHERE hostname IS NULL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(unnamed, 2);
}

#[tokio::test]
async fn ajout_refuse() {
    let bench = Bench::new();
    let refused = post(&bench, ATELIER, json!({"mac": "02:00:00:00:00:01"})).await;
    assert_error(&refused, 403, "forbidden");

    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO machines(mac) VALUES('02:00:00:00:00:99');
             INSERT INTO settings(key,value) VALUES('ansible_enabled','on'),('ansible_inventory_groups','[\"serveurs-web\"]');",
        )
        .unwrap();
    let mac = "02:00:00:00:00:01";
    for (body, status, code, field) in [
        (json!({}), 422, "invalid_mac", "mac"),
        (json!({"mac": "02:00:00"}), 422, "invalid_mac", "mac"),
        (json!({"mac": "02:00:00:00:00:99"}), 409, "taken", "mac"),
        (json!({"mac": mac, "hostname": "SRV-01"}), 422, "invalid_hostname", "hostname"),
        (json!({"mac": mac, "hostname": "srv_01"}), 422, "invalid_hostname", "hostname"),
        (json!({"mac": mac, "hostname": "-srv"}), 422, "invalid_hostname", "hostname"),
        (json!({"mac": mac, "hostname": "a".repeat(64)}), 422, "invalid_hostname", "hostname"),
        (json!({"mac": mac, "hostname": "all"}), 422, "invalid_hostname", "hostname"),
        (json!({"mac": mac, "hostname": "serveurs-web"}), 422, "invalid_hostname", "hostname"),
        (json!({"mac": mac, "status": "installed"}), 422, "invalid_request", ""),
        (json!({"mac": 2}), 422, "invalid_request", ""),
        (json!([mac, "srv-01"]), 422, "invalid_request", ""),
        (json!(mac), 422, "invalid_request", ""),
    ] {
        let reply = post(&bench, ROOT, body.clone()).await;
        assert_error(&reply, status, code);
        let error: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(error["field"].as_str().unwrap_or_default(), field, "{body}");
    }
    let devices: i64 = bench
        .database
        .open()
        .query_row("SELECT COUNT(*) FROM machines", [], |row| row.get(0))
        .unwrap();
    assert_eq!(devices, 1);
}

#[tokio::test]
async fn les_adresses_et_les_droits_sont_verifies() {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(&format!(
            "INSERT INTO machines(id,mac,inventory_json) VALUES(1,'02:00:00:00:00:01','{REPORT}'),(2,'02:00:00:00:00:02',NULL);"
        ))
        .unwrap();
    account(&bench, "sans-appareils", &[Permission::ActivityRead, Permission::Power]);
    let paths = ["", "/1", "/1/history", "/1/inventory.json"].map(|path| format!("{LIST}{path}"));
    for path in &paths {
        let reply = bench.send("GET", path, &bench.cookie("sans-appareils"), "").await;
        assert_error(&reply, 403, "forbidden");
        let reply = bench.send("GET", path, "", "").await;
        assert_error(&reply, 401, "login_required");
        let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(ROOT));
        for method in ["PUT", "PATCH", "DELETE"] {
            let reply = bench.send(method, path, &headers, "{}").await;
            if method == "PATCH" && *path == paths[1] {
                assert_eq!(reply.status, 204, "{}", reply.body);
            } else {
                assert_error(&reply, 405, "method_not_allowed");
            }
        }
        if path != LIST {
            let reply = bench.send("POST", path, &headers, "{}").await;
            assert_error(&reply, 405, "method_not_allowed");
        }
    }
    let raw = &paths[3];
    let reply = bench.send("GET", raw, &bench.cookie(ATELIER), "").await;
    assert_error(&reply, 403, "forbidden");
    let reply = bench.send("GET", raw, &bench.cookie(ROOT), "").await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(reply.headers.contains("content-disposition: attachment; filename=\"inventaire-1.json\""));
    assert!(reply.headers.contains("cache-control: no-store"));
    let report: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(report, serde_json::from_str::<Value>(REPORT).unwrap());

    for path in ["/2/inventory.json", "/3", "/3/history", "/3/inventory.json", "/0", "/-1", "/un", "/1/autre", "/1/history/2", "/"] {
        let reply = bench.send("GET", &format!("{LIST}{path}"), &bench.cookie(ROOT), "").await;
        assert_error(&reply, 404, "not_found");
    }
}

#[tokio::test]
async fn actions_selon_les_droits() {
    use Permission::*;
    let bench = Bench::new();
    scheduled_device(&bench);
    for (name, right, shown) in [
        ("consultation", DevicesRead, &[][..]),
        ("modification", DevicesEdit, &["correct_status"]),
        ("suppression", DevicesDelete, &["delete"]),
        ("alimentation", Power, &["reboot", "shutdown", "rediscover", "identify"]),
        ("installation", Deploy, &["install", "cancel_install", "remove_reservation"]),
        ("diagnostic", Disks, &["disktest", "cancel_disktest"]),
        ("effacement", Wipe, &["wipe"]),
        ("modeles", PresetsEdit, &["save_model"]),
    ] {
        let mut rights = vec![DevicesRead, right];
        rights.dedup_by(|a, b| a == b);
        account(&bench, name, &rights);
        let sheet = device(&bench, name, 4).await;
        for (action, state) in sheet["actions"].as_object().unwrap() {
            assert_eq!(state.is_object(), shown.contains(&action.as_str()), "{name} {action}");
        }
        assert_eq!(sheet["preset"], Value::Null, "{name}");
        assert_eq!(sheet["last_operation"], Value::Null, "{name}");
        assert_eq!(sheet["pending_request"]["cancellable"], right == Power, "{name}");
    }
    let root = device(&bench, ROOT, 4).await;
    assert!(root["actions"].as_object().unwrap().values().all(Value::is_object));
}

/// Les refus de l’API sont ceux que l’ancienne console oppose à la même demande.
#[tokio::test]
async fn les_refus_sont_ceux_de_l_ancienne_console() {
    const IDLE: &str = "DELETE FROM actions; UPDATE machines SET next_action=NULL,status=";
    for (seed, permitted) in [
        (String::new(), &["reboot", "shutdown"][..]),
        (
            format!("{IDLE}'discovered';"),
            &["reboot", "shutdown", "rediscover", "rescue", "remove_reservation", "wipe", "disktest"],
        ),
        (format!("{IDLE}'discovered',rescue_mode=1;"), &["reboot", "shutdown", "remove_reservation"]),
        (format!("{IDLE}'wiping';"), &["remove_reservation"]),
        (
            format!("{IDLE}'installed'; INSERT INTO discoveries(machine_id,discovery_status) VALUES(4,'running');"),
            &[],
        ),
        (
            format!("{IDLE}'discovered'; UPDATE settings SET value='off' WHERE key='pxe_enabled';"),
            &["reboot", "shutdown", "rediscover", "rescue", "remove_reservation"],
        ),
    ] {
        for (action, route, form) in [
            ("reboot", "reboot", ""),
            ("shutdown", "shutdown", ""),
            ("rediscover", "rediscover", ""),
            ("rescue", "rescue", ""),
            ("remove_reservation", "dhcp-reservation/remove", ""),
            ("wipe", "wipe-disks", "targets[]=/dev/mmcblk0:DEMO-MMC-04&mode[/dev/mmcblk0]=partial&confirm=EFFACER"),
            ("disktest", "disktest", "mode:/dev/mmcblk0:DEMO-MMC-04=smart_short"),
        ] {
            let bench = Bench::new();
            scheduled_device(&bench);
            bench.database.open().execute_batch(&seed).unwrap();
            let state = device(&bench, ROOT, 4).await["actions"][action].take();
            let allowed = permitted.contains(&action);
            assert_eq!(state["allowed"], allowed, "{seed} {action}");
            assert_eq!(state["reason"].is_null(), allowed, "{seed} {action}");

            let headers = format!("{}{FORM}{ORIGIN}", bench.cookie(ROOT));
            let path = format!("/admin/inventaire/4/{route}");
            let reply = bench.send("POST", &path, &headers, form).await;
            assert_eq!(reply.status, if allowed { 303 } else { 409 }, "{seed} {action}: {}", reply.body);
            if matches!(action, "wipe" | "disktest" | "remove_reservation") && !allowed {
                assert!(reply.body.contains(state["reason"].as_str().unwrap()), "{seed} {action}");
            }
        }
    }
}

#[tokio::test]
async fn presence_selon_l_etat() {
    let bench = Bench::new();
    let db = bench.database.open();
    db.execute_batch("INSERT INTO machines(id,mac) VALUES(1,'02:00:00:00:00:01');").unwrap();
    for (status, rescue, wait, kind) in [
        ("discovered", 0, "+30 minutes", json!("waiting")),
        ("installed", 0, "+30 minutes", json!("waiting")),
        ("testing", 0, "+30 minutes", Value::Null),
        ("discovered", 0, "-1 minutes", json!("offline")),
        ("configured", 0, "-1 minutes", json!("offline")),
        ("installed", 0, "-1 minutes", Value::Null),
        ("provisioned", 0, "-1 minutes", Value::Null),
        ("failed", 0, "-1 minutes", Value::Null),
        ("installed", 1, "+30 minutes", json!("rescue")),
    ] {
        db.execute(
            "UPDATE machines SET status=?1,rescue_mode=?2,awaiting_action_until=datetime('now',?3)",
            params![status, rescue, wait],
        )
        .unwrap();
        let presence = device(&bench, ATELIER, 1).await["presence"].take();
        assert_eq!(presence["kind"], kind, "{status} {wait}");
        let until = presence["until"].as_str().unwrap_or_default();
        assert_eq!(until.len(), if kind == "waiting" { 20 } else { 0 }, "{until}");
    }
}

#[tokio::test]
async fn demande_en_attente_selon_les_droits() {
    let bench = Bench::new();
    account(&bench, "taches", &[Permission::DevicesRead, Permission::JobsRead, Permission::Power]);
    let db = bench.database.open();
    db.execute_batch(
        "INSERT INTO machines(id,mac) VALUES(1,'02:00:00:00:00:01');
         INSERT INTO init_jobs(id,job_type,status) VALUES(9,'machine:reboot:1','pending');",
    )
    .unwrap();
    // Un inventaire ne s’annule pas en retirant son redémarrage.
    for (machine, kind) in [("discovered", "reboot"), ("inventorying", "rediscover")] {
        db.execute("UPDATE machines SET status=?1", [machine]).unwrap();
        for (status, phase, waiting) in
            [("pending", "queued", true), ("running", "sending", false), ("success", "sent", false), ("failed", "failed", false)]
        {
            db.execute("UPDATE init_jobs SET status=?1,ended_at=CURRENT_TIMESTAMP", [status]).unwrap();
            let cancellable = waiting && kind == "reboot";
            let mut expected =
                json!({"kind": kind, "phase": phase, "job_id": "9", "cancellable": cancellable});
            assert_eq!(device(&bench, "taches", 1).await["pending_request"], expected);
            expected["job_id"] = Value::Null;
            expected["cancellable"] = json!(false);
            assert_eq!(device(&bench, ATELIER, 1).await["pending_request"], expected);
        }
    }
}

#[tokio::test]
async fn un_test_seul_ne_prevoit_aucun_systeme() {
    let bench = Bench::new();
    scheduled_device(&bench);
    let db = bench.database.open();
    db.execute_batch("UPDATE machines SET status='testing';").unwrap();
    let waiting = device(&bench, ROOT, 4).await;
    assert_eq!(waiting["planned_system"]["family"], "debian");
    assert_eq!(waiting["preset"]["id"], "1");
    db.execute_batch("UPDATE actions SET type='disktest';").unwrap();
    let testing = device(&bench, ROOT, 4).await;
    assert_eq!(testing["display_state"], "diagnostic");
    assert_eq!(testing["planned_system"], Value::Null);
    assert_eq!(testing["preset"], Value::Null);
}

/// Après un effacement ou un test raté, la configuration gardée est celle du système en place.
#[tokio::test]
async fn un_echec_ne_prevoit_un_systeme_que_s_il_vient_d_une_installation() {
    let bench = Bench::new();
    scheduled_device(&bench);
    account(&bench, "modeles", &[Permission::DevicesRead, Permission::PresetsRead]);
    let db = bench.database.open();
    db.execute_batch("UPDATE machines SET status='failed'; UPDATE actions SET status='failed';").unwrap();
    for (id, action, planned) in [
        (22, "install", true),
        (23, "wipe", false),
        (24, "install_only", true),
        (25, "disktest", false),
        (26, "reinstall", true),
        (27, "wipe_only", false),
        (28, "discovery", false),
    ] {
        db.execute(
            "INSERT INTO actions(id,machine_id,type,status,token) VALUES(?1,4,?2,'failed',?1)",
            params![id, action],
        )
        .unwrap();
        // Sans le droit de lire l’activité, la fiche annonce la même chose.
        for user in [ROOT, "modeles"] {
            let sheet = device(&bench, user, 4).await;
            assert_eq!(sheet["display_state"], "echec");
            assert_eq!(sheet["planned_system"].is_object(), planned, "{user} {action}");
            assert_eq!(sheet["preset"].is_object(), planned, "{user} {action}");
        }
    }
    db.execute_batch("DELETE FROM actions;").unwrap();
    assert_eq!(device(&bench, ROOT, 4).await["planned_system"], Value::Null);
}

/// Les anciennes pages n’offrent alors aucun formulaire : l’API reprend leur phrase.
#[tokio::test]
async fn sans_disque_identifiable_ni_effacement_ni_test() {
    const NO_WIPE: &str =
        "Aucun disque identifiable. Sans numéro de série ni WWID, un disque n’est accepté que s’il est le seul de la machine. Relancez la découverte pour mettre à jour l’inventaire.";
    const NO_TEST: &str = "Aucun disque identifiable. Sans numéro de série ni WWID, un disque n’est accepté que s’il est le seul de la machine. Relancez l’inventaire.";
    let bench = Bench::new();
    scheduled_device(&bench);
    let db = bench.database.open();
    db.execute_batch("DELETE FROM actions; UPDATE machines SET status='discovered',next_action=NULL;").unwrap();
    let wwid = json!([{
        "name": "sda", "vendor": "Msft", "model": "Virtual Disk", "size_bytes": 64_000_000_000_i64,
        "identity": {"kind": "wwid", "value": "naa.00112233445566778899aabbccddeeff", "source": "sysfs-wwid"},
    }]);
    let sole = json!([{"name": "vda", "size_bytes": 64_000_000_000_i64}]);
    for (disks, shown) in [(wwid, "NAA.00112233445566778899AABBCCDDEEFF"), (sole, "sans identifiant, seul disque de la machine")] {
        let report = json!({"inventory": {"vendor": "Atelier Démo"}, "disks": disks}).to_string();
        db.execute("UPDATE machines SET inventory_json=?1", [report]).unwrap();
        let sheet = device(&bench, ROOT, 4).await;
        for (action, page) in [("wipe", "wipe-disks"), ("disktest", "disktest")] {
            assert_eq!(sheet["actions"][action]["allowed"], true, "{shown}");
            let html = bench.send("GET", &format!("/admin/inventaire/4/{page}"), &bench.cookie(ROOT), "").await;
            assert!(html.body.contains(shown), "{page}: {}", html.body);
        }
    }
    let bare = json!([{"name": "vda", "size_bytes": 64_000_000_000_i64}, {"name": "vdb", "size_bytes": 64_000_000_000_i64}]);
    for (disks, kinds) in [(bare, json!(["serial", "serial"])), (json!([]), json!([]))] {
        let report = json!({"inventory": {"vendor": "Atelier Démo"}, "disks": disks}).to_string();
        db.execute("UPDATE machines SET inventory_json=?1", [report]).unwrap();
        let sheet = device(&bench, ROOT, 4).await;
        let found: Vec<_> = sheet["inventory"]["disks"].as_array().unwrap().iter().map(|disk| &disk["identity"]["kind"]).collect();
        assert_eq!(json!(found), kinds);
        for (action, page, reason) in [("wipe", "wipe-disks", NO_WIPE), ("disktest", "disktest", NO_TEST)] {
            assert_eq!(sheet["actions"][action], json!({"allowed": false, "reason": reason}), "{kinds}");
            let path = format!("/admin/inventaire/4/{page}");
            let html = bench.send("GET", &path, &bench.cookie(ROOT), "").await;
            assert_eq!(html.status, 200, "{}", html.body);
            assert!(html.body.contains(reason), "{path}: {}", html.body);
        }
    }
    // Le refus du moteur passe avant.
    db.execute_batch("UPDATE machines SET rescue_mode=1;").unwrap();
    let sheet = device(&bench, ROOT, 4).await;
    for action in ["wipe", "disktest"] {
        let reason = sheet["actions"][action]["reason"].as_str().unwrap();
        assert!(reason.contains("Quittez ce mode"), "{action}: {reason}");
    }
}

#[test]
fn systeme_lu_dans_la_configuration() {
    for (config, expected) in [
        (json!({"distro": "debian", "version_full": "13.7.0"}), Some(("debian", json!("13.7.0")))),
        (json!({"distro": "bookworm", "version_full": ""}), Some(("debian", Value::Null))),
        (json!({"distro": "", "codename": "trixie"}), Some(("debian", Value::Null))),
        (json!({"codename": "trixie", "version_full": "13.7.0"}), Some(("debian", json!("13.7.0")))),
        (json!({"distro": "rocky", "version_full": "10.0"}), Some(("rocky", json!("10.0")))),
        (json!({"distro": "proxmox", "version_full": "9.1"}), Some(("proxmox", json!("9.1")))),
        (json!({"hostname": "srv", "target_os": "windows"}), Some(("windows", Value::Null))),
        (json!({"distro": "windows", "version_full": "11"}), Some(("windows", Value::Null))),
        (json!({"distro": "slackware"}), None),
        (json!({}), None),
        (json!([]), None),
        (Value::Null, None),
    ] {
        let expected = expected.map(
            |(family, version)| json!({"family": family, "version": version, "installed_at": null}),
        );
        assert_eq!(super::system(&config, None), expected, "{config}");
    }
}

#[test]
fn les_releves_incomplets_ou_anciens_restent_lisibles() {
    let report = json!({
        "inventory": {"vendor": " ", "product": "N/A", "serial": 42, "cpu_cores": " 4 ", "cpu_max_mhz": "3600.5",
                      "cpu_sockets": "deux", "secure_boot": null, "tpm_present": 1, "memory_kb": "1024"},
        "interfaces": {"0": {"name": "eth0", "ipv4": "192.0.2.4/24", "speed_mbps": null}},
        "usb_devices": [{"speed_mbps": 1.5}, "illisible"],
        "disks": [{"name": "sda", "serial": "n/a", "rota": "1", "smart": {"verdict": "unknown"}}],
    });
    let sheet = super::inventory::sheet(&report, None);
    assert_eq!(sheet["vendor"], Value::Null);
    assert_eq!(sheet["product"], Value::Null);
    assert_eq!(sheet["serial"], "42");
    assert_eq!(sheet["cpu"]["cores"], 4);
    assert_eq!(sheet["cpu"]["max_mhz"], 3600.5);
    assert_eq!(sheet["cpu"]["sockets"], Value::Null);
    assert_eq!(sheet["firmware"]["secure_boot"], Value::Null);
    assert_eq!(sheet["firmware"]["tpm_present"], true);
    assert_eq!(sheet["memory_bytes"], 1_048_576);
    assert_eq!(sheet["interfaces"][0]["ipv4"], json!(["192.0.2.4/24"]));
    assert_eq!(sheet["interfaces"][0]["ipv6"], json!([]));
    assert_eq!(sheet["usb_devices"].as_array().unwrap().len(), 1);
    assert_eq!(sheet["usb_devices"][0]["speed_mbps"], 1.5);
    let disk = &sheet["disks"][0];
    assert_eq!(disk["path"], "/dev/sda");
    assert_eq!(disk["serial"], Value::Null);
    assert_eq!(disk["rotational"], true);
    assert_eq!(disk["identity"], json!({"kind": "serial", "value": null, "status": "missing"}));
    assert_eq!(disk["smart"]["verdict"], Value::Null);
    assert_eq!(disk["filesystem_status"], Value::Null);
    assert_eq!(disk["mmc"], Value::Null);
}
