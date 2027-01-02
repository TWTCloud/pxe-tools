// SPDX-License-Identifier: AGPL-3.0-only

//! What a version runs with, which version can follow or precede it, and what happened before.

use super::{bundle, digest, get, manifests, offers, Files, Outcome, SUMMARY};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::{cmp::Ordering, collections::BTreeMap, io, path::Path};

/// Same order as the engine: numbers, then a prerelease before its final version.
fn order(version: &str) -> (Vec<u64>, bool, Vec<(bool, u64, String)>) {
    let (release, prerelease) = version.split_once('-').unwrap_or((version, ""));
    (
        release
            .split('.')
            .map(|part| part.parse().unwrap_or_default())
            .collect(),
        prerelease.is_empty(),
        prerelease
            .split('.')
            .map(|part| {
                part.parse().map_or_else(
                    |_| (true, 0, part.to_owned()),
                    |n| (false, n, String::new()),
                )
            })
            .collect(),
    )
}

fn compare(left: &str, right: &str) -> Ordering {
    order(left).cmp(&order(right))
}

/// `catalogue/<application>/<file>` or `catalogue/<application>/support/<file>`, nothing else.
fn catalogue_path(name: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    };
    match name.split('/').collect::<Vec<_>>().as_slice() {
        ["catalogue", application, "application.json" | "adapter.py"] => plain(application),
        ["catalogue", application, "support", file] => plain(application) && plain(file),
        _ => false,
    }
}

fn read_files(text: &str, expected: &str) -> Option<Files> {
    if digest(text.as_bytes()) != expected {
        return None;
    }
    let files: BTreeMap<String, String> = serde_json::from_str(text).ok()?;
    files
        .keys()
        .all(|name| catalogue_path(name))
        .then(|| files.into_iter().collect())
}

/// An altered copy is ignored: the installed catalogue, checked file by file, stays in use.
pub(super) fn received(db: &Connection) -> rusqlite::Result<Option<Files>> {
    Ok(db
        .query_row(
            "SELECT files_json,digest FROM application_catalogue
             WHERE files_json IS NOT NULL AND digest IS NOT NULL",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
        .and_then(|(text, expected)| read_files(&text, &expected)))
}

pub(crate) fn catalogue_status(db: &Connection) -> rusqlite::Result<Value> {
    Ok(db
        .query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%SZ',read_at),
                    strftime('%Y-%m-%dT%H:%M:%SZ',refused_at) FROM application_catalogue",
            [],
            |row| {
                Ok(json!({"read_at":row.get::<_, Option<String>>(0)?,
                          "refused_at":row.get::<_, Option<String>>(1)?}))
            },
        )
        .optional()?
        .unwrap_or_else(|| json!({"read_at":null,"refused_at":null})))
}

/// A new module brings its own engine and catalogue: what the former one had received is dropped.
pub(crate) fn follow_installed_module(db: &Connection) -> rusqlite::Result<()> {
    let engine = digest(super::FILES.as_bytes());
    db.execute(
        "INSERT INTO application_catalogue(id,engine) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET
         engine=excluded.engine,version=NULL,digest=NULL,files_json=NULL
         WHERE engine IS NOT excluded.engine",
        [engine],
    )?;
    Ok(())
}

pub(super) fn pin(
    db: &Connection,
    files: &Files,
    application: &str,
    version: &str,
) -> Outcome<i64> {
    let prefix = format!("catalogue/{application}/");
    let own: BTreeMap<&str, &str> = files
        .iter()
        .filter(|(name, _)| name.starts_with(&prefix))
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let manifest: Value = serde_json::from_str(
        own.get(format!("{prefix}application.json").as_str())
            .ok_or("Application absente du catalogue.")?,
    )?;
    let mut images = manifest["images"].clone();
    images["web"] = manifest["images"]["web"][version].clone();
    if !images["web"].is_string() {
        return Err("Version absente du catalogue.".into());
    }
    let release = &manifest["releases"][version];
    let text = serde_json::to_string(&own)?;
    let digest = digest(text.as_bytes());
    db.execute(
        "INSERT INTO application_releases(application,version,digest,images_json,files_json,
         data_compatible_from,published_at,name) VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT DO NOTHING",
        params![
            application,
            version,
            digest,
            images.to_string(),
            text,
            release["data_compatible_from"].as_str(),
            release["published"].as_str(),
            manifest["name"].as_str().unwrap_or(application)
        ],
    )?;
    Ok(db.query_row(
        "SELECT id FROM application_releases WHERE application=?1 AND version=?2 AND digest=?3",
        params![application, version, digest],
        |row| row.get(0),
    )?)
}

