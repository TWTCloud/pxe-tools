// SPDX-License-Identifier: AGPL-3.0-only

mod netboot;
mod snapshots;

pub(super) use netboot::legacy_image_files;
pub(super) use snapshots::assigned_presets;
pub(crate) use snapshots::{
    advanced_defaults, dns_list, integer, partition_plan, snapshot_for_preset,
    snapshot_without_preset,
};

use crate::deployment_model::{SYSTEMS, VARIANT};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    path::Path,
};

pub fn network_settings(config: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let path = crate::configured_database(config).ok_or("Existing SQLite database required")?;
    let mut db = crate::connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "INSERT INTO settings(key,value) VALUES('wizard_completed','0')
         ON CONFLICT(key) DO NOTHING;
         INSERT INTO settings(key,value)
             SELECT 'pxe_ip', value FROM settings WHERE key='orchestrator_ip'
             ON CONFLICT(key) DO NOTHING;
         INSERT INTO settings(key,value)
             SELECT 'dhcp_proxy_enabled', CASE value WHEN 'proxy' THEN 'on' ELSE 'off' END
             FROM settings WHERE key='dhcp_mode'
             ON CONFLICT(key) DO NOTHING;",
    )?;
    for (key, variable) in [
        ("ansible_repo_url", "ANSIBLE_REPO_URL"),
        ("ansible_ssh_pubkey", "ANSIBLE_SSH_PUBKEY"),
    ] {
        let raw = std::env::var(variable).unwrap_or_default();
        let value = crate::php_trim(&raw);
        if value.is_empty() || raw == "0" {
            continue;
        }
        if crate::php_trim(&crate::setting(&tx, key)?).is_empty() {
            tx.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                rusqlite::params![key, value],
            )?;
        }
    }
    let public_key = crate::setting(&tx, "ansible_ssh_pubkey")?;
    let ansible = if public_key.is_empty() || public_key == "0" {
        "off"
    } else {
        "on"
    };
    tx.execute(
        "INSERT INTO settings(key,value) VALUES('ansible_enabled',?)
         ON CONFLICT(key) DO NOTHING",
        [ansible],
    )?;
    tx.commit()?;
    println!("Rust migrated network and optional Ansible settings, preserving explicit choices");
    Ok(())
}

