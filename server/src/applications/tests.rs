// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::json;
use std::fs;

const SCHEMA: &str = include_str!("../../../app/db/schema.sqlite.sql");
const FIXTURE: &str = "
    INSERT INTO settings(key,value) VALUES ('ansible_enabled','on');
    INSERT INTO machines(id,mac) VALUES(7,'02:00:00:00:00:07');
    INSERT INTO actions(id,machine_id,type,status,token) VALUES(8,7,'install_only','running','fixture');
    INSERT INTO remote_hosts(id,name,address,account,playbook,state,fingerprint,created_by)
         VALUES(9,'debian','192.0.2.9','technique','base','ready','fixture','test');
";

fn module_root() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../modules/applications"
    ))
}

fn setup() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(FIXTURE).unwrap();
    db
}

fn schedule(db: &mut Connection, target: Target, name: &str, settings: Value) -> Outcome<i64> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let app = catalogue(module_root())?
        .into_iter()
        .find(|app| app["id"] == name)
        .unwrap();
    let fixtures = json!({"hostname":"example.test","admin_login":"technique","admin_name":"Gestion",
                          "admin_email":"technique@example.test","company":"Exemple"});
    let mut complete = settings.as_object().unwrap().clone();
    for field in app["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|field| field["required"] == true)
    {
        let key = field["name"].as_str().unwrap();
        complete.entry(key).or_insert_with(|| fixtures[key].clone());
    }
    let id = enqueue(
        &tx,
        module_root(),
        &Request {
            target,
            application: name,
            version: None,
            settings: &complete,
            facade: &json!({"mode":"behind"}),
        },
    )?;
    tx.commit()?;
    Ok(id)
}

fn machine() -> Target {
    Target::Machine { id: 7, action: 8 }
}

