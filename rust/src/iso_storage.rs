// SPDX-License-Identifier: LGPL-3.0-only

use crate::{setting, worker::storage};
use rusqlite::Connection;
use serde::Serialize;
use std::{
    collections::BTreeSet,
    env, fs, io,
    fs::{File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

pub(crate) const KEY: &str = "iso_storage_path";
pub(crate) const ENV: &str = "PXE_ISO_STORAGE_PATH";
const MARKER: &str = ".pxe-iso-storage-v1";
const MARKER_CONTENT: &[u8] = b"pxe-iso-storage-v1\n";
const READ_ONLY: &str = "Volume monté en lecture seule.";
const DIRECTORY_ACCESS: &str = "La console ne peut pas ouvrir ce dossier.";
pub(crate) const RETAINED: &str = ".pxe-retained-iso-v1";

pub(crate) fn validate(value: &str) -> io::Result<Option<&Path>> {
    if value.is_empty() {
        return Ok(None);
    }
    let path = Path::new(value);
    approved_directory(path, value)?;
    Ok(Some(path))
}

fn approved_directory(path: &Path, value: &str) -> io::Result<File> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Stockage ISO non autorisé");
    if value.len() > 1024 || value.chars().any(char::is_control) || path.file_name().is_none() {
        return Err(invalid());
    }
    let directory = storage::directory(path, false)?.ok_or_else(invalid)?;
    if storage::marker(&directory, MARKER)? != MARKER_CONTENT {
        return Err(invalid());
    }
    Ok(directory)
}

fn read_only(directory: &File) -> io::Result<bool> {
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // fstatvfs initializes the buffer on success and checks the actual mount of this FD.
    if unsafe { libc::fstatvfs(directory.as_raw_fd(), stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stats.assume_init() }.f_flag & libc::ST_RDONLY != 0)
}

pub(crate) fn validate_choice(value: &str) -> io::Result<()> {
    if !value.is_empty() {
        let directory = approved_directory(Path::new(value), value)?;
        if read_only(&directory)? {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, READ_ONLY));
        }
    }
    Ok(())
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
fn writable_mounts() -> BTreeSet<PathBuf> {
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
        .collect()
}

#[derive(Serialize)]
pub(crate) struct DirectoryEntry {
    name: String,
    path: String,
    unavailable: Option<&'static str>,
    note: Option<&'static str>,
}

#[derive(Serialize)]
pub(crate) struct Browser {
    path: Option<String>,
    parent: Option<String>,
    selectable: bool,
    selection_reason: Option<&'static str>,
    directories: Vec<DirectoryEntry>,
    truncated: bool,
}

fn browser_roots(configured: &str) -> BTreeSet<PathBuf> {
    let system = ["/dev", "/etc", "/proc", "/sys", "/run", "/usr"];
    ["/mnt", "/media", "/srv", "/run/media"]
        .into_iter()
        .map(PathBuf::from)
        .chain(writable_mounts().into_iter().filter(|mount| {
            !system.iter().any(|prefix| mount.starts_with(prefix))
        }))
        .chain(validate(configured).ok().flatten().map(Path::to_path_buf))
        .collect()
}

pub(crate) fn browse(configured: &str, requested: &str) -> io::Result<Browser> {
    let roots = browser_roots(configured);
    let unavailable = || io::Error::new(io::ErrorKind::NotFound, "Dossier ISO inaccessible");
    let mut result = Browser {
        path: None,
        parent: None,
        selectable: false,
        selection_reason: None,
        directories: Vec::new(),
        truncated: false,
    };
    if requested.is_empty() {
        result.directories = roots
            .into_iter()
            .filter_map(|root| {
                let directory = storage::directory(&root, false).ok().flatten()?;
                let path = root.into_os_string().into_string().ok()?;
                Some(DirectoryEntry {
                    name: path.clone(),
                    path,
                    unavailable: (!can_list(&directory)).then_some(DIRECTORY_ACCESS),
                    note: mount_note(&directory),
                })
            })
            .collect();
        return Ok(result);
    }
    let path = Path::new(requested);
    if requested.len() > 1024
        || requested.chars().any(char::is_control)
        || (!roots.iter().any(|root| path.starts_with(root)) && validate(requested).is_err())
    {
        return Err(unavailable());
    }
    let directory = storage::directory(path, false)?.ok_or_else(unavailable)?;
    if !can_list(&directory) {
        return Err(unavailable());
    }
    result.path = Some(requested.to_owned());
    result.parent = path
        .parent()
        .filter(|parent| roots.iter().any(|root| parent.starts_with(root)))
        .and_then(Path::to_str)
        .map(str::to_owned);
    result.selection_reason = mount_note(&directory).or_else(|| {
        match storage::marker(&directory, MARKER) {
            Ok(content) if content == MARKER_CONTENT => None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Some("Dossier à préparer sur le serveur. Le fichier d’autorisation manque.")
            }
            _ => Some("Fichier d’autorisation invalide ou illisible par la console."),
        }
    });
    result.selectable = result.selection_reason.is_none();
    const LIMIT: usize = 256;
    result.directories = fs::read_dir(storage::descriptor_path(&directory))?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') || name.chars().any(char::is_control) {
                return None;
            }
            let child = path.join(&name);
            let path = child.to_str()?.to_owned();
            // Report only immediate entries from the already authorized listing.
            // Inspect children through the open parent and never follow a link.
            let (unavailable, note) = if path.len() > 1024 {
                (Some("Chemin trop long pour le sélecteur."), None)
            } else if let Ok(info) = entry.metadata() {
                if !info.is_dir() {
                    return None;
                }
                if info.uid() != 0 || info.mode() & 0o022 != 0 {
                    (Some("Ce dossier doit appartenir à root et être protégé en écriture."), None)
                } else {
                    match OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                        .open(storage::descriptor_path(&directory).join(&name))
                    {
                        Ok(child) if can_list(&child) => (None, mount_note(&child)),
                        _ => (Some(DIRECTORY_ACCESS), None),
                    }
                }
            } else {
                (Some(DIRECTORY_ACCESS), None)
            };
            Some(DirectoryEntry {
                name,
                path,
                unavailable,
                note,
            })
        })
        .take(LIMIT + 1)
        .collect();
    result.truncated = result.directories.len() > LIMIT;
    result.directories.truncate(LIMIT);
    result.directories.sort_unstable_by(|left, right| left.name.cmp(&right.name));
    Ok(result)
}

fn can_list(directory: &File) -> bool {
    // Listing needs both read and search permission, including for effective IDs and ACLs.
    (unsafe {
        libc::faccessat(
            directory.as_raw_fd(),
            c".".as_ptr(),
            libc::R_OK | libc::X_OK,
            libc::AT_EACCESS,
        )
    }) == 0
}

fn mount_note(directory: &File) -> Option<&'static str> {
    match read_only(directory) {
        Ok(true) => Some(READ_ONLY),
        Ok(false) => None,
        Err(_) => Some("Impossible de vérifier si le volume est accessible en écriture."),
    }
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