const SCHEMA: &str = include_str!("../../app/db/schema.sqlite.sql");
pub fn upgrade(config: &Path, http: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    schema(config)?;
    let path = crate::configured_database(config).ok_or("Existing SQLite database required")?;
    crate::connect(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?
    .pragma_update(None, "journal_mode", "WAL")?;
    preset_network(config)?;
    assigned_presets(config)?;
    network_settings(config)?;
    image_metadata(config)?;
    legacy_image_files(config, http)?;
    preset_distributions(config)?;
    netboot::current_debian_images(config)
}

// Keep the historical ALTER defaults, including the legacy enabled root
// login. The current schema supplies the defaults for newly created databases.
const LEGACY_COLUMNS: &[(&str, &[(&str, &str)])] = &[
    (
        "application_installs",
        &[
            ("access_request_id", "INTEGER"),
            ("operation", "TEXT NOT NULL DEFAULT 'install'"),
            ("operation_id", "INTEGER"),
            ("update_version", "TEXT"),
            ("last_backup", "TEXT"),
            ("last_backup_at", "DATETIME"),
            ("release_id", "INTEGER REFERENCES application_releases(id)"),
            (
                "target_release_id",
                "INTEGER REFERENCES application_releases(id)",
            ),
            ("restore_from", "TEXT"),
            ("replaced_backup", "TEXT"),
            (
                "kept_version",
                "INTEGER NOT NULL DEFAULT 0 CHECK(kept_version IN (0, 1))",
            ),
            ("requested_by", "TEXT"),
            ("failed_step", "TEXT"),
            ("steps_json", "TEXT"),
        ],
    ),
    ("init_jobs", &[("updated_at", "DATETIME")]),
    (
        "users",
        &[
            (
                "is_admin",
                "INTEGER NOT NULL DEFAULT 0 CHECK(is_admin IN (0, 1))",
            ),
            (
                "enabled",
                "INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1))",
            ),
            (
                "permissions",
                "INTEGER NOT NULL DEFAULT 0 CHECK(permissions >= 0)",
            ),
            (
                "external",
                "INTEGER NOT NULL DEFAULT 0 CHECK(external IN (0, 1))",
            ),
            ("session_epoch", "INTEGER NOT NULL DEFAULT 0"),
            ("managed_password_hash", "TEXT"),
            // Après les colonnes que sa contrainte lit.
            (
                "service",
                "INTEGER NOT NULL DEFAULT 0 CHECK(service=0 OR (service=1 AND is_admin=0 AND external=0
                   AND password_hash='!' AND COALESCE(managed_password_hash,'!')='!'))",
            ),
        ],
    ),
    (
        "machines",
        &[
            ("root_password_hash", "TEXT"),
            ("root_password_encrypted", "BLOB"),
            ("root_password_kdf_salt", "BLOB"),
            ("root_password_nonce", "BLOB"),
            ("root_password_cipher", "TEXT"),
            ("boot_arch", "TEXT"),
            ("awaiting_action_until", "DATETIME"),
            ("auto_deploy", "INTEGER NOT NULL DEFAULT 0"),
            ("local_boot_source", "TEXT NOT NULL DEFAULT 'none'"),
        ],
    ),
    (
        "presets",
        &[
            ("advanced_config_json", "TEXT"),
            ("root_login_mode", "TEXT NOT NULL DEFAULT 'enabled'"),
            ("admin_user_fullname", "TEXT"),
            ("domain", "TEXT"),
            ("pre_wipe_mode", "TEXT NOT NULL DEFAULT 'aucun'"),
            ("version_full", "TEXT"),
            ("variant", "TEXT NOT NULL DEFAULT 'debian'"),
            ("admin_user_password_cipher", "TEXT"),
            ("codename", "TEXT"),
            ("based_on_machine_id", "INTEGER"),
            ("hostname_pattern", "TEXT"),
            ("hostname_random", "INTEGER NOT NULL DEFAULT 0"),
            ("pre_wipe_mode_json", "TEXT"),
        ],
    ),
    (
        "os_images",
        &[
            ("firmware_url", "TEXT"),
            ("size_bytes", "INTEGER"),
            ("error_msg", "TEXT"),
            ("progress_percent", "INTEGER NOT NULL DEFAULT 0"),
            ("message", "TEXT"),
            ("updated_at", "DATETIME"),
            ("minor_version", "TEXT"),
            ("channel", "TEXT"),
            ("codename", "TEXT"),
            ("major", "INTEGER"),
            ("version_full", "TEXT"),
            ("iso_url", "TEXT"),
            ("extract_method", "TEXT NOT NULL DEFAULT 'direct'"),
        ],
    ),
    (
        "discoveries",
        &[("action_id", "INTEGER REFERENCES actions(id)")],
    ),
    (
        "installations",
        &[
            ("action_id", "INTEGER REFERENCES actions(id)"),
            ("install_log", "TEXT"),
        ],
    ),
    (
        "machine_events",
        &[
            ("action_id", "INTEGER REFERENCES actions(id)"),
            ("checkpoint", "TEXT"),
            ("request_id", "TEXT"),
        ],
    ),
    (
        "wipes",
        &[
            ("action_id", "INTEGER REFERENCES actions(id)"),
            ("chain_install_config_json", "TEXT"),
        ],
    ),
    (
        "disk_tests",
        &[
            ("action_id", "INTEGER REFERENCES actions(id)"),
            ("progress_json", "TEXT"),
            ("in_session", "INTEGER NOT NULL DEFAULT 0"),
        ],
    ),
];

