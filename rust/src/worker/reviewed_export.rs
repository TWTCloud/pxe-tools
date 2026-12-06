// SPDX-License-Identifier: LGPL-3.0-only

use crate::{connect, setting};
use rusqlite::{
    params, types::ValueRef, Connection, OpenFlags, OptionalExtension, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Error = Box<dyn std::error::Error + Send + Sync>;
pub(crate) const JOB: &str = "preset:qualification_export";
const REF: &str = "refs/heads/main";
const MODEL: &str = "presets/fixture.json";
const CLOSURE: &[&str] = &[
    "profile.json",
    "playbooks/base.yml",
    "roles/base/meta/main.yml",
    "roles/base/tasks/main.yml",
    "roles/smartd/tasks/main.yml",
];
const FIELDS: &[(&str, &str)] = &[
    ("name", "Fixture"),
    ("distro", "debian"),
    ("codename", "trixie"),
    ("variant", "debian"),
    ("network_mode", "dhcp"),
    ("partition_mode", "default"),
    ("admin_user_login", "fixture"),
    ("root_login_mode", "disabled"),
    ("ansible_role", "base"),
];
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS preset_qualification_exports (
    job_id INTEGER PRIMARY KEY,
    preset_id INTEGER NOT NULL,
    fingerprint TEXT NOT NULL,
    review TEXT NOT NULL,
    prepared_sha TEXT,
    saved_sha TEXT,
    UNIQUE (preset_id, fingerprint)
)";

#[derive(Serialize, Deserialize)]
pub(crate) struct Review {
    origin: PathBuf,
    pub(crate) parent: String,
    parent_blob: Option<String>,
    dependencies: Vec<(String, String)>,
    pub(crate) document: String,
}

impl Review {
    pub(crate) fn already_present(&self) -> bool {
        self.parent_blob.is_some()
    }

    pub(crate) fn fingerprint(&self) -> Result<String, Error> {
        let digest = Sha256::digest(serde_json::to_vec(self)?);
        Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

pub(crate) fn visible(db: &Connection) -> rusqlite::Result<bool> {
    Ok(super::schedule::reviewed_export_qualification(db)?
        && std::env::var_os("PXE_REVIEWED_EXPORT_FIXTURE_ROOT").is_some())
}

fn origin(db: &Connection, database: &Path) -> Result<Option<PathBuf>, Error> {
    if !visible(db)?
        || setting(db, "ansible_repo_branch")? != "main"
        || setting(db, "ansible_repo_profile")? != "profile.json"
    {
        return Ok(None);
    }
    let root =
        PathBuf::from(std::env::var_os("PXE_REVIEWED_EXPORT_FIXTURE_ROOT").unwrap_or_default());
    if !root.is_absolute() {
        return Ok(None);
    }
    let root = root.canonicalize()?;
    let temp = std::env::temp_dir().canonicalize()?;
    if root == temp || !root.starts_with(temp) || !database.canonicalize()?.starts_with(&root) {
        return Ok(None);
    }
    let origin = root.join("origin.git");
    if origin.canonicalize()? != origin
        || Path::new(&setting(db, "ansible_repo_url")?) != origin
        || git(&origin, &["rev-parse", "--is-bare-repository"], None)? != b"true\n"
        || [
            "commondir",
            "objects/info/alternates",
            "objects/info/http-alternates",
        ]
        .iter()
        .any(|name| origin.join(name).symlink_metadata().is_ok())
    {
        return Ok(None);
    }
    for name in [
        "objects",
        "objects/info",
        "objects/pack",
        "refs",
        "refs/heads",
    ] {
        let directory = origin.join(name);
        if directory.canonicalize()? != directory
            || std::fs::read_dir(directory)?.any(|entry| {
                entry
                    .and_then(|entry| entry.file_type())
                    .map_or(true, |kind| kind.is_symlink())
            })
        {
            return Ok(None);
        }
    }
    Ok(Some(origin))
}

fn git(repo: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let mut child = command
        .envs([
            ("GIT_ALLOW_PROTOCOL", "file"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_AUTHOR_NAME", "Fixture"),
            ("GIT_COMMITTER_NAME", "Fixture"),
            ("GIT_AUTHOR_EMAIL", "fixture@example.invalid"),
            ("GIT_COMMITTER_EMAIL", "fixture@example.invalid"),
            ("GIT_AUTHOR_DATE", "1700000000 +0000"),
            ("GIT_COMMITTER_DATE", "1700000000 +0000"),
        ])
        .arg("--git-dir")
        .arg(repo)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(data) = input {
        if let Err(error) = child
            .stdin
            .take()
            .ok_or("Qualification stdin")?
            .write_all(data)
        {
            let _ = child.wait();
            return Err(error.into());
        }
    }
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err("Commande Git de qualification refusée".into());
    }
    Ok(result.stdout)
}

fn oid(bytes: Vec<u8>) -> Result<String, Error> {
    let text = std::str::from_utf8(&bytes)?.trim_end_matches(['\n', '\0']);
    if !matches!(text.len(), 40 | 64) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Identifiant Git invalide".into());
    }
    Ok(text.to_owned())
}

fn tree_entry(repo: &Path, tree: &str, path: &str, kind: &str) -> Result<Option<String>, Error> {
    let output = git(repo, &["ls-tree", "-z", tree, "--", path], None)?;
    if output.is_empty() {
        return Ok(None);
    }
    let entry = output.strip_suffix(b"\0").ok_or("Entrée Git invalide")?;
    let (meta, name) = std::str::from_utf8(entry)?
        .split_once('\t')
        .ok_or("Entrée Git invalide")?;
    if name != path {
        return Err("Chemin Git inattendu".into());
    }
    let hash = meta
        .strip_prefix(kind)
        .ok_or("Type de fichier Git inattendu")?;
    Ok(Some(oid(hash.as_bytes().to_vec())?))
}

fn approved_document(db: &Connection, preset: i64) -> Result<Option<String>, Error> {
    let mut columns = db.prepare("SELECT * FROM presets WHERE id=?1")?;
    let names = columns
        .column_names()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut rows = columns.query([preset])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    for (index, key) in names.iter().enumerate() {
        let value = row.get_ref(index)?;
        let matches = match key.as_str() {
            "id" | "created_at" | "updated_at" => true,
            "admin_user_groups" => value == ValueRef::Text(b"sudo"),
            "pre_wipe_mode" => value == ValueRef::Text(b"aucun"),
            "hostname_random" => value == ValueRef::Integer(0),
            "description"
            | "version_full"
            | "static_ip"
            | "static_netmask"
            | "static_cidr"
            | "static_gateway"
            | "static_dns"
            | "partition_custom_json"
            | "admin_user_pwhash"
            | "admin_user_password_cipher"
            | "admin_user_pubkeys"
            | "ansible_extra_vars"
            | "advanced_config_json"
            | "admin_user_fullname"
            | "domain"
            | "pre_wipe_mode_json"
            | "based_on_machine_id"
            | "hostname_pattern" => value == ValueRef::Null,
            key => FIELDS.iter().any(|(name, expected)| {
                *name == key && value == ValueRef::Text(expected.as_bytes())
            }),
        };
        if !matches {
            return Ok(None);
        }
    }
    if names.len() != 33 {
        return Ok(None);
    }
    let document: serde_json::Map<String, serde_json::Value> = FIELDS
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).into()))
        .collect();
    Ok(Some(serde_json::to_string_pretty(&document)? + "\n"))
}

