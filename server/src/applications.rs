// SPDX-License-Identifier: AGPL-3.0-only

mod releases;

pub(crate) use releases::{
    available, catalogue_status, detail, follow_installed_module, keep, operation_bundle, overview,
    previous_versions,
};

use crate::{instance_secrets, setting};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use zeroize::Zeroizing;

type Outcome<T> = Result<T, Box<dyn Error + Send + Sync>>;
pub(crate) const ROOT: &str = "/usr/share/pxe-tools/applications";
const FILES: &str = include_str!("../../modules/applications/files.sha256");

pub(crate) type Files = Vec<(String, String)>;

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Only the verified bytes are sent to the worker. Ansible never opens the installed tree.
pub(crate) fn installed_bundle(root: &Path) -> Outcome<Files> {
    FILES
        .lines()
        .map(|line| {
            let (expected, name) = line
                .split_once("  ")
                .expect("compiled applications file list");
            let refused =
                || io::Error::other(format!("Fichier d’application absent ou modifié : {name}."));
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(root.join(name))
                .map_err(|_| refused())?;
            if !file.metadata()?.is_file() {
                return Err(refused().into());
            }
            let mut bytes = Vec::new();
            file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > 1024 * 1024 {
                return Err(refused().into());
            }
            if digest(&bytes) != expected {
                return Err(refused().into());
            }
            Ok((name.to_owned(), String::from_utf8(bytes)?))
        })
        .collect()
}

/// The installed engine with the most recent catalogue. A received catalogue never replaces the engine.
pub(crate) fn bundle(db: &Connection, root: &Path) -> Outcome<Files> {
    let mut files = installed_bundle(root)?;
    if let Some(received) = releases::received(db)? {
        files.retain(|(name, _)| !name.starts_with("catalogue/"));
        files.extend(received);
    }
    Ok(files)
}

fn manifests(files: &Files) -> Outcome<Vec<Value>> {
    files
        .iter()
        .filter(|(name, _)| name.starts_with("catalogue/") && name.ends_with("/application.json"))
        .map(|(_, text)| Ok(serde_json::from_str(text)?))
        .collect()
}

pub(crate) fn catalogue(db: &Connection, root: &Path) -> Outcome<Vec<Value>> {
    manifests(&bundle(db, root)?)
}

pub(crate) enum Target {
    Machine { id: i64, action: i64 },
    Remote(i64),
}

pub(crate) struct Request<'a> {
    pub(crate) target: Target,
    pub(crate) application: &'a str,
    pub(crate) version: Option<&'a str>,
    pub(crate) settings: &'a Map<String, Value>,
    pub(crate) facade: &'a Value,
    pub(crate) actor: &'a str,
}

#[derive(Debug)]
pub(crate) struct Invalid(pub(crate) &'static str, pub(crate) &'static str);

impl std::fmt::Display for Invalid {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.1)
    }
}

impl Error for Invalid {}

pub(crate) fn unavailable(distro: &str, version: &str) -> Option<&'static str> {
    let systems: Value = serde_json::from_str(include_str!(
        "../../modules/applications/application.schema.json"
    ))
    .expect("compiled applications systems");
    let version = if distro == "debian" {
        version.split('.').next().unwrap_or_default()
    } else {
        version
    };
    if systems["x-supported-systems"][distro]
        .as_array()
        .is_some_and(|versions| {
            versions.iter().filter_map(Value::as_str).any(|base| {
                version == base
                    || (distro == "ubuntu"
                        && version
                            .strip_prefix(base)
                            .is_some_and(|suffix| suffix.starts_with('.')))
            })
        })
    {
        return None;
    }
    Some(match distro {
        "debian" => "Choisissez Debian 13 pour installer des applications.",
        "almalinux" | "rocky" | "centos" | "rhel" =>
            "Compose n’est pas disponible dans les dépôts officiels de ce système. Vous pouvez choisir un playbook Ansible.",
        "ubuntu" => "Les applications demandent Ubuntu 24.04 ou 26.04. Vous pouvez choisir un playbook Ansible.",
        "fedora" => "Le module Applications utilise Docker et Compose des dépôts officiels de Fedora 43 à 45. Vous pouvez choisir un playbook Ansible.",
        _ => "Le module Applications ne prend pas en charge ce système.",
    })
}