/// An update follows the catalogue. A return takes the files this installation already ran with.
pub(super) fn target(
    db: &Connection,
    root: &Path,
    id: i64,
    version: &str,
    returning: bool,
) -> Outcome<Option<i64>> {
    let application: String = db.query_row(
        "SELECT application FROM application_installs WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    if returning {
        let used = db
            .query_row(
                "SELECT r.id FROM application_history h JOIN application_releases r ON r.id=h.release_id
                 WHERE h.install_id=?1 AND h.status='success' AND r.version=?2 ORDER BY h.id DESC LIMIT 1",
                params![id, version],
                |row| row.get(0),
            )
            .optional()?;
        if used.is_some() {
            return Ok(used);
        }
    }
    let files = bundle(db, root)?;
    if !offers(&manifests(&files)?, &application, version) {
        return Ok(None);
    }
    pin(db, &files, &application, version).map(Some)
}

/// The engine with the exact files of the version the operation concerns.
pub(crate) fn operation_bundle(db: &Connection, root: &Path, id: i64) -> Outcome<Files> {
    let (application, version, operation, current, target) = db.query_row(
        "SELECT application,version,operation,release_id,target_release_id
         FROM application_installs WHERE id=?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        },
    )?;
    let mut files = bundle(db, root)?;
    let release = if operation == "install" {
        current
    } else if target.is_some() {
        target
    } else if offers(&manifests(&files)?, &application, &version) {
        // Adapter corrections reach an installed application as long as the catalogue knows its version.
        None
    } else {
        current
    };
    if let Some(release) = release {
        let (text, expected): (String, String) = db.query_row(
            "SELECT files_json,digest FROM application_releases WHERE id=?1",
            [release],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let pinned = read_files(&text, &expected).ok_or_else(|| {
            io::Error::other("La fiche de cette version a été modifiée. Rien n’a été lancé.")
        })?;
        let prefix = format!("catalogue/{application}/");
        files.retain(|(name, _)| !name.starts_with(&prefix));
        files.extend(pinned);
    }
    Ok(files)
}

fn floor(manifest: &Value, version: &str) -> String {
    manifest["releases"][version]["data_compatible_from"]
        .as_str()
        .unwrap_or(version)
        .to_owned()
}

/// The highest version the catalogue offers above this one. Some applications refuse to skip a major.
pub(crate) fn available(files: &Files, application: &str, current: &str) -> Outcome<Option<Value>> {
    let Some(manifest) = manifests(files)?
        .into_iter()
        .find(|app| app["id"] == application)
    else {
        return Ok(None);
    };
    let adapter = format!("catalogue/{application}/adapter.py");
    let stepwise = files
        .iter()
        .any(|(name, text)| *name == adapter && text.lines().any(|line| line == "STEPWISE = True"));
    let major = |version: &str| order(version).0.first().copied().unwrap_or_default();
    let next = manifest["images"]["web"]
        .as_object()
        .into_iter()
        .flat_map(Map::keys)
        .filter(|version| compare(version, current) == Ordering::Greater)
        .filter(|version| !stepwise || major(version) <= major(current) + 1)
        .max_by(|left, right| compare(left, right));
    Ok(next.map(|version| {
        let release = &manifest["releases"][version];
        json!({"version":version, "published_at":release["published"], "notes":release["notes"],
               "changes_data":compare(&floor(&manifest, version), current) == Ordering::Greater})
    }))
}

