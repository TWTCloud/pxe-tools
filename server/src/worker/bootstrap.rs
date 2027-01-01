// SPDX-License-Identifier: AGPL-3.0-only

use super::schedule::{catalog_blocked, AUTO_CATALOG};
use crate::{alpine::Service, connect};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    error::Error,
    io::{BufRead, BufReader},
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) mod iso_share;

type ErrorBox = Box<dyn Error + Send + Sync>;
pub(crate) const APPLY_NETWORK: &str = "bootstrap:apply_pxe_network";
pub(crate) const RESTART_NETWORK: &str = "bootstrap:restart_dnsmasq";
const ALPINE_REQUIRED: &str =
    "Serveur PXE non démarré : l’image Alpine de découverte n’est pas vérifiée. \
    Téléchargez-la dans Images PXE ; l’activation reprendra ensuite.";

const JOBS: &[(&str, &str, Option<&str>)] = &[
    (
        "bootstrap:install_pxe_bins",
        "bootstrap-install-pxe-bins.sh",
        None,
    ),
    ("bootstrap:generate_mok", "bootstrap-generate-mok.sh", None),
    (APPLY_NETWORK, "bootstrap-apply-network.sh", None),
    (
        "bootstrap:download_images",
        "bootstrap-download-images.sh",
        None,
    ),
    ("bootstrap:build_grub", "bootstrap-build-grub.sh", None),
    (
        "bootstrap:render_templates",
        "bootstrap-render-templates.sh",
        None,
    ),
    (
        "bootstrap:regen_mok",
        "bootstrap-generate-mok.sh",
        Some("REGEN"),
    ),
    (
        "bootstrap:rebuild_grub",
        "bootstrap-build-grub.sh",
        Some("REBUILD"),
    ),
    (RESTART_NETWORK, "bootstrap-restart-dnsmasq.sh", None),
    (
        "bootstrap:refresh_catalog",
        "bootstrap-refresh-catalog.sh",
        None,
    ),
    (
        "bootstrap:refresh_catalog_v2",
        "bootstrap-refresh-catalog-v2.sh",
        None,
    ),
    (AUTO_CATALOG, "bootstrap-refresh-catalog-v2.sh", None),
    (crate::alpine::JOB, "bootstrap-prepare-alpine.sh", None),
    (iso_share::JOB, "bootstrap-apply-iso-share.sh", None),
    (iso_share::IMPORT, "bootstrap-shared-iso.sh", None),
    (iso_share::REMOVE, "bootstrap-shared-iso.sh", Some("PXE_REMOVE_SHARED_ISO")),
];

pub(super) fn supports(kind: &str) -> bool {
    JOBS.iter().any(|(job, _, _)| *job == kind)
}

pub(crate) fn run(database: &Path, id: i64, scripts: &Path) -> Result<(), ErrorBox> {
    execute(database, id, scripts, &Service::from_environment())
}

fn execute(database: &Path, id: i64, scripts: &Path, alpine: &Service) -> Result<(), ErrorBox> {
    if !database.is_absolute() || !scripts.is_absolute() || id <= 0 {
        return Err("Expected a positive job ID and absolute worker paths".into());
    }
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let kind = tx
        .query_row(
            "SELECT job_type FROM init_jobs WHERE id=?1 AND status='pending'",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(kind) = kind else {
        return Ok(());
    };
    let (_, script, option) = JOBS
        .iter()
        .find(|(job, _, _)| *job == kind)
        .ok_or("Unsupported bootstrap job")?;
    let automatic = kind == AUTO_CATALOG;
    if automatic && catalog_blocked(&tx, false)? {
        return Ok(());
    }
    let path = scripts.join(script);
    if !path.is_file() {
        tx.execute(
            "UPDATE init_jobs SET status='failed',message=?2,ended_at=CURRENT_TIMESTAMP,
            updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            params![id, format!("Script introuvable : {}", path.display())],
        )?;
        tx.commit()?;
        return Ok(());
    }
    tx.execute("UPDATE init_jobs SET status='running',started_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP,
                progress_percent=10 WHERE id=?1", [id])?;
    tx.commit()?;

    let (logs, output) = UnixStream::pair()?;
    let stderr = output.try_clone()?;
    let mut invocation = Command::new("/bin/bash");
    invocation
        .arg(&path)
        .env("WORKER_JOB_ID", id.to_string())
        .process_group(0);
    if let Some(key) = option {
        invocation.env(key, "1");
    }
    let started = invocation
        .stdout(Stdio::from(OwnedFd::from(output)))
        .stderr(Stdio::from(OwnedFd::from(stderr)))
        .spawn();
    drop(invocation);
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            finish(
                &mut db,
                id,
                false,
                automatic,
                alpine,
                &format!("[worker] Échec lancement : {error}\n"),
            )?;
            return Ok(());
        }
    };
    if let Err(error) = collect(&db, id, logs, &path, *option) {
        // The child owns its process group, including commands launched by Bash.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
        let _ = child.wait();
        return Err(error);
    }
    let status = child.wait()?;
    let code = status
        .code()
        .map_or_else(|| status.to_string(), |code| code.to_string());
    finish(
        &mut db,
        id,
        status.success(),
        automatic,
        alpine,
        &format!("\n[worker] exit code = {code}\n"),
    )?;
    let state = if status.success() {
        "success"
    } else {
        "failed"
    };
    println!("[worker] {kind} → {state}");
    Ok(())
}