fn read_review(db: &Connection, database: &Path, preset: i64) -> Result<Option<Review>, Error> {
    let Some(origin) = origin(db, database)? else {
        return Ok(None);
    };
    let Some(document) = approved_document(db, preset)? else {
        return Ok(None);
    };
    let parent = oid(git(&origin, &["rev-parse", REF], None)?)?;
    let parent_blob = tree_entry(&origin, &parent, MODEL, "100644 blob ")?;
    if let Some(blob) = &parent_blob {
        if git(&origin, &["cat-file", "blob", blob], None)? != document.as_bytes() {
            return Ok(None);
        }
    }
    let mut dependencies = Vec::new();
    for path in CLOSURE {
        let Some(blob) = tree_entry(&origin, &parent, path, "100644 blob ")? else {
            return Ok(None);
        };
        dependencies.push((path.to_string(), blob));
    }
    let profile: serde_json::Value = serde_json::from_slice(&git(
        &origin,
        &["cat-file", "blob", &dependencies[0].1],
        None,
    )?)?;
    if profile["playbooks"]["base"] != "playbooks/base.yml" || profile["presets_path"] != "presets"
    {
        return Ok(None);
    }
    Ok(Some(Review {
        origin,
        parent,
        parent_blob,
        dependencies,
        document,
    }))
}