pub fn schema(config: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let path = crate::configured_database(config).ok_or("Existing SQLite database required")?;
    let mut db = crate::connect(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_upgrade_compatibility(&tx)?;
    let mut initialize_local_boot = false;
    for (table, additions) in LEGACY_COLUMNS {
        // Missing tables are handled by the embedded current schema below.
        let mut prepare = tx.prepare("SELECT name FROM pragma_table_info(?1)")?;
        let columns = prepare
            .query_map([table], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        if columns.is_empty() {
            continue;
        }
        for (column, declaration) in *additions {
            if !columns.contains(*column) {
                tx.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"),
                    [],
                )?;
                if *table == "users" && *column == "is_admin" {
                    tx.execute("UPDATE users SET is_admin=1", [])?;
                }
                initialize_local_boot |= *table == "machines" && *column == "local_boot_source";
            }
        }
    }
    tx.execute_batch(SCHEMA)?;
    crate::applications::follow_installed_module(&tx)?;
    if initialize_local_boot {
        tx.execute(
            "UPDATE machines SET local_boot_source='pxe'
             WHERE status IN ('installed','provisioned') AND EXISTS(
                 SELECT 1 FROM installations i WHERE i.machine_id=machines.id AND i.install_status='success'
             )",
            [],
        )?;
    }
    tx.commit()?;
    println!("Rust applied the SQLite schema evolution");
    Ok(())
}

fn check_upgrade_compatibility(db: &Connection) -> Result<(), Box<dyn Error + Send + Sync>> {
    for (table, column) in [
        ("presets", "static_cidr"),
        ("machines", "install_config_json"),
    ] {
        let found: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
            [table, column],
            |row| row.get(0),
        )?;
        if !found {
            return Err(format!("Migration refusée : colonne {table}.{column} absente.").into());
        }
    }
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('presets') WHERE name IN ('partition_target_disk','partition_lvm_vg'))",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Err("Migration refusée : colonnes historiques de partition à examiner.".into());
    }
    let mut presets = db.prepare("SELECT partition_mode,partition_custom_json FROM presets")?;
    let mut rows = presets.query([])?;
    while let Some(row) = rows.next()? {
        let mode: Option<String> = row.get(0)?;
        let layout: Option<String> = row.get(1)?;
        if legacy_partition_mode(mode.as_deref()) || layout.as_deref().is_some_and(legacy_layout) {
            return Err("Migration refusée : recette de partition historique à examiner.".into());
        }
    }

    let mut machines = db.prepare(
        "SELECT install_config_json FROM machines WHERE install_config_json IS NOT NULL",
    )?;
    let mut rows = machines.query([])?;
    while let Some(row) = rows.next()? {
        let snapshot: String = row.get(0)?;
        let Ok(snapshot) = serde_json::from_str::<Value>(&snapshot) else {
            continue;
        };
        let layout = &snapshot["partition_custom_json"];
        if legacy_partition_mode(snapshot["partition_mode"].as_str())
            || layout.as_str().is_some_and(legacy_layout)
            || list_layout(layout)
        {
            return Err("Migration refusée : configuration machine historique à examiner.".into());
        }
    }

    let sensitive: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key IN ('ansible_vault_password','ansible_vault_applied_hash'))",
        [],
        |row| row.get(0),
    )?;
    if sensitive {
        return Err("Migration refusée : anciennes données sensibles à traiter séparément.".into());
    }
    let unknown_dhcp: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key='dhcp_mode' AND (value IS NULL OR value NOT IN ('proxy','tftp_only')))",
        [],
        |row| row.get(0),
    )?;
    if unknown_dhcp {
        return Err("Migration refusée : ancien mode réseau non reconnu.".into());
    }

    let supported: HashSet<_> = SCHEMA
        .lines()
        .filter_map(|line| {
            line.trim_start()
                .strip_prefix("CREATE TABLE IF NOT EXISTS ")
        })
        .filter_map(|definition| definition.split_ascii_whitespace().next())
        .collect();
    let mut tables = db.prepare(
        "SELECT name FROM sqlite_schema WHERE type='table' AND substr(name,1,7)<>'sqlite_'",
    )?;
    let mut rows = tables.query([])?;
    while let Some(row) = rows.next()? {
        let table: String = row.get(0)?;
        if supported.contains(table.as_str()) {
            continue;
        }
        let quoted = table.replace('"', "\"\"");
        let populated = db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{quoted}\")"),
            [],
            |row| row.get::<_, bool>(0),
        );
        if !matches!(populated, Ok(false)) {
            return Err("Migration refusée : données externes ou tables non reconnues à examiner séparément.".into());
        }
    }
    Ok(())
}

fn legacy_partition_mode(mode: Option<&str>) -> bool {
    matches!(
        mode,
        Some("atomic_lvm" | "home_separate" | "var_separate" | "encrypted")
    )
}

fn legacy_layout(raw: &str) -> bool {
    serde_json::from_str(raw).is_ok_and(|value| list_layout(&value))
}

fn list_layout(value: &Value) -> bool {
    match value {
        Value::Array(_) => true,
        // PHP decodes objects with sequential numeric keys as lists.
        Value::Object(fields) => fields
            .keys()
            .enumerate()
            .all(|(index, key)| key == &index.to_string()),
        _ => false,
    }
}