pub(crate) fn machine_unavailable(
    db: &Connection,
    id: i64,
) -> rusqlite::Result<Option<&'static str>> {
    let config: Option<String> = db
        .query_row(
            "SELECT install_config_json FROM machines WHERE id=?1",
            [id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let config: Value = config
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let version = config["version_full"].as_str().unwrap_or_default();
    Ok(match config["distro"].as_str() {
        Some("trixie") | None => None,
        Some(distro) => unavailable(distro, version),
    })
}

/// The caller may queue applications in the same transaction as the OS installation.
pub(crate) fn enqueue(tx: &Transaction<'_>, root: &Path, request: &Request<'_>) -> Outcome<i64> {
    if setting(tx, "ansible_enabled")? != "on" {
        return Err("Activez le module Ansible avant de programmer une application.".into());
    }
    if let Target::Machine { id, .. } = request.target {
        if let Some(reason) = machine_unavailable(tx, id)? {
            return Err(Invalid("applications", reason).into());
        }
    }
    let files = bundle(tx, root)?;
    let manifest = manifests(&files)?
        .into_iter()
        .find(|app| app["id"] == request.application)
        .ok_or(Invalid(
            "application",
            "Choisissez une application du catalogue.",
        ))?;
    let version = request
        .version
        .or_else(|| manifest["version"].as_str())
        .filter(|version| manifest["images"]["web"].get(version).is_some())
        .ok_or(Invalid("version", "Choisissez une version du catalogue."))?;
    let fields = manifest["fields"]
        .as_array()
        .ok_or("Catalogue illisible.")?;
    for field in fields {
        let name = field["name"].as_str().ok_or("Catalogue illisible.")?;
        let value = request.settings.get(name).unwrap_or(&field["default"]);
        let valid = match field["type"].as_str() {
            _ if value.is_null() => field["required"] == false,
            Some("string" | "hostname" | "email") => {
                value.as_str().is_some_and(|text| !text.trim().is_empty())
            }
            Some("integer") => value.as_i64().is_some_and(|n| {
                field["min"].as_i64().is_none_or(|min| n >= min)
                    && field["max"].as_i64().is_none_or(|max| n <= max)
            }),
            Some("boolean") => value.is_boolean(),
            Some("select") => field["choices"]
                .as_array()
                .is_some_and(|choices| choices.contains(value)),
            Some("list") => value.as_array().is_some_and(|items| {
                field["choices"].as_array().is_some_and(|choices| {
                    items.iter().enumerate().all(|(index, item)| {
                        choices.contains(item) && !items[..index].contains(item)
                    })
                })
            }),
            _ => false,
        };
        if !valid {
            return Err(Invalid(
                "settings",
                "Vérifiez les champs obligatoires, les types et les valeurs du catalogue.",
            )
            .into());
        }
    }
    let facade = request
        .facade
        .as_object()
        .filter(|fields| {
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "mode" | "bind"))
        })
        .ok_or(Invalid("facade", "Vérifiez les réglages de la façade."))?;
    let has_bind = facade.get("bind").is_some_and(|bind| !bind.is_null());
    let valid_bind = facade
        .get("bind")
        .and_then(Value::as_str)
        .is_some_and(|bind| bind.parse::<std::net::Ipv4Addr>().is_ok());
    if !match facade.get("mode").and_then(Value::as_str) {
        Some("public") => !has_bind,
        Some("lan") => valid_bind,
        Some("behind") => !has_bind || valid_bind,
        _ => false,
    } {
        return Err(Invalid("facade", "Vérifiez les réglages de la façade.").into());
    }
    let mut settings = Map::new();
    let mut secrets = Map::new();
    for (name, value) in request.settings {
        let field = fields
            .iter()
            .find(|field| field["name"] == *name)
            .ok_or(Invalid(
                "settings",
                "Les réglages contiennent un champ inconnu.",
            ))?;
        if field["secret"] == true {
            secrets.insert(name.clone(), value.clone());
        } else {
            settings.insert(name.clone(), value.clone());
        }
    }
    let cipher = if secrets.is_empty() {
        None
    } else {
        Some(instance_secrets::seal(&Zeroizing::new(
            serde_json::to_vec(&secrets)?,
        ))?)
    };
    let (machine, action, remote, fingerprint) = match request.target {
        Target::Machine { id, action } => {
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM actions WHERE id=?2 AND machine_id=?1
                 AND type IN ('install_only','reinstall') AND status<>'cancelled')",
                params![id, action],
                |row| row.get::<_, bool>(0),
            )? {
                return Err("Choisissez une installation système de cette machine.".into());
            }
            (Some(id), Some(action), None, None)
        }
        Target::Remote(id) => {
            let fingerprint: String = tx.query_row(
                "SELECT fingerprint FROM remote_hosts WHERE id=?1 AND state='ready' AND fingerprint IS NOT NULL",
                [id], |row| row.get(0),
            ).optional()?.ok_or("Vérifiez d’abord l’identité du serveur distant.")?;
            (None, None, Some(id), Some(fingerprint))
        }
    };
    let release = releases::pin(tx, &files, request.application, version)?;
    tx.query_row(
        "INSERT INTO application_installs(machine_id,machine_action_id,remote_host_id,remote_fingerprint,
         application,version,settings_json,settings_cipher,facade_json,release_id,requested_by)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT DO NOTHING RETURNING id",
        params![machine, action, remote, fingerprint, request.application, version, serde_json::to_string(&settings)?,
                cipher, serde_json::to_string(request.facade)?, release, request.actor],
        |row| row.get(0),
    ).optional()?.ok_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists,
        "Cette application est déjà programmée pour cette cible.").into())
}

