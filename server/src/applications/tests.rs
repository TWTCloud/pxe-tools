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
    let app = catalogue(&tx, module_root())?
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
            actor: "technique",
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
    let (before, tail) = SCHEMA.split_once("-- Catalogue signé reçu").unwrap();
    let (_, tail) = tail
        .split_once("CREATE TABLE IF NOT EXISTS application_installs")
        .unwrap();
    let (installs, tail) = tail
        .split_once("CREATE TABLE IF NOT EXISTS application_history")
        .unwrap();
    let (_, after) = tail.split_once("CREATE TABLE IF NOT EXISTS wipes").unwrap();
    let installs: String = installs
        .lines()
        .filter(|line| {
            ![
                "access_request_id",
                "operation ",
                "operation_id",
                "update_version",
                "last_backup",
                "release_id",
                "target_release_id",
                "restore_from",
                "replaced_backup",
                "kept_version",
                "requested_by",
                "failed_step",
                "steps_json",
            ]
            .iter()
            .any(|name| line.trim_start().starts_with(name))
        })
        .collect::<Vec<_>>()
        .join("\n");
    db.execute_batch(&format!(
        "{before}CREATE TABLE IF NOT EXISTS application_installs{installs}
         CREATE TABLE IF NOT EXISTS wipes{after}"
    ))
    .unwrap();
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
    crate::migrations::schema(&config).unwrap();
    let kept = detail(&db, module_root(), 10).unwrap().unwrap();
    assert_eq!(kept["operation"], "install");
    assert_eq!(kept["version"], "1.2.3");
    assert_eq!(kept["kept"], false);
    assert_eq!(kept["available"], Value::Null);
    assert_eq!(kept["previous"], json!([]));
    assert_eq!(kept["history"], json!([]));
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
    assert!(retry(&db, module_root(), second, "technique").unwrap());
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
    let apps = catalogue(&setup(), module_root()).unwrap();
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
    for (path, contents) in installed_bundle(module_root()).unwrap() {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
    }
    assert!(installed_bundle(&dir).is_ok());
    fs::write(dir.join("catalogue/docuseal/adapter.py"), "# modifié").unwrap();
    assert!(installed_bundle(&dir)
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

/// Receives a catalogue as the updater stores it, with one more Umami version.
fn receive(db: &Connection, change: impl Fn(&mut Value)) {
    let files: std::collections::BTreeMap<String, String> = installed_bundle(module_root())
        .unwrap()
        .into_iter()
        .filter(|(name, _)| name.starts_with("catalogue/"))
        .map(|(name, text)| {
            if name != "catalogue/umami/application.json" {
                return (name, text);
            }
            let mut manifest = serde_json::from_str(&text).unwrap();
            change(&mut manifest);
            (name, manifest.to_string())
        })
        .collect();
    let text = serde_json::to_string(&files).unwrap();
    db.execute(
        "INSERT INTO application_catalogue(id,version,digest,files_json,read_at)
         VALUES(1,'9.9.9',?1,?2,CURRENT_TIMESTAMP) ON CONFLICT(id) DO UPDATE SET
         version=excluded.version,digest=excluded.digest,files_json=excluded.files_json",
        [digest(text.as_bytes()), text],
    )
    .unwrap();
}

fn next_umami(data_compatible_from: Option<&'static str>) -> impl Fn(&mut Value) {
    move |manifest| {
        manifest["version"] = json!("3.6.0");
        manifest["images"]["web"]["3.6.0"] = json!(format!(
            "example.test/umami:3.6.0@sha256:{}",
            "a".repeat(64)
        ));
        manifest["releases"]["3.6.0"] = json!({"published":"2026-12-30",
            "notes":{"fr":["Exemple"],"en":["Example"]}});
        if let Some(version) = data_compatible_from {
            manifest["releases"]["3.6.0"]["data_compatible_from"] = json!(version);
        }
    }
}

fn umami(db: &mut Connection) -> i64 {
    let id = schedule(db, Target::Remote(9), "umami", json!({})).unwrap();
    assert_eq!(claim(db).unwrap(), Some(id));
    db.execute(
        "UPDATE application_installs SET status='success',address='https://example.test'",
        [],
    )
    .unwrap();
    id
}

/// What the worker records when an update, or a return, has succeeded.
fn succeed(db: &mut Connection, id: i64, backup: &str) {
    assert_eq!(claim(db).unwrap(), Some(id));
    db.execute(
        "UPDATE application_installs SET status='success',version=COALESCE(update_version,version),
         release_id=COALESCE(target_release_id,release_id),replaced_backup=?2 WHERE id=?1",
        params![id, backup],
    )
    .unwrap();
}

fn queue(db: &Connection, id: i64, change: &Change<'_>) -> bool {
    queue_operation(db, module_root(), id, change, -1, "technique").unwrap()
}

fn manifest_of(files: &Files, name: &str) -> Value {
    let path = format!("catalogue/{name}/application.json");
    let (_, text) = files.iter().find(|(name, _)| *name == path).unwrap();
    serde_json::from_str(text).unwrap()
}

#[test]
fn a_received_catalogue_announces_versions_without_replacing_the_engine() {
    let mut db = setup();
    let id = umami(&mut db);
    assert_eq!(
        detail(&db, module_root(), id).unwrap().unwrap()["available"],
        Value::Null
    );
    receive(&db, next_umami(Some("3.5.0")));
    let available = detail(&db, module_root(), id).unwrap().unwrap()["available"].clone();
    assert_eq!(available["version"], "3.6.0");
    assert_eq!(available["changes_data"], false);
    assert_eq!(available["notes"]["fr"], json!(["Exemple"]));
    let engine = |files: Files| {
        files
            .into_iter()
            .filter(|(name, _)| !name.starts_with("catalogue/"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        engine(bundle(&db, module_root()).unwrap()),
        engine(installed_bundle(module_root()).unwrap())
    );
    receive(&db, next_umami(None));
    assert_eq!(
        overview(&db, module_root()).unwrap()[0]["available"]["changes_data"],
        true
    );
}

#[test]
fn an_altered_catalogue_is_ignored_and_an_altered_release_launches_nothing() {
    let mut db = setup();
    let id = umami(&mut db);
    receive(&db, next_umami(None));
    db.execute(
        "UPDATE application_catalogue SET files_json=replace(files_json,'3.6.0','3.7.0')",
        [],
    )
    .unwrap();
    assert!(releases::received(&db).unwrap().is_none());
    assert!(!queue(&db, id, &Change::Update("3.7.0")));

    receive(&db, next_umami(None));
    let outside = r#"{"common/manage.py":"print()"}"#;
    db.execute(
        "UPDATE application_catalogue SET files_json=?1,digest=?2",
        [outside, &digest(outside.as_bytes())],
    )
    .unwrap();
    assert!(releases::received(&db).unwrap().is_none());

    receive(&db, next_umami(None));
    assert!(queue(&db, id, &Change::Update("3.6.0")));
    db.execute(
        "UPDATE application_releases SET files_json=replace(files_json,'example.test','autre.test')",
        [],
    )
    .unwrap();
    assert!(operation_bundle(&db, module_root(), id).is_err());
}

#[test]
fn a_new_module_drops_the_catalogue_received_by_the_former_one() {
    let db = setup();
    follow_installed_module(&db).unwrap();
    receive(&db, next_umami(None));
    follow_installed_module(&db).unwrap();
    assert!(releases::received(&db).unwrap().is_some());
    db.execute("UPDATE application_catalogue SET engine='ancien'", [])
        .unwrap();
    follow_installed_module(&db).unwrap();
    assert!(releases::received(&db).unwrap().is_none());
}

#[test]
fn an_update_keeps_its_release_when_the_catalogue_changes_afterwards() {
    let mut db = setup();
    let id = umami(&mut db);
    receive(&db, next_umami(None));
    assert!(queue(&db, id, &Change::Update("3.6.0")));
    receive(&db, |manifest| manifest["version"] = json!("3.5.1"));
    let files = operation_bundle(&db, module_root(), id).unwrap();
    assert_eq!(manifest_of(&files, "umami")["version"], "3.6.0");
    succeed(&mut db, id, "/sauvegarde-3.5.1.tar");
    // The catalogue no longer knows this version: its release still runs every later operation.
    assert!(queue(&db, id, &Change::Backup));
    let files = operation_bundle(&db, module_root(), id).unwrap();
    assert!(manifest_of(&files, "umami")["images"]["web"]
        .get("3.6.0")
        .is_some());
}

#[test]
fn a_return_keeps_the_data_only_when_every_version_since_allows_it() {
    let mut db = setup();
    let id = umami(&mut db);
    assert!(previous_versions(&db, id).unwrap().is_empty());
    receive(&db, next_umami(Some("3.5.0")));
    assert!(queue(&db, id, &Change::Update("3.6.0")));
    succeed(&mut db, id, "/sauvegarde-3.5.1.tar");
    let previous = previous_versions(&db, id).unwrap();
    assert_eq!(previous.len(), 1);
    assert_eq!(previous[0].version, "3.5.1");
    assert!(previous[0].keeps_data);
    assert!(queue(&db, id, &Change::Rollback("3.5.1")));
    succeed(&mut db, id, "/sauvegarde-3.6.0.tar");
    assert!(previous_versions(&db, id).unwrap().is_empty());

    // The same version now changes the data.
    receive(&db, next_umami(None));
    assert!(queue(&db, id, &Change::Update("3.6.0")));
    succeed(&mut db, id, "/sauvegarde-bis-3.5.1.tar");
    let previous = previous_versions(&db, id).unwrap();
    assert_eq!(previous.len(), 1);
    assert!(!previous[0].keeps_data);
    assert_eq!(
        previous[0].backup.as_deref(),
        Some("/sauvegarde-bis-3.5.1.tar")
    );
}

#[test]
fn a_kept_version_refuses_updates_and_a_failure_starts_nothing_else() {
    let mut db = setup();
    let id = umami(&mut db);
    receive(&db, next_umami(None));
    assert!(keep(&db, id, true, "technique").unwrap());
    assert!(!keep(&db, id, true, "technique").unwrap());
    assert!(!queue(&db, id, &Change::Update("3.6.0")));
    assert!(queue(&db, id, &Change::Backup));
    assert_eq!(claim(&mut db).unwrap(), Some(id));
    fail(&db, id, "Échec de test.").unwrap();
    assert!(keep(&db, id, false, "technique").unwrap());

    assert!(queue(&db, id, &Change::Update("3.6.0")));
    assert_eq!(claim(&mut db).unwrap(), Some(id));
    db.execute(
        "UPDATE application_installs SET failed_step='controle',step='retour',step_status='ok'",
        [],
    )
    .unwrap();
    fail(&db, id, "L’application ne répond pas.").unwrap();
    assert_eq!(claim(&mut db).unwrap(), None);
    let app = detail(&db, module_root(), id).unwrap().unwrap();
    assert_eq!(app["version"], "3.5.1");
    assert_eq!(app["target_version"], "3.6.0");
    assert_eq!(app["available"]["version"], "3.6.0");
    let last = &app["history"][0];
    assert_eq!(last["status"], "failed");
    assert_eq!(last["from_version"], "3.5.1");
    assert_eq!(last["to_version"], "3.6.0");
    assert_eq!(last["failed_step"], "controle");
    assert_eq!(last["recovery"], "ok");
    assert_eq!(last["actor"], "technique");
    assert_eq!(
        app["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["operation"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["update", "release", "backup", "keep", "install"]
    );
}

#[test]
fn nextcloud_never_skips_a_major_version() {
    let files = installed_bundle(module_root()).unwrap();
    let next = |version| available(&files, "nextcloud", version).unwrap();
    assert_eq!(next("33.0.12").unwrap()["version"], "34.0.7");
    assert!(next("34.0.7").is_none());
    assert_eq!(next("32.0.1").unwrap()["version"], "33.0.12");
}