pub fn preset_network(config: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let path = crate::configured_database(config).ok_or("Existing SQLite database required")?;
    let mut db = crate::connect(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut updates = Vec::new();
    {
        let mut presets = tx.prepare(
            "SELECT id,static_netmask,static_cidr IS NULL,static_dns FROM presets
                                      WHERE (static_cidr IS NULL AND static_netmask IS NOT NULL)
                                         OR (static_dns IS NOT NULL AND static_dns<>'')",
        )?;
        let mut rows = presets.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let mask: Option<String> = row.get(1)?;
            let missing_cidr: bool = row.get(2)?;
            let raw: Option<String> = row.get(3)?;
            let cidr = if missing_cidr {
                mask.as_deref().and_then(legacy_netmask)
            } else {
                None
            };
            let dns = raw
                .as_deref()
                .filter(|value| !value.is_empty())
                .and_then(legacy_dns);
            if cidr.is_some() || dns.is_some() {
                updates.push((cidr, dns, id));
            }
        }
    }
    let updated = updates.len();
    for (cidr, dns, id) in updates {
        tx.execute(
            "UPDATE presets SET static_cidr=COALESCE(?1,static_cidr),static_dns=COALESCE(?2,static_dns) WHERE id=?3",
            rusqlite::params![cidr,dns,id],
        )?;
    }
    tx.commit()?;
    println!("Rust normalized legacy network settings for {updated} preset(s)");
    Ok(())
}

fn legacy_netmask(value: &str) -> Option<u32> {
    let address = crate::php_trim(value).parse::<std::net::Ipv4Addr>().ok()?;
    let mask = u32::from(address);
    (mask.leading_ones() == mask.count_ones()).then_some(mask.count_ones())
}

fn legacy_dns(value: &str) -> Option<String> {
    if matches!(
        serde_json::from_str::<serde_json::Value>(value),
        Ok(serde_json::Value::Object(_) | serde_json::Value::Array(_))
    ) {
        return None;
    }
    let list: Vec<_> = value
        .split(|character: char| {
            matches!(character, ',' | '\x0b') || character.is_ascii_whitespace()
        })
        .map(crate::php_trim)
        .filter(|item| !item.is_empty())
        .collect();
    serde_json::to_string(&list).ok()
}