/// Takes the files of the current catalogue again: the first attempt may have failed because of them.
pub(crate) fn retry(db: &Connection, root: &Path, id: i64, actor: &str) -> Outcome<bool> {
    let Some((application, version)) = db
        .query_row(
            "SELECT application,version FROM application_installs WHERE id=?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(false);
    };
    let files = bundle(db, root)?;
    let release = if offers(&manifests(&files)?, &application, &version) {
        Some(releases::pin(db, &files, &application, &version)?)
    } else {
        None
    };
    Ok(db.execute(
        "UPDATE application_installs SET status='pending',reason=NULL,step=NULL,step_status=NULL,
         failed_step=NULL,steps_json=NULL,replaced_backup=NULL,requested_by=?3,
         release_id=COALESCE(?2,release_id),
         started_at=NULL,ended_at=NULL,updated_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND operation='install' AND status IN ('failed','interrupted')",
        params![id, release, actor],
    )? == 1)
}

fn offers(apps: &[Value], application: &str, version: &str) -> bool {
    apps.iter()
        .any(|app| app["id"] == application && app["images"]["web"].get(version).is_some())
}

const SUMMARY: &str =
    "SELECT json_object('id',id,'machine_id',machine_id,'machine_action_id',machine_action_id,
         'remote_host_id',remote_host_id,'application',application,'version',version,'address',address,
         'settings',json(settings_json),'facade',json(facade_json),'step',step,'step_status',step_status,
         'status',status,'reason',reason,'operation',operation,'last_backup',last_backup,
         'target_version',CASE WHEN operation IN ('update','rollback','restore') THEN update_version END,
         'kept',json(CASE WHEN kept_version THEN 'true' ELSE 'false' END),
         'failed_step',failed_step,'requested_by',requested_by,'steps',json(COALESCE(steps_json,'[]')),
         'last_backup_at',strftime('%Y-%m-%dT%H:%M:%SZ',last_backup_at),
         'access_expires_at',CASE WHEN access_expires_at>unixepoch()
             AND (access_request_id IS NULL OR access_request_id<0)
             THEN strftime('%Y-%m-%dT%H:%M:%SZ',access_expires_at,'unixepoch') END,
         'console_reset_available',json(CASE WHEN access_request_id<0 AND access_expires_at>unixepoch()
             THEN 'true' ELSE 'false' END),
         'created_at',strftime('%Y-%m-%dT%H:%M:%SZ',created_at),
         'started_at',strftime('%Y-%m-%dT%H:%M:%SZ',started_at),
         'updated_at',strftime('%Y-%m-%dT%H:%M:%SZ',updated_at),
         'ended_at',strftime('%Y-%m-%dT%H:%M:%SZ',ended_at),
         'initial_access_available',json(CASE WHEN access_request_id IS NULL AND access_expires_at>unixepoch()
             THEN 'true' ELSE 'false' END))
     FROM application_installs";