fn collect(
    db: &Connection,
    id: i64,
    logs: UnixStream,
    path: &Path,
    option: Option<&str>,
) -> Result<(), ErrorBox> {
    let mut logs = BufReader::new(logs);
    let prefix = option.map_or_else(String::new, |name| format!("{name}=1 "));
    let mut batch = format!("[worker] $ {prefix}{}\n", path.display()).into_bytes();
    let mut last = Instant::now();
    let mut line = Vec::new();
    while logs.read_until(b'\n', &mut line)? != 0 {
        if let Some((percent, message)) = progress(&line) {
            db.execute(
                "UPDATE init_jobs SET progress_percent=?2,message=?3,updated_at=CURRENT_TIMESTAMP
                 WHERE id=?1 AND status='running'",
                params![id, percent, message],
            )?;
        } else {
            batch.extend_from_slice(&line);
        }
        line.clear();
        if batch.len() >= 16_384 || last.elapsed() >= Duration::from_secs(1) {
            append(db, id, &batch)?;
            batch.clear();
            last = Instant::now();
        }
    }
    if !batch.is_empty() {
        append(db, id, &batch)?;
    }
    Ok(())
}

/// A `progress:42:message` line moves the job forward instead of filling its log.
fn progress(line: &[u8]) -> Option<(u8, &str)> {
    let (percent, message) = std::str::from_utf8(line)
        .ok()?
        .trim_end()
        .strip_prefix("progress:")?
        .split_once(':')?;
    let percent = percent.parse().ok().filter(|percent| *percent <= 100)?;
    Some((percent, message))
}

fn append(db: &Connection, id: i64, text: &[u8]) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE init_jobs SET log=COALESCE(log,'') || ?2, updated_at=CURRENT_TIMESTAMP
                WHERE id=?1 AND status='running'",
        params![id, String::from_utf8_lossy(text)],
    )?;
    Ok(())
}

fn finish(
    db: &mut Connection,
    id: i64,
    ok: bool,
    automatic: bool,
    alpine: &Service,
    log: &str,
) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (status, percent) = if ok { ("success", 100) } else { ("failed", 0) };
    let updated=tx.execute("UPDATE init_jobs SET log=COALESCE(log,'') || ?2, status=?3, progress_percent=?4,
                ended_at=CURRENT_TIMESTAMP, updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status='running'",
               params![id,log,status,percent])?;
    if updated == 1 && ok && automatic {
        tx.execute("INSERT INTO settings(key,value) VALUES('catalog_auto_refresh_last_at',?1)
                    ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=CURRENT_TIMESTAMP",
                   [crate::now().to_string()])?;
    }
    if updated == 1 && iso_share::enabled(&tx)? {
        let changes_share = tx.query_row(
            "SELECT job_type=?3 OR (job_type=?2 AND ?4) FROM init_jobs WHERE id=?1",
            params![id, iso_share::IMPORT, iso_share::REMOVE, ok], |row| row.get::<_, bool>(0),
        )?;
        if changes_share {
            iso_share::queue(&tx, "Mise à jour des images du partage NFS")?;
        }
    }
    if updated == 1 && !ok && alpine.waiting() {
        tx.execute(
            "UPDATE init_jobs SET message=?2 WHERE id=?1 AND job_type IN (?3,?4)",
            params![id, ALPINE_REQUIRED, APPLY_NETWORK, RESTART_NETWORK],
        )?;
    }
    if updated == 1 && !ok {
        let log: Option<String> = tx
            .query_row(
                "SELECT COALESCE(log,'') FROM init_jobs WHERE id=?1 AND job_type=?2",
                params![id, crate::alpine::JOB],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(log) = log {
            tx.execute(
                "UPDATE init_jobs SET message=?2 WHERE id=?1",
                params![id, crate::alpine::failure(&log)],
            )?;
        }
    }
    // A renewed key leaves the downloaded Alpine kernel unbootable under Secure Boot.
    if updated == 1
        && ok
        && crate::alpine::downloaded(&alpine.root)
        && !crate::alpine::all_ready_at(&alpine.root)
    {
        tx.execute(
            "INSERT INTO init_jobs(job_type,status,message)
             SELECT ?2,'pending','Signature d’Alpine avec la nouvelle clé Secure Boot'
             FROM init_jobs WHERE id=?1 AND job_type='bootstrap:regen_mok'
             AND NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type=?2 AND status IN ('pending','running'))",
            params![id, crate::alpine::JOB],
        )?;
    }
    let mut resumed = false;
    if updated == 1 && ok && crate::alpine::all_ready_at(&alpine.root) {
        tx.execute(
            "INSERT INTO settings(key,value)
             SELECT 'alpine_boot_menus_version',?2 FROM init_jobs
             WHERE id=?1 AND (job_type='bootstrap:render_templates'
                 OR (job_type=?3 AND EXISTS(
                     SELECT 1 FROM settings WHERE key='pxe_enabled' AND value='on'
                 )))
             ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=CURRENT_TIMESTAMP",
            params![id, crate::alpine::version(), APPLY_NETWORK],
        )?;
        let prepared = tx.query_row(
            "SELECT job_type=?2 FROM init_jobs WHERE id=?1",
            params![id, crate::alpine::JOB],
            |row| row.get::<_, bool>(0),
        )?;
        if prepared {
            if crate::setting(&tx, "pxe_enabled")? == "on" {
                resumed = alpine.waiting();
                if resumed {
                    resume_network(&tx)?;
                } else {
                    crate::pxe::enqueue_menus(&tx)?;
                }
            }
            crate::web::queue_initial_activation(&tx)?;
        }
    }
    tx.commit()?;
    if resumed {
        // The queued job decides again; keeping this would blame Alpine for its other failures.
        if let Err(error) = std::fs::remove_file(&alpine.required) {
            eprintln!("[worker] Attente de l’image Alpine non effacée : {error}");
        }
    }
    Ok(())
}

fn resume_network(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message)
         SELECT ?1,'pending','Activation du réseau après vérification d’Alpine'
         WHERE NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running'))",
        [APPLY_NETWORK],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
