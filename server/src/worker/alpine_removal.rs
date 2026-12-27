// SPDX-License-Identifier: LGPL-3.0-only

//! Removing Alpine. Renaming its versions is the decision: nothing has changed before it, and an
//! interrupted job only has to finish the cleaning after it.

use super::{image_delete::trusted_http_root, storage};
use crate::{
    alpine::{self, Service, REMOVE},
    connect,
};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{
    error::Error,
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::Path,
};

type ErrorBox = Box<dyn Error + Send + Sync>;
const STILL_SERVING: &str = "L’arrêt du serveur PXE n’est pas confirmé. \
    Relancez « Appliquer la configuration » dans les paramètres, puis recommencez.";

#[derive(Debug, PartialEq)]
enum Outcome {
    Removed(u64),
    Refused(&'static str),
}

pub(super) fn run(database: &Path, job: i64, service: &Service) -> Result<(), ErrorBox> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if db.execute(
        "UPDATE init_jobs SET status='running',started_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND job_type=?2 AND status='pending'",
        params![job, REMOVE],
    )? != 1
    {
        return Ok(());
    }
    let (status, message) = match remove_served(&mut db, job, service) {
        Ok(Outcome::Removed(freed)) => (
            "success",
            format!("Alpine est retirée. {} Mo libérés.", freed.div_ceil(1_000_000)),
        ),
        Ok(Outcome::Refused(reason)) => ("failed", format!("Retrait refusé. {reason}")),
        Err(error) => (
            "failed",
            format!("Le retrait d’Alpine s’est interrompu ({error}). Relancez-le."),
        ),
    };
    db.execute(
        "UPDATE init_jobs SET status=?2,message=?3,progress_percent=?4,
         ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1",
        params![job, status, message, if status == "success" { 100 } else { 0 }],
    )?;
    println!("[worker] {REMOVE} → {status}");
    Ok(())
}

fn remove_served(db: &mut Connection, job: i64, service: &Service) -> Result<Outcome, ErrorBox> {
    trusted_http_root(&service.root)?;
    let Some(directory) = storage::directory(&alpine::versions(&service.root), false)? else {
        return Ok(Outcome::Removed(0));
    };
    remove(db, job, service, &storage::descriptor_path(&directory), 0)
}

fn remove(
    db: &mut Connection,
    job: i64,
    service: &Service,
    versions: &Path,
    owner: u32,
) -> Result<Outcome, ErrorBox> {
    let mut freed = clean(versions, owner)?;
    // The boot network cannot be turned on between this check and the renaming.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let installed = folders(versions, owner, alpine::servable)?;
    if !installed.is_empty() {
        if let Some(reason) = alpine::retained(&tx)? {
            return Ok(Outcome::Refused(reason));
        }
        if service.serving()? {
            return Ok(Outcome::Refused(STILL_SERVING));
        }
        for version in installed {
            fs::rename(versions.join(&version), versions.join(alpine::staged_name(&version, job)))?;
        }
        // The menus are generated again with the next image.
        tx.execute("DELETE FROM settings WHERE key='alpine_boot_menus_version'", [])?;
        tx.commit()?;
        File::open(versions)?.sync_all()?;
        freed += clean(versions, owner)?;
    }
    Ok(Outcome::Removed(freed))
}

/// Deletes what was set aside, including by a removal that was interrupted.
fn clean(versions: &Path, owner: u32) -> io::Result<u64> {
    let mut freed = 0;
    for name in folders(versions, owner, alpine::staged)? {
        let folder = versions.join(name);
        freed += alpine::size(&folder);
        fs::remove_dir_all(folder)?;
    }
    Ok(freed)
}

/// All the matching directories, or an error when one of them is not the worker's own.
fn folders(versions: &Path, owner: u32, wanted: fn(&str) -> bool) -> io::Result<Vec<String>> {
    let mut folders = Vec::new();
    for entry in fs::read_dir(versions)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok().filter(|name| wanted(name)) else {
            continue;
        };
        let info = fs::symlink_metadata(entry.path())?;
        if !info.is_dir() || info.uid() != owner || info.mode() & 0o022 != 0 {
            return Err(storage::invalid("dossier Alpine non protégé"));
        }
        folders.push(name);
    }
    Ok(folders)
}

#[cfg(test)]
mod tests;