pub(crate) fn preview(db: &Connection, database: &Path, preset: i64) -> Option<Review> {
    read_review(db, database, preset).ok().flatten()
}

fn has_queue(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='preset_qualification_exports' AND type='table')",
        [], |row| row.get(0),
    )
}

pub(crate) fn status(
    db: &Connection,
    preset: i64,
) -> rusqlite::Result<Option<(String, Option<String>)>> {
    if !has_queue(db)? {
        return Ok(None);
    }
    db.query_row(
        "SELECT j.status,e.saved_sha FROM preset_qualification_exports e JOIN init_jobs j ON j.id=e.job_id
         WHERE e.preset_id=?1 ORDER BY e.job_id DESC LIMIT 1", [preset], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()
}

pub(crate) fn confirm(database: &Path, preset: i64, fingerprint: &str) -> Result<bool, Error> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !visible(&tx)? || origin(&tx, database).ok().flatten().is_none() {
        return Ok(false);
    }
    tx.execute_batch(SCHEMA)?;
    let previous: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM preset_qualification_exports WHERE preset_id=?1 AND fingerprint=?2)",
        params![preset, fingerprint], |row| row.get(0),
    )?;
    if previous {
        return Ok(true);
    }
    let Some(review) = preview(&tx, database, preset) else {
        return Ok(false);
    };
    if review.already_present() || review.fingerprint()? != fingerprint {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO init_jobs(job_type,message) VALUES (?1,'Export synthétique confirmé')",
        [JOB],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO preset_qualification_exports(job_id,preset_id,fingerprint,review) VALUES (?1,?2,?3,?4)",
        params![id,preset,fingerprint,serde_json::to_string(&review)?],
    )?;
    tx.commit()?;
    Ok(true)
}

fn replace_entry(
    repo: &Path,
    tree: Option<&str>,
    name: &str,
    replacement: &str,
) -> Result<String, Error> {
    let original = match tree {
        Some(tree) => git(repo, &["ls-tree", "-z", tree], None)?,
        None => Vec::new(),
    };
    let mut output = Vec::new();
    for entry in original
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let tab = entry
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or("Entrée Git invalide")?;
        let path = &entry[tab + 1..];
        if path != name.as_bytes() {
            output.extend_from_slice(entry);
            output.push(0);
        }
    }
    output.extend_from_slice(format!("{replacement}\t{name}\0").as_bytes());
    oid(git(repo, &["mktree", "-z"], Some(&output))?)
}

fn prepare(review: &Review) -> Result<String, Error> {
    let repo = &review.origin;
    let presets = tree_entry(repo, &review.parent, "presets", "040000 tree ")?;
    let blob = oid(git(
        repo,
        &["hash-object", "-w", "--stdin"],
        Some(review.document.as_bytes()),
    )?)?;
    let subtree = replace_entry(
        repo,
        presets.as_deref(),
        "fixture.json",
        &format!("100644 blob {blob}"),
    )?;
    let root = replace_entry(
        repo,
        Some(&review.parent),
        "presets",
        &format!("040000 tree {subtree}"),
    )?;
    oid(git(
        repo,
        &["commit-tree", &root, "-p", &review.parent],
        Some(b"Explicitly reviewed fixture model\n"),
    )?)
}