pub(crate) fn get(db: &Connection, id: i64) -> Outcome<Option<Value>> {
    let details = db
        .query_row(&format!("{SUMMARY} WHERE id=?1"), [id], |row| {
            row.get::<_, String>(0)
        })
        .optional()?;
    Ok(details.as_deref().map(serde_json::from_str).transpose()?)
}

pub(crate) fn list(db: &Connection, target: Target) -> Outcome<Vec<Value>> {
    let (filter, id) = match target {
        Target::Machine { id, .. } => ("machine_id", id),
        Target::Remote(id) => ("remote_host_id", id),
    };
    let mut statement = db.prepare(&format!("{SUMMARY} WHERE {filter}=?1 ORDER BY id"))?;
    let rows = statement.query_map([id], |row| row.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
}

pub(crate) fn installed_device(tx: &Connection, id: i64) -> rusqlite::Result<Option<i64>> {
    tx.query_row(
        "SELECT a.id FROM actions a WHERE a.id=(
           SELECT max(id) FROM actions WHERE machine_id=?1
           AND type IN ('install_only','reinstall') AND status<>'cancelled')
         AND a.status='success' AND EXISTS (
           SELECT 1 FROM installations i WHERE i.id=(
             SELECT max(id) FROM installations WHERE machine_id=?1 AND action_id=a.id)
           AND i.install_status='success' AND i.ansible_status IN ('success','no_role'))",
        [id],
        |row| row.get(0),
    )
    .optional()
}

pub(crate) enum Change<'a> {
    Update(&'a str),
    /// Keeps the current data.
    Rollback(&'a str),
    /// Brings back the data copied just before leaving this version.
    Restore {
        version: &'a str,
        backup: &'a str,
    },
    Backup,
    RestoreLast,
    ResetAccess,
    Remove,
    /// Puts back what an interrupted operation left aside, or starts the application again.
    Recover,
}

impl Change<'_> {
    fn operation(&self) -> &'static str {
        match self {
            Self::Update(_) => "update",
            Self::Rollback(_) => "rollback",
            Self::Restore { .. } | Self::RestoreLast => "restore",
            Self::Backup => "backup",
            Self::ResetAccess => "reset-access",
            Self::Remove => "remove",
            Self::Recover => "recover",
        }
    }
}

pub(crate) fn queue_operation(
    db: &Connection,
    root: &Path,
    id: i64,
    change: &Change<'_>,
    request: i64,
    actor: &str,
) -> Outcome<bool> {
    let operation = change.operation();
    let (version, backup) = match change {
        Change::Update(version) | Change::Rollback(version) => (Some(*version), None),
        Change::Restore { version, backup } => (Some(*version), Some(*backup)),
        _ => (None, None),
    };
    let release = match version {
        Some(version) => {
            let returning = !matches!(change, Change::Update(_));
            releases::target(db, root, id, version, returning)?
        }
        None => None,
    };
    if release.is_none() && matches!(change, Change::Update(_) | Change::Rollback(_)) {
        return Ok(false);
    }
    Ok(db.execute(
        "UPDATE application_installs SET operation=?2,operation_id=?3,update_version=?4,
         target_release_id=?5,restore_from=?6,requested_by=?7,
         failed_step=NULL,steps_json=NULL,replaced_backup=NULL,
         status='pending',reason=NULL,step=NULL,step_status=NULL,started_at=NULL,ended_at=NULL,
         updated_at=CURRENT_TIMESTAMP,
         access_cipher=CASE WHEN ?2 NOT IN ('reset-access','restore','remove') THEN access_cipher END,
         access_expires_at=CASE WHEN ?2 NOT IN ('reset-access','restore','remove') THEN access_expires_at END,
         access_request_id=CASE WHEN ?2 NOT IN ('reset-access','restore','remove') THEN access_request_id END
         WHERE id=?1 AND status NOT IN ('pending','running') AND NOT (?2='update' AND kept_version) AND
           CASE WHEN ?2='restore' THEN COALESCE(?6,last_backup) IS NOT NULL ELSE address IS NOT NULL END",
        params![id, operation, request, version, release, backup, actor],
    )? == 1)
}