#[test]
fn migration_preserves_existing_machine_action_and_remote_server() {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "pxe-applications-{}",
        crate::random_hex::<16>().unwrap()
    ));
    fs::create_dir(&dir).unwrap();
    let db_path = dir.join("db.sqlite");
    let config = dir.join("db.conf");
    fs::write(
        &config,
        json!({"driver":"sqlite","path":db_path}).to_string(),
    )
    .unwrap();
    let mut db = Connection::open(db_path).unwrap();
    let (before, tail) = SCHEMA
        .split_once("CREATE TABLE IF NOT EXISTS application_installs")
        .unwrap();
    let (_, after) = tail.split_once("CREATE TABLE IF NOT EXISTS wipes").unwrap();
    db.execute_batch(&format!("{before}CREATE TABLE IF NOT EXISTS wipes{after}"))
        .unwrap();
    db.execute_batch(FIXTURE).unwrap();
    assert!(claim(&mut db).is_err());
    crate::migrations::schema(&config).unwrap();
    crate::migrations::schema(&config).unwrap();
    assert!(schedule(&mut db, machine(), "nextcloud", json!({})).is_ok());
    assert!(schedule(&mut db, Target::Remote(9), "docuseal", json!({})).is_ok());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn migration_keeps_lot_two_installs_and_their_unclaimed_access() {
    crate::web::testing::master_key();
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "pxe-applications-{}",
        crate::random_hex::<16>().unwrap()
    ));
    fs::create_dir(&dir).unwrap();
    let db_path = dir.join("db.sqlite");
    let config = dir.join("db.conf");
    fs::write(
        &config,
        json!({"driver":"sqlite","path":db_path}).to_string(),
    )
    .unwrap();
    let mut db = Connection::open(db_path).unwrap();
    let legacy: String = SCHEMA
        .lines()
        .filter(|line| {
            ![
                "access_request_id",
                "operation ",
                "operation_id",
                "update_version",
                "last_backup",
            ]
            .iter()
            .any(|name| line.trim_start().starts_with(name))
        })
        .collect::<Vec<_>>()
        .join("\n");
    db.execute_batch(&legacy).unwrap();
    db.execute_batch(FIXTURE).unwrap();
    let cipher =
        instance_secrets::seal(br#"{"login":"gestion","password":"acces-fictif"}"#).unwrap();
    db.execute(
        "INSERT INTO application_installs(id,remote_host_id,remote_fingerprint,application,version,
         settings_json,facade_json,status,access_cipher,access_expires_at)
         VALUES(10,9,'fixture','nextcloud','1.2.3','{}','{}','success',?1,unixepoch()+60)",
        [cipher],
    )
    .unwrap();
    crate::migrations::schema(&config).unwrap();
    assert_eq!(get(&db, 10).unwrap().unwrap()["operation"], "install");
    let tx = db.transaction().unwrap();
    assert_eq!(
        &*take_access(&tx, 10, None).unwrap().unwrap().password,
        "acces-fictif"
    );
    tx.commit().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn several_applications_share_a_machine_and_personal_jobs_have_priority() {
    let mut db = setup();
    let settings = json!({"hostname":"example.test"});
    let first = schedule(&mut db, machine(), "nextcloud", settings.clone()).unwrap();
    let second = schedule(&mut db, machine(), "dolibarr", settings.clone()).unwrap();
    assert!(schedule(&mut db, machine(), "dolibarr", settings.clone()).is_err());
    let remote = schedule(&mut db, Target::Remote(9), "nextcloud", settings).unwrap();
    assert_eq!(
        list(&db, machine())
            .unwrap()
            .iter()
            .map(|app| app["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [first, second]
    );
    assert_eq!(list(&db, Target::Remote(9)).unwrap().len(), 1);
    db.execute(
        "INSERT INTO init_jobs(job_type) VALUES('remote:provision:9')",
        [],
    )
    .unwrap();
    assert_eq!(claim(&mut db).unwrap(), None);
    db.execute_batch(
        "UPDATE actions SET status='success';
                      INSERT INTO init_jobs(job_type) VALUES('machine:ansible_redeploy:7');",
    )
    .unwrap();
    assert_eq!(claim(&mut db).unwrap(), None);
    db.execute(
        "UPDATE init_jobs SET status='success' WHERE job_type LIKE 'machine:%'",
        [],
    )
    .unwrap();
    assert_eq!(claim(&mut db).unwrap(), Some(first));
    assert_eq!(claim(&mut db).unwrap(), None);
    fail(&db, first, "Échec de test.").unwrap();
    assert_eq!(claim(&mut db).unwrap(), Some(second));
    db.execute(
        "UPDATE application_installs SET step='base',step_status='en_cours' WHERE id=?1",
        [second],
    )
    .unwrap();
    interrupt(&db).unwrap();
    let status = get(&db, second).unwrap().unwrap();
    assert_eq!(status["status"], "interrupted");
    assert_eq!(status["step"], "base");
    assert_eq!(status["step_status"], "en_cours");
    assert!(status["ended_at"].is_string());
    assert_eq!(claim(&mut db).unwrap(), None);
    assert!(retry(&db, second).unwrap());
    assert!(get(&db, second).unwrap().unwrap()["step"].is_null());
    assert_eq!(claim(&mut db).unwrap(), Some(second));
    fail(&db, second, "Échec de test.").unwrap();
    db.execute("UPDATE init_jobs SET status='success'", [])
        .unwrap();
    assert_eq!(claim(&mut db).unwrap(), Some(remote));
}

#[test]
fn settings_and_one_time_access_are_encrypted_and_expire() {
    crate::web::testing::master_key();
    let mut db = setup();
    let settings = json!({"hostname":"example.test","smtp_password":"fixture-secret"});
    let id = schedule(&mut db, Target::Remote(9), "nextcloud", settings).unwrap();
    let cipher: String = db
        .query_row(
            "SELECT settings_cipher FROM application_installs",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!cipher.contains("fixture-secret"));
    assert_eq!(
        &*instance_secrets::open(&cipher).unwrap(),
        br#"{"smtp_password":"fixture-secret"}"#
    );
    let status = get(&db, id).unwrap().unwrap();
    assert_eq!(status["settings"]["hostname"], "example.test");
    assert!(status["settings"].get("smtp_password").is_none());
    assert!(!status.to_string().contains("cipher"));
    assert!(schedule(&mut db, machine(), "nextcloud", json!({"extra":"fixture"})).is_err());

    let access =
        instance_secrets::seal(br#"{"login":"technique","password":"fixture-password"}"#).unwrap();
    db.execute(
        "UPDATE application_installs SET status='success',access_cipher=?1,access_expires_at=unixepoch()+86400",
        [&access],
    ).unwrap();
    assert_eq!(
        get(&db, id).unwrap().unwrap()["initial_access_available"],
        true
    );
    let tx = db.transaction().unwrap();
    let used = take_access(&tx, id, None).unwrap().unwrap();
    tx.commit().unwrap();
    assert_eq!(used.login, "technique");
    assert_eq!(&*used.password, "fixture-password");
    assert!(take_access(&db.transaction().unwrap(), id, None)
        .unwrap()
        .is_none());
    db.execute(
        "UPDATE application_installs SET access_cipher=?1,access_expires_at=unixepoch()-1",
        [&access],
    )
    .unwrap();
    assert!(take_access(&db.transaction().unwrap(), id, None)
        .unwrap()
        .is_none());
    expire(&db, crate::now()).unwrap();
    assert!(db
        .query_row(
            "SELECT access_cipher IS NULL AND access_expires_at IS NULL FROM application_installs",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap());
}

#[test]
fn changing_a_supplied_adapter_blocks_the_whole_bundle() {
    let apps = catalogue(module_root()).unwrap();
    let manifests = fs::read_dir(module_root().join("catalogue"))
        .unwrap()
        .map(|entry| entry.unwrap().path().join("application.json"))
        .filter(|manifest| manifest.is_file())
        .count();
    assert_eq!(apps.len(), manifests);
    assert!(apps.iter().any(|app| app["id"] == "nextcloud"
        && app["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field["name"] == "smtp_password" && field["secret"] == true)));
    let dir = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("pxe-bundle-{}", crate::random_hex::<16>().unwrap()));
    for (path, contents) in bundle(module_root()).unwrap() {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
    }
    assert!(bundle(&dir).is_ok());
    fs::write(dir.join("catalogue/docuseal/adapter.py"), "# modifié").unwrap();
    assert!(bundle(&dir)
        .unwrap_err()
        .to_string()
        .contains("catalogue/docuseal/adapter.py"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn applications_follow_the_supported_system_versions() {
    for (distro, version) in [
        ("debian", "13"),
        ("debian", "13.7.0"),
        ("ubuntu", "24.04.5"),
        ("ubuntu", "26.04"),
        ("fedora", "43"),
        ("fedora", "44"),
        ("fedora", "45"),
    ] {
        assert_eq!(unavailable(distro, version), None, "{distro} {version}");
    }
    for (distro, version) in [
        ("almalinux", "10"),
        ("rocky", "9"),
        ("centos", "10"),
        ("rhel", "9.6"),
    ] {
        assert!(unavailable(distro, version)
            .unwrap()
            .contains("Compose n’est pas disponible dans les dépôts officiels"));
    }
    assert!(unavailable("ubuntu", "22.04.5").is_some());
    assert!(unavailable("debian", "12.9").is_some());
    assert!(unavailable("ubuntu", "24.040").is_some());
    assert!(unavailable("fedora", "42")
        .unwrap()
        .contains("Docker et Compose des dépôts officiels de Fedora 43 à 45"));
}