pub fn preset_distributions(config: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let path = crate::configured_database(config).ok_or("Existing SQLite database required")?;
    let mut db = crate::connect(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut names: HashSet<_> = ["debian", "ubuntu", "rocky", "almalinux", "fedora", "centos"]
        .map(str::to_owned)
        .into_iter()
        .collect();
    let mut aliases = HashMap::new();
    {
        let mut catalog = tx.prepare("SELECT DISTINCT codename,distro FROM catalog_entries")?;
        let mut rows = catalog.query([])?;
        while let Some(row) = rows.next()? {
            let codename: Option<String> = row.get(0)?;
            let distro: String = row.get(1)?;
            names.insert(distro.to_ascii_lowercase());
            if let Some(codename) = codename.filter(|value| !value.is_empty()) {
                aliases.insert(codename.to_ascii_lowercase(), distro);
            }
        }
    }
    // Jusqu’à la bêta 72, ces modèles étaient pris pour d’anciens modèles Debian.
    let mut restored = 0;
    for (system, _) in SYSTEMS.iter().filter(|(system, _)| *system != "debian") {
        restored += tx.execute(
            "UPDATE presets SET distro=?1,codename=NULL WHERE variant=?2 AND distro='debian' AND codename=?1",
            rusqlite::params![system, VARIANT],
        )?;
    }
    let mut updates = Vec::new();
    {
        // Les modèles des autres systèmes n’ont pas de nom de version Debian à retrouver.
        let mut presets = tx.prepare(
            "SELECT id,distro FROM presets WHERE variant<>?1 AND (codename IS NULL OR codename='')",
        )?;
        let mut rows = presets.query([VARIANT])?;
        while let Some(row) = rows.next()? {
            let distro: String = row.get(1)?;
            let codename = crate::php_trim(&distro).to_ascii_lowercase();
            if !names.contains(&codename) {
                updates.push((row.get::<_, i64>(0)?, codename));
            }
        }
    }
    for (id, codename) in &updates {
        let distro = aliases
            .get(codename)
            .map(String::as_str)
            .unwrap_or("debian");
        tx.execute(
            "UPDATE presets SET distro=?1,codename=?2 WHERE id=?3",
            rusqlite::params![distro, codename, id],
        )?;
    }
    tx.commit()?;
    println!(
        "Rust normalized the distribution of {} preset(s), restored {restored}",
        updates.len()
    );
    Ok(())
}

pub fn image_metadata(config: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let path = crate::configured_database(config).ok_or("Existing SQLite database required")?;
    let mut db = crate::connect(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Classify the codenames assigned to Debian images in the pre-v2 catalog.
    for release in crate::catalog::DEBIAN_RELEASES {
        let (major, codename, channel) = (release.major, release.codename, release.channel);
        tx.execute(
            "UPDATE os_images SET codename=?1,major=?2
             WHERE distro='debian' AND version=?1 AND (codename IS NULL OR codename='')",
            rusqlite::params![codename, major],
        )?;
        tx.execute(
            "UPDATE os_images SET channel=?1
             WHERE distro='debian' AND version=?2 AND (channel IS NULL OR channel='')",
            rusqlite::params![channel, codename],
        )?;
    }
    tx.execute(
        "UPDATE os_images SET version_full=minor_version
         WHERE distro='debian' AND COALESCE(minor_version,'')<>'' AND COALESCE(version_full,'')=''",
        [],
    )?;
    tx.commit()?;
    println!("Rust backfilled historical Debian image metadata");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_database(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let directory = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("pxe-tools-{name}-{}", crate::random_hex::<8>().unwrap()));
        std::fs::create_dir(&directory).unwrap();
        let database = directory.join("pxe.sqlite");
        let config = directory.join("db.conf");
        std::fs::write(
            &config,
            serde_json::json!({"driver": "sqlite", "path": database}).to_string(),
        )
        .unwrap();
        (directory, database, config)
    }

    #[test]
    fn keeps_the_models_of_other_systems_and_restores_those_taken_for_debian() {
        let (directory, database, config) = test_database("distributions");
        let db = Connection::open(&database).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO presets(name,distro,codename,variant,admin_user_login) VALUES
               ('ancien','trixie',NULL,'debian','technique'),
               ('debian','debian','trixie','debian','technique'),
               ('windows','windows',NULL,'netboot',''),
               ('rhel','rhel',NULL,'netboot','technique'),
               ('proxmox','proxmox','','netboot','root'),
               ('fedora','fedora',NULL,'netboot','technique'),
               ('transformé','debian','windows','netboot','');",
        )
        .unwrap();
        drop(db);

        preset_distributions(&config).unwrap();
        preset_distributions(&config).unwrap();

        let db = Connection::open(&database).unwrap();
        let models: Vec<(String, String, String)> = db
            .prepare("SELECT name,distro,COALESCE(codename,'') FROM presets ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let expected = [
            ("ancien", "debian", "trixie"),
            ("debian", "debian", "trixie"),
            ("windows", "windows", ""),
            ("rhel", "rhel", ""),
            ("proxmox", "proxmox", ""),
            ("fedora", "fedora", ""),
            ("transformé", "windows", ""),
        ]
        .map(|(name, distro, codename)| (name.to_owned(), distro.to_owned(), codename.to_owned()));
        assert_eq!(models, expected);
        drop(db);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn upgrades_machine_events_with_a_unique_checkpoint_key() {
        let (directory, database, config) = test_database("migration");
        let db = Connection::open(&database).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(
            "DROP INDEX idx_machine_events_request;
             ALTER TABLE machine_events DROP COLUMN request_id;
             INSERT INTO machines(id, mac) VALUES (1, '02:00:00:00:00:01');
             INSERT INTO actions(id, machine_id, type, token) VALUES (7, 1, 'install_only', 'token');
             INSERT INTO machine_events(machine_id, message) VALUES (1, 'before upgrade');",
        )
        .unwrap();
        drop(db);

        schema(&config).unwrap();
        schema(&config).unwrap();

        let db = Connection::open(&database).unwrap();
        let insert = "INSERT INTO machine_events(machine_id, message, action_id, request_id)
                      VALUES (1, 'checkpoint', 7, 'key')";
        db.execute(insert, []).unwrap();
        assert!(db.execute(insert, []).is_err());
        let events: i64 = db
            .query_row("SELECT COUNT(*) FROM machine_events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(events, 2);
        drop(db);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