pub(crate) fn run(database: &Path, job: i64) -> Result<(), Error> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !visible(&tx)? || !has_queue(&tx)? {
        finish(&tx, job, None)?;
        tx.commit()?;
        return Ok(());
    }
    let pending = tx
        .query_row(
            "SELECT preset_id,fingerprint,review,prepared_sha FROM preset_qualification_exports e
         JOIN init_jobs j ON j.id=e.job_id WHERE j.id=?1 AND j.job_type=?2 AND j.status='pending'",
            params![job, JOB],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((preset, fingerprint, encoded, prepared)) = pending else {
        finish(&tx, job, None)?;
        tx.commit()?;
        return Ok(());
    };
    let result = (|| -> Result<String, Error> {
        let review: Review = serde_json::from_str(&encoded)?;
        if origin(&tx, database)?.as_ref() != Some(&review.origin)
            || review.fingerprint()? != fingerprint
        {
            return Err("Approbation hors du banc".into());
        }
        let current = oid(git(&review.origin, &["rev-parse", REF], None)?)?;
        if let Some(revision) = &prepared {
            if current == *revision
                || git(
                    &review.origin,
                    &["merge-base", "--is-ancestor", revision, &current],
                    None,
                )
                .is_ok()
            {
                return Ok(revision.clone());
            }
        }
        if current != review.parent
            || approved_document(&tx, preset)?.as_deref() != Some(&review.document)
        {
            return Err("Revue devenue obsolète".into());
        }
        let revision = prepare(&review)?;
        tx.execute(
            "UPDATE preset_qualification_exports SET prepared_sha=?2 WHERE job_id=?1",
            params![job, revision],
        )?;
        Ok(revision)
    })();
    match result {
        Err(_) => {
            finish(&tx, job, None)?;
            tx.commit()?;
        }
        Ok(revision) => {
            tx.commit()?;
            publish(&mut db, database, job, preset, &encoded, &revision)?;
        }
    }
    Ok(())
}

fn publish(
    db: &mut Connection,
    database: &Path,
    job: i64,
    preset: i64,
    encoded: &str,
    revision: &str,
) -> Result<(), Error> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let review: Review = serde_json::from_str(encoded)?;
    let saved = (|| -> Result<bool, Error> {
        if origin(&tx, database)?.as_ref() != Some(&review.origin) {
            return Ok(false);
        }
        let current = oid(git(&review.origin, &["rev-parse", REF], None)?)?;
        if current == revision
            || git(
                &review.origin,
                &["merge-base", "--is-ancestor", revision, &current],
                None,
            )
            .is_ok()
        {
            return Ok(true);
        }
        if current != review.parent
            || approved_document(&tx, preset)?.as_deref() != Some(&review.document)
        {
            return Ok(false);
        }
        git(
            &review.origin,
            &["update-ref", REF, revision, &review.parent],
            None,
        )?;
        Ok(true)
    })()
    .unwrap_or(false);
    finish(&tx, job, saved.then_some(revision))?;
    tx.commit()?;
    Ok(())
}

fn finish(db: &Connection, job: i64, sha: Option<&str>) -> rusqlite::Result<()> {
    let (status, progress, message) = if sha.is_some() {
        ("success", 100, "Export synthétique sauvegardé")
    } else {
        ("failed", 0, "Export synthétique refusé ou devenu obsolète")
    };
    db.execute(
        "UPDATE init_jobs SET status=?2, progress_percent=?3, message=?4,
         ended_at=CURRENT_TIMESTAMP, updated_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND job_type=?5 AND status='pending'",
        params![job, status, progress, message, JOB],
    )?;
    if let Some(sha) = sha {
        db.execute(
            "UPDATE preset_qualification_exports SET saved_sha=?2 WHERE job_id=?1",
            params![job, sha],
        )?;
    }
    Ok(())
}