pub(crate) struct InitialAccess {
    pub(crate) login: String,
    pub(crate) password: Zeroizing<String>,
}

pub(crate) fn take_access(
    tx: &Transaction<'_>,
    id: i64,
    request: Option<i64>,
) -> Outcome<Option<InitialAccess>> {
    let cipher = tx
        .query_row(
            "SELECT access_cipher FROM application_installs
         WHERE id=?1 AND access_request_id IS ?2 AND access_expires_at>unixepoch()",
            params![id, request],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(cipher) = cipher else {
        return Ok(None);
    };
    #[derive(Deserialize)]
    struct Access {
        login: String,
        password: String,
    }
    let Access { login, password } = serde_json::from_slice(&instance_secrets::open(&cipher)?)?;
    tx.execute(
        "UPDATE application_installs SET access_cipher=NULL,access_expires_at=NULL,access_request_id=NULL WHERE id=?1",
        [id],
    )?;
    Ok(Some(InitialAccess {
        login,
        password: Zeroizing::new(password),
    }))
}

pub(crate) fn expire(db: &Connection, now: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE application_installs SET access_cipher=NULL,access_expires_at=NULL,access_request_id=NULL
         WHERE access_expires_at<=?1",
        [now],
    )?;
    Ok(())
}

pub(crate) fn interrupt(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE application_installs SET status='interrupted',
         reason='Le serveur TWT Deploy a redémarré pendant l’opération. Vérifiez la machine avant de relancer.',
         updated_at=CURRENT_TIMESTAMP,ended_at=CURRENT_TIMESTAMP WHERE status='running'",
        [],
    )?;
    Ok(())
}

/// Only the worker calls this, after its existing Ansible dispatcher.
pub(crate) fn claim(db: &mut Connection) -> rusqlite::Result<Option<i64>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = tx.query_row(
        "UPDATE application_installs SET status='running',started_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP
         WHERE id=(
           SELECT app.id FROM application_installs app LEFT JOIN actions a ON a.id=app.machine_action_id
           WHERE app.status='pending'
           AND NOT EXISTS(SELECT 1 FROM application_installs WHERE status='running')
           AND (app.remote_host_id IS NOT NULL OR (
               a.status IN ('success','failed','cancelled')
               AND NOT EXISTS(SELECT 1 FROM actions busy WHERE busy.machine_id=app.machine_id
                              AND busy.status IN ('pending','running'))
           ))
           AND NOT EXISTS(SELECT 1 FROM init_jobs WHERE status IN ('pending','running') AND job_type IN (
               'remote:provision:'||app.remote_host_id, 'remote:verify:'||app.remote_host_id,
               'machine:ansible_redeploy:'||app.machine_id, 'action:ansible_retry:'||app.machine_action_id))
           ORDER BY app.id LIMIT 1
         ) RETURNING id",
        [], |row| row.get(0),
    ).optional()?;
    tx.commit()?;
    Ok(id)
}

pub(crate) fn fail(db: &Connection, id: i64, reason: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE application_installs SET status='failed',reason=?2,ended_at=CURRENT_TIMESTAMP,
         updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status='running'",
        params![id, reason],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
