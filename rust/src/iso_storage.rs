// SPDX-License-Identifier: LGPL-3.0-only

use crate::{setting, worker::storage};
use rusqlite::Connection;
use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Path, PathBuf},
};

pub(crate) const KEY: &str = "iso_storage_path";
pub(crate) const ENV: &str = "PXE_ISO_STORAGE_PATH";
const MARKER: &str = ".pxe-iso-storage-v1";

pub(crate) fn validate(value: &str) -> io::Result<Option<&Path>> {
    if value.is_empty() {
        return Ok(None);
    }
    let path = Path::new(value);
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Stockage ISO non autorisé");
    if value.len() > 1024 || value.chars().any(char::is_control) || path.file_name().is_none() {
        return Err(invalid());
    }
    let directory = storage::directory(path, false)?.ok_or_else(invalid)?;
    if storage::marker(&directory, MARKER)? != b"pxe-iso-storage-v1\n" {
        return Err(invalid());
    }
    Ok(Some(path))
}

pub(crate) fn configured(db: &Connection) -> rusqlite::Result<String> {
    setting(db, KEY)
}

pub(crate) fn http_root() -> PathBuf {
    env::var_os("HTTP_ROOT")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("/srv/http"), PathBuf::from)
}

pub(crate) fn inbox(configured: &str) -> PathBuf {
    if configured.is_empty() {
        http_root().join("media/inbox")
    } else {
        Path::new(configured).join("inbox")
    }
}

/// The mount namespace used by the console, including Docker bind mounts.
pub(crate) fn mounted_locations() -> BTreeSet<String> {
    let Ok(mounts) = fs::read_to_string("/proc/self/mountinfo") else {
        return BTreeSet::new();
    };
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace().skip(4);
            let path = fields.next()?;
            let options = fields.next()?;
            options
                .split(',')
                .any(|option| option == "rw")
                .then(|| PathBuf::from(path.replace("\\040", " ").replace("\\134", "\\")))
        })
        .filter(|path| path != Path::new("/") && path.file_name().is_some())
        .take(512)
        .flat_map(|path| [path.join("pxe-iso"), path])
        .filter_map(|path| {
            let value = path.into_os_string().into_string().ok()?;
            validate(&value).ok().flatten()?;
            Some(value)
        })
        .collect()
}

pub(crate) fn busy(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM os_images
           WHERE enabled=1 AND extract_method='iso_extract' AND status IN ('pending','downloading'))
         OR EXISTS(SELECT 1 FROM init_jobs WHERE job_type IN (?1,?2) AND status IN ('pending','running'))",
        [crate::media::JOB, crate::media::REDHAT_JOB],
        |row| row.get(0),
    )
}
