// SPDX-License-Identifier: LGPL-3.0-only
//! Inert, temporary-fixture-only selection. Never schedules a machine action.
use crate::{connect, setting};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

type Error = Box<dyn std::error::Error + Send + Sync>;
pub(crate) const JOB: &str = "preset:qualification_selection";
const REF: &str = "refs/heads/main";
const FILES: &[&str] = &[
    "playbooks/base.yml",
    "roles/base/meta/main.yml",
    "roles/base/tasks/main.yml",
    "roles/smartd/tasks/main.yml",
    "collections/requirements.yml",
];
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS selection_reviews (
 id INTEGER PRIMARY KEY,preset INTEGER NOT NULL,scope TEXT NOT NULL,seen TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 snapshot TEXT NOT NULL,digest TEXT NOT NULL,invalid INTEGER NOT NULL DEFAULT 0,job INTEGER UNIQUE);
 CREATE TABLE IF NOT EXISTS selection_effects(job INTEGER PRIMARY KEY,effect TEXT NOT NULL)";

pub(crate) fn visible(db: &Connection) -> rusqlite::Result<bool> {
    Ok(super::reviewed_export::visible(db)?
        && std::env::var_os("PXE_SELECTION_FIXTURE_ROOT").is_some())
}
pub(super) fn scope(db: &Connection, database: &Path) -> Result<Value, Error> {
    if !visible(db)? {
        return Err("Qualification inactive".into());
    }
    let root = PathBuf::from(std::env::var_os("PXE_SELECTION_FIXTURE_ROOT").ok_or("Missing root")?);
    let root = root.canonicalize()?;
    if root == std::env::temp_dir().canonicalize()?
        || !root.starts_with(std::env::temp_dir().canonicalize()?)
        || !database.canonicalize()?.starts_with(&root)
    {
        return Err("Outside fixture".into());
    }
    let config = setting(db, "selection_config_fixture")?;
    let infra = setting(db, "selection_infra_fixture")?;
    let mut sources = json!({});
    for (label, raw, name) in [
        ("Config", config, "config.git"),
        ("Infra", infra, "infra.git"),
    ] {
        if raw.is_empty() {
            continue;
        }
        let path = PathBuf::from(raw);
        if path != root.join(name) {
            return Err("Outside fixture".into());
        }
        // Missing origin is retained as the same scope so a dated copy can be displayed.
        sources[label] = json!(path);
    }
    if sources.get("Infra").is_some() && sources.get("Config").is_none() {
        return Err("Infra without Config".into());
    }
    Ok(sources)
}
pub(super) fn digest(raw: &str) -> String {
    Sha256::digest(raw.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
struct Budget(Instant);
impl Budget {
    fn git(&self, repo: &Path, args: &[&str]) -> Result<String, Error> {
        if repo.canonicalize()? != repo
            || [
                "commondir",
                "objects/info/alternates",
                "objects/info/http-alternates",
            ]
            .iter()
            .any(|p| repo.join(p).symlink_metadata().is_ok())
        {
            return Err("Unsafe origin".into());
        }
        let mut child = Command::new("git")
            .args(["--no-replace-objects", "--literal-pathspecs", "--git-dir"])
            .arg(repo)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().ok_or("Missing output")?;
        let reader = std::thread::spawn(move || {
            let mut data = Vec::new();
            stdout.take(65537).read_to_end(&mut data).map(|_| data)
        });
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= self.0 {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err("Git read timeout".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let data = reader.join().map_err(|_| "Git reader failed")??;
        if !status.success() || data.len() > 65536 {
            return Err("Git read refused".into());
        }
        Ok(String::from_utf8(data)?)
    }
    fn head(&self, repo: &Path) -> Result<String, Error> {
        if self.git(repo, &["rev-parse", "--is-bare-repository"])? != "true\n" {
            return Err("Not bare".into());
        }
        let value = self
            .git(
                repo,
                &["rev-parse", "--verify", &format!("{REF}^{{commit}}")],
            )?
            .trim()
            .to_owned();
        if !matches!(value.len(), 40 | 64) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid revision".into());
        }
        Ok(value)
    }
    fn file(&self, repo: &Path, rev: &str, path: &str) -> Result<Value, Error> {
        let line = self.git(repo, &["ls-tree", "-z", rev, "--", path])?;
        let (meta, actual) = line.split_once('\t').ok_or("Missing file")?;
        let fields: Vec<_> = meta.split(' ').collect();
        if actual != format!("{path}\0")
            || fields.len() != 3
            || fields[0] != "100644"
            || fields[1] != "blob"
        {
            return Err("Non regular file".into());
        }
        let content = self.git(repo, &["cat-file", "blob", fields[2]])?;
        Ok(json!({"oid":fields[2],"sha256":digest(&content),"content":content}))
    }
}
pub(super) fn capture(sources: &Value) -> Result<Value, Error> {
    if sources.as_object().ok_or("Invalid sources")?.is_empty() {
        return Ok(
            json!({"mode":"local","model":{"name":"Modèle local fictif"},"revisions":{},"files":{}}),
        );
    }
    let budget = Budget(Instant::now() + Duration::from_secs(2));
    let mut revisions = json!({});
    let mut files = json!({});
    for (label, path) in sources.as_object().ok_or("Invalid sources")? {
        revisions[label] = json!({"branch":REF,"commit":budget.head(Path::new(path.as_str().ok_or("Invalid path")?))?,"origin":path});
    }
    let mut read = |label: &str, path: &str| -> Result<Value, Error> {
        let entry = budget.file(
            Path::new(sources[label].as_str().ok_or("Missing origin")?),
            revisions[label]["commit"]
                .as_str()
                .ok_or("Missing revision")?,
            path,
        )?;
        let parsed = serde_json::from_str(entry["content"].as_str().ok_or("Missing content")?)?;
        files[format!("{label}/{path}")] = entry;
        Ok(parsed)
    };
    let model = read("Config", "presets/fixture.json")?;
    let fields = [
        "name",
        "distro",
        "codename",
        "variant",
        "network_mode",
        "partition_mode",
        "admin_user_login",
        "root_login_mode",
        "ansible_role",
    ];
    if model.as_object().map(|m| m.len()) != Some(fields.len())
        || fields.iter().any(|k| !model[*k].is_string())
        || model["name"] != "Recette fictive"
        || model["distro"] != "debian"
        || model["ansible_role"] != "base"
    {
        return Err("Not synthetic model".into());
    }
    let active = if sources.get("Infra").is_some() {
        "Infra"
    } else {
        "Config"
    };
    if read("Config", "profile.json")?
        != json!({"playbooks":{"base":"playbooks/base.yml"},"source":active})
    {
        return Err("Unexpected profile".into());
    }
    let expected = [
        json!({"roles":["base"]}),
        json!({"dependencies":["smartd"]}),
        json!({"marker":"base-A"}),
        json!({"marker":"smartd-A"}),
        json!({"ansible.posix":"2.2.0"}),
    ];
    for (path, expected) in FILES.iter().zip(expected) {
        let value = read(active, path)?;
        if value != expected && !(*path == FILES[2] && value == json!({"marker":"base-B"})) {
            return Err("Unexpected dependency".into());
        }
    }
    for (label, path) in sources.as_object().ok_or("Invalid sources")? {
        if budget.head(Path::new(path.as_str().ok_or("Invalid path")?))?
            != revisions[label]["commit"]
        {
            return Err("Revision changed".into());
        }
    }
    Ok(
        json!({"mode":"git","model":model,"revisions":revisions,"files":files,"playbook_source":active}),
    )
}
pub(crate) struct View {
    pub(crate) id: i64,
    pub(crate) seen: String,
    pub(crate) snapshot: Value,
    pub(crate) current: bool,
}
pub(crate) fn open(database: &Path, preset: i64) -> Result<Option<View>, Error> {
    let db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let sources = scope(&db, database)?;
    db.execute_batch(SCHEMA)?;
    let scope = sources.to_string();
    if let Ok(snapshot) = capture(&sources) {
        let raw = snapshot.to_string();
        db.execute(
            "INSERT INTO selection_reviews(preset,scope,snapshot,digest) VALUES (?1,?2,?3,?4)",
            params![preset, scope, raw, digest(&raw)],
        )?;
        let id = db.last_insert_rowid();
        let seen = db.query_row(
            "SELECT seen FROM selection_reviews WHERE id=?1",
            [id],
            |r| r.get(0),
        )?;
        return Ok(Some(View {
            id,
            seen,
            snapshot,
            current: true,
        }));
    }
    let saved:Option<(i64,String,String)>=db.query_row("SELECT id,seen,snapshot FROM selection_reviews WHERE preset=?1 AND scope=?2 ORDER BY id DESC LIMIT 1",params![preset,scope],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    saved
        .map(|(id, seen, raw)| {
            Ok(View {
                id,
                seen,
                snapshot: serde_json::from_str(&raw)?,
                current: false,
            })
        })
        .transpose()
}
pub(crate) fn confirm(database: &Path, preset: i64, id: i64) -> Result<Option<i64>, Error> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let sources = scope(&tx, database)?;
    tx.execute_batch(SCHEMA)?;
    let row:Option<(String,String,i64,Option<i64>)>=tx.query_row("SELECT snapshot,digest,invalid,job FROM selection_reviews WHERE id=?1 AND preset=?2 AND scope=?3",params![id,preset,sources.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
    let Some((raw, hash, invalid, job)) = row else {
        return Ok(None);
    };
    if invalid != 0 {
        return Ok(None);
    }
    let fresh = match capture(&sources) {
        Ok(v) => v.to_string(),
        Err(_) => return Ok(None),
    };
    if raw != fresh || hash != digest(&raw) {
        tx.execute("UPDATE selection_reviews SET invalid=1 WHERE id=?1", [id])?;
        tx.commit()?;
        return Ok(None);
    }
    let job = if let Some(job) = job {
        job
    } else {
        tx.execute(
            "INSERT INTO init_jobs(job_type,status) VALUES (?1,'pending')",
            [JOB],
        )?;
        let job = tx.last_insert_rowid();
        tx.execute(
            "UPDATE selection_reviews SET job=?2 WHERE id=?1",
            params![id, job],
        )?;
        job
    };
    tx.commit()?;
    Ok(Some(job))
}
pub(crate) fn run(database: &Path, job: i64) -> Result<(), Error> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Validate isolation and enabled mode, but never reread a branch after confirmation.
    let sources = scope(&tx, database)?;
    let row:Option<(String,String,String)>=tx.query_row("SELECT r.snapshot,r.digest,r.scope FROM selection_reviews r JOIN init_jobs j ON j.id=r.job WHERE r.job=?1 AND j.job_type=?2 AND j.status='pending'",params![job,JOB],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let Some((raw, hash, saved_scope)) = row else {
        return Ok(());
    };
    let effect = (|| -> Result<Value, Error> {
        if saved_scope != sources.to_string() || hash != digest(&raw) {
            return Err("Changed receipt".into());
        }
        let snapshot: Value = serde_json::from_str(&raw)?;
        for entry in snapshot["files"]
            .as_object()
            .ok_or("Missing files")?
            .values()
        {
            if entry["sha256"] != digest(entry["content"].as_str().ok_or("Missing content")?) {
                return Err("Changed content".into());
            }
        }
        Ok(
            json!({"revisions":snapshot["revisions"],"files":snapshot["files"],"effect":"synthetic-only"}),
        )
    })();
    match effect {
        Ok(effect) => {
            tx.execute(
                "INSERT OR IGNORE INTO selection_effects(job,effect) VALUES (?1,?2)",
                params![job, effect.to_string()],
            )?;
            tx.execute("UPDATE init_jobs SET status='success',progress_percent=100,message='Reçu synthétique : aucun effet machine',ended_at=CURRENT_TIMESTAMP WHERE id=?1",[job])?;
        }
        Err(_) => {
            tx.execute("UPDATE init_jobs SET status='failed',message='Instantané refusé',ended_at=CURRENT_TIMESTAMP WHERE id=?1",[job])?;
        }
    }
    tx.commit()?;
    Ok(())
}