pub(crate) struct Previous {
    pub(crate) version: String,
    pub(crate) backup: Option<String>,
    backup_at: String,
    pub(crate) keeps_data: bool,
}

/// Versions this installation has already run, the last one left first.
pub(crate) fn previous_versions(db: &Connection, id: i64) -> rusqlite::Result<Vec<Previous>> {
    let (current, limit) = db.query_row(
        "SELECT a.version,r.data_compatible_from FROM application_installs a
         LEFT JOIN application_releases r ON r.id=a.release_id AND r.version=a.version WHERE a.id=?1",
        [id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
    )?;
    let mut statement = db.prepare(
        "SELECT from_version,backup,strftime('%Y-%m-%dT%H:%M:%SZ',COALESCE(started_at,ended_at)),
           (SELECT r.data_compatible_from FROM application_history p
            JOIN application_releases r ON r.id=p.release_id AND r.version=h.from_version
            WHERE p.install_id=h.install_id AND p.id<h.id ORDER BY p.id DESC LIMIT 1)
         FROM application_history h WHERE install_id=?1 AND status='success'
         AND operation IN ('update','rollback','restore') AND from_version IS NOT NULL ORDER BY id DESC",
    )?;
    let left = statement
        .query_map([id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Every version that ran may have changed the data: the strictest one decides.
    let limit = left
        .iter()
        .map(|(version, .., limit)| limit.as_ref().unwrap_or(version).as_str())
        .chain([limit.as_deref().unwrap_or(&current)])
        .max_by(|a, b| compare(a, b))
        .map(str::to_owned)
        .unwrap_or_default();
    let mut previous: Vec<Previous> = Vec::new();
    for (version, backup, backup_at, _) in left {
        if compare(&version, &current) != Ordering::Less
            || previous.iter().any(|known| known.version == version)
        {
            continue;
        }
        let keeps_data = compare(&version, &limit) != Ordering::Less;
        if keeps_data || backup.is_some() {
            previous.push(Previous {
                version,
                backup,
                backup_at,
                keeps_data,
            });
        }
    }
    Ok(previous)
}

/// The name of the server and the page that describes it.
fn host(db: &Connection, item: &Value) -> rusqlite::Result<Value> {
    if let Some(id) = item["machine_id"].as_i64() {
        let name: String = db.query_row(
            "SELECT COALESCE(NULLIF(TRIM(hostname),''),mac) FROM machines WHERE id=?1",
            [id],
            |row| row.get(0),
        )?;
        return Ok(json!({"kind":"devices","id":id.to_string(),"name":name}));
    }
    let id = item["remote_host_id"].as_i64();
    let name: String = db.query_row("SELECT name FROM remote_hosts WHERE id=?1", [id], |row| {
        row.get(0)
    })?;
    Ok(json!({"kind":"remote-hosts","id":id.map(|id| id.to_string()),"name":name}))
}

fn complete(db: &Connection, files: Option<&Files>, item: &mut Value) -> Outcome<()> {
    let application = item["application"].as_str().unwrap_or_default().to_owned();
    let version = item["version"].as_str().unwrap_or_default().to_owned();
    item["host"] = host(db, item)?;
    item["name"] = db
        .query_row(
            "SELECT r.name FROM application_installs a JOIN application_releases r ON r.id=a.release_id
             WHERE a.id=?1",
            [item["id"].as_i64()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_else(|| application.clone())
        .into();
    item["available"] = Value::Null;
    if let Some(files) = files {
        if let Some(app) = manifests(files)?
            .iter()
            .find(|app| app["id"] == *application)
        {
            item["name"] = app["name"].clone();
        }
        item["available"] = available(files, &application, &version)?.unwrap_or_default();
    }
    Ok(())
}

/// Every installation still in place, on every server.
pub(crate) fn overview(db: &Connection, root: &Path) -> Outcome<Vec<Value>> {
    let mut statement = db.prepare(&format!(
        "{SUMMARY} WHERE NOT (operation='remove' AND status='success') AND (machine_id IS NULL OR
           machine_action_id=(SELECT max(a.id) FROM actions a WHERE a.machine_id=application_installs.machine_id
             AND a.type IN ('install_only','reinstall') AND a.status<>'cancelled')) ORDER BY id"
    ))?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let files = bundle(db, root).ok();
    rows.map(|row| {
        let mut item = serde_json::from_str(&row?)?;
        complete(db, files.as_ref(), &mut item)?;
        Ok(item)
    })
    .collect()
}

pub(crate) fn detail(db: &Connection, root: &Path, id: i64) -> Outcome<Option<Value>> {
    let Some(mut item) = get(db, id)? else {
        return Ok(None);
    };
    let files = bundle(db, root).ok();
    complete(db, files.as_ref(), &mut item)?;
    item["release"] = release(db, files.as_ref(), id, &item)?;
    item["previous"] = previous_versions(db, id)?
        .into_iter()
        .map(|previous| {
            json!({"version":previous.version, "backup_at":previous.backup_at,
                   "keeps_data":previous.keeps_data})
        })
        .collect();
    item["history"] = history(db, id)?.into();
    item["catalogue"] = catalogue_status(db)?;
    Ok(Some(item))
}

fn release(db: &Connection, files: Option<&Files>, id: i64, item: &Value) -> Outcome<Value> {
    let version = item["version"].as_str().unwrap_or_default();
    let pinned = db
        .query_row(
            "SELECT r.images_json,r.published_at FROM application_installs a
             JOIN application_releases r ON r.id=a.release_id AND r.version=a.version WHERE a.id=?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    let (image, published) = if let Some((images, published)) = pinned {
        let images: Value = serde_json::from_str(&images)?;
        (images["web"].clone(), json!(published))
    } else {
        // Installed before releases were kept: the catalogue may still describe this version.
        let manifest = files
            .map(manifests)
            .transpose()?
            .into_iter()
            .flatten()
            .find(|app| app["id"] == item["application"])
            .unwrap_or_default();
        (
            manifest["images"]["web"][version].clone(),
            manifest["releases"][version]["published"].clone(),
        )
    };
    Ok(json!({"published_at":published,
              "digest":image.as_str().and_then(|image| image.split_once('@')).map(|(_, digest)| digest)}))
}

fn history(db: &Connection, id: i64) -> Outcome<Vec<Value>> {
    let mut statement = db.prepare(
        "SELECT json_object('id',id,'operation',operation,'status',status,'from_version',from_version,
           'to_version',to_version,'backup',backup,'failed_step',failed_step,
           'recovery',CASE WHEN step='retour' THEN step_status END,'reason',reason,
           'steps',json(COALESCE(steps_json,'[]')),'actor',actor,
           'started_at',strftime('%Y-%m-%dT%H:%M:%SZ',started_at),
           'ended_at',strftime('%Y-%m-%dT%H:%M:%SZ',ended_at))
         FROM application_history WHERE install_id=?1 ORDER BY id DESC",
    )?;
    let rows = statement.query_map([id], |row| row.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
}

/// Nothing runs on the server: only the next updates are refused, or allowed again.
pub(crate) fn keep(db: &Connection, id: i64, kept: bool, actor: &str) -> rusqlite::Result<bool> {
    let changed = db.execute(
        "UPDATE application_installs SET kept_version=?2,updated_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND kept_version<>?2 AND address IS NOT NULL AND status NOT IN ('pending','running')",
        params![id, kept],
    )? == 1;
    if changed {
        db.execute(
            "INSERT INTO application_history(install_id,operation,status,from_version,to_version,actor)
             SELECT id,?2,'success',version,version,?3 FROM application_installs WHERE id=?1",
            params![id, if kept { "keep" } else { "release" }, actor],
        )?;
    }
    Ok(changed)
}
