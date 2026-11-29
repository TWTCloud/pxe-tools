// SPDX-License-Identifier: LGPL-3.0-only

use crate::{setting, worker::storage};
use rusqlite::Connection;
use std::{
    collections::BTreeSet,
    env, fs, io,
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub(crate) const KEY: &str = "iso_storage_path";
pub(crate) const ENV: &str = "PXE_ISO_STORAGE_PATH";
const MARKER: &str = ".pxe-iso-storage-v1";
pub(crate) const RETAINED: &str = ".pxe-retained-iso-v1";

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

/// A root-owned record beside the kernel identifies the volume used to prepare
/// this ISO. Changing the default does not change existing boot URLs.
pub(crate) fn retained_directory(root: &Path, image: &Path) -> io::Result<Option<File>> {
    retained_directory_for(root, image, RETAINED)
}

pub(crate) fn retained_directory_for(root: &Path, image: &Path, record: &str) -> io::Result<Option<File>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Emplacement de l’ISO invalide");
    let relative = image.strip_prefix(root.join("netboot")).map_err(|_| invalid())?;
    let mut components = relative.iter().map(|part| part.to_str().unwrap_or(""));
    let identity = (components.next(), components.next(), components.next(), components.next());
    if !matches!(identity, (Some("ubuntu" | "proxmox"), Some(version), Some("amd64" | "arm64"), None)
        if crate::images::safe_netboot_component(version))
    {
        return Ok(None);
    }
    match fs::symlink_metadata(image.join(record)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => { other?; }
    }
    let image_directory = storage::directory(image, false)?.ok_or_else(invalid)?;
    let marker = storage::marker(&image_directory, record)?;
    let volume = std::str::from_utf8(&marker).map_err(|_| invalid())?;
    let volume = validate(volume.strip_suffix('\n').ok_or_else(invalid)?)?.ok_or_else(invalid)?;
    storage::directory(&volume.join("pxe-netboot-iso").join(relative), false)?
        .map(Some)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ISO indisponible sur son volume"))
}

pub(crate) fn open_retained(root: &Path, image: &Path) -> io::Result<Option<File>> {
    let Some(directory) = retained_directory(root, image)? else {
        return Ok(None);
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(storage::descriptor_path(&directory).join("source.iso"))?;
    let info = file.metadata()?;
    if !storage::protected_file(&info) || info.len() == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "ISO conservée invalide"));
    }
    Ok(Some(file))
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
