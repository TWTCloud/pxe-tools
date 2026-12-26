// SPDX-License-Identifier: LGPL-3.0-only

use crate::{connect, setting, worker::storage};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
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
pub(crate) const CREATE_JOB: &str = "image:create_iso_directory";
/// Size of the blocks whose digests the record of a retained ISO lists, as retained_iso.py writes them.
pub(crate) const BLOCK: u64 = 1 << 20;
// The largest medium, 64 GiB, has 65 536 digests of 65 bytes.
const RECORD_LIMIT: u64 = 8 << 20;
const STORAGE_ROOTS: [&str; 4] = ["/mnt", "/media", "/srv", "/run/media"];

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
    Ok(retained(root, image, record)?.map(|(directory, _)| directory))
}

/// The directory that keeps the ISO, and what its record says after the volume.
fn retained(root: &Path, image: &Path, record: &str) -> io::Result<Option<(File, String)>> {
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
    let content = storage::protected_content(&image_directory, record, RECORD_LIMIT)?;
    let content = String::from_utf8(content).map_err(|_| invalid())?;
    let (volume, verification) = content.split_once('\n').ok_or_else(invalid)?;
    let volume = validate(volume)?.ok_or_else(invalid)?;
    let directory = storage::directory(&volume.join("pxe-netboot-iso").join(relative), false)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ISO indisponible sur son volume"))?;
    Ok(Some((directory, verification.to_owned())))
}

fn changed_iso() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "L’ISO conservée diffère de celle qui a été vérifiée")
}

/// An ISO kept on a volume whose owner may change it: only bytes that are still those
/// that were verified come out of it.
pub(crate) struct RetainedIso {
    file: File,
    size: u64,
    digests: Vec<String>,
}

impl RetainedIso {
    /// `verification` holds the size of the verified ISO, then the digest of each block.
    fn new(file: File, verification: &str) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "ISO conservée sans empreintes valides");
        let mut lines = verification.lines();
        let size: u64 = lines.next().and_then(|line| line.parse().ok()).ok_or_else(invalid)?;
        let digests: Vec<_> = lines.map(str::to_owned).collect();
        if size == 0 || digests.len() as u64 != size.div_ceil(BLOCK) {
            return Err(invalid());
        }
        if file.metadata()?.len() != size {
            return Err(changed_iso());
        }
        Ok(Self { file, size, digests })
    }

    pub(crate) fn len(&self) -> u64 {
        self.size
    }

    /// Read one block once, and return those same bytes only if they match its digest.
    pub(crate) fn block(&self, index: u64) -> io::Result<Vec<u8>> {
        let offset = index * BLOCK;
        let mut data = vec![0; (self.size - offset).min(BLOCK) as usize];
        self.file.read_exact_at(&mut data, offset)?;
        let digest: String = Sha256::digest(&data).iter().map(|byte| format!("{byte:02x}")).collect();
        if digest != self.digests[index as usize] {
            return Err(changed_iso());
        }
        Ok(data)
    }
}

pub(crate) fn open_retained(root: &Path, image: &Path) -> io::Result<Option<RetainedIso>> {
    let Some((directory, verification)) = retained(root, image, RETAINED)? else {
        return Ok(None);
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(storage::descriptor_path(&directory).join("source.iso"))?;
    if !storage::protected_file(&file.metadata()?) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "ISO conservée invalide"));
    }
    RetainedIso::new(file, &verification).map(Some)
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
    pub(crate) can_create: bool,
    selection_reason: Option<&'static str>,
    directories: Vec<DirectoryEntry>,
    truncated: bool,
}

fn browser_roots(configured: &str) -> BTreeSet<PathBuf> {
    let system = ["/dev", "/etc", "/proc", "/sys", "/run", "/usr"];
    STORAGE_ROOTS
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
        can_create: false,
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
    result.can_create = creation_location(path) && read_only(&directory).is_ok_and(|value| !value);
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

fn creation_location(parent: &Path) -> bool {
    let tftp = env::var_os("TFTP_ROOT").map_or_else(|| PathBuf::from("/srv/tftp"), PathBuf::from);
    STORAGE_ROOTS.iter().any(|root| parent.starts_with(root))
        && ![http_root(), tftp]
            .iter()
            .any(|root| parent.starts_with(root))
}

#[derive(Deserialize, Serialize)]
pub(crate) struct DirectoryRequest {
    pub parent: String,
    pub name: String,
}

impl DirectoryRequest {
    pub(crate) fn destination(&self) -> io::Result<PathBuf> {
        let parent = Path::new(&self.parent);
        let name = &self.name;
        if self.parent.len() > 1024
            || self.parent.chars().any(char::is_control)
            || !creation_location(parent)
            || name.is_empty()
            || name.len() > 128
            || name.starts_with('.')
            || name.trim() != name
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Emplacement ou nom de dossier invalide.",
            ));
        }
        let destination = parent.join(name);
        if destination.as_os_str().len() > 1024 || !creation_location(&destination) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Emplacement ou nom de dossier invalide.",
            ));
        }
        Ok(destination)
    }

    fn create(&self) -> io::Result<()> {
        self.destination()?;
        let parent = storage::directory(Path::new(&self.parent), false)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Dossier parent absent."))?;
        if read_only(&parent)? {
            return Err(io::Error::new(io::ErrorKind::ReadOnlyFilesystem, READ_ONLY));
        }
        let target = storage::descriptor_path(&parent).join(&self.name);
        fs::DirBuilder::new().mode(0o755).create(&target)?;
        let prepared = (|| {
            let directory = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(&target)?;
            directory.set_permissions(fs::Permissions::from_mode(0o755))?;
            let marker_path = storage::descriptor_path(&directory).join(MARKER);
            let mut marker = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o644)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&marker_path)?;
            let written = marker
                .set_permissions(fs::Permissions::from_mode(0o644))
                .and_then(|()| marker.write_all(MARKER_CONTENT))
                .and_then(|()| marker.sync_all());
            if written.is_err() {
                let _ = fs::remove_file(marker_path);
            }
            written
        })();
        if prepared.is_err() {
            let _ = fs::remove_dir(target);
        }
        prepared
    }
}

pub(crate) fn queue_creation(
    db: &mut Connection,
    request: &DirectoryRequest,
) -> Result<i64, Box<dyn std::error::Error + Send + Sync>> {
    let payload = serde_json::to_string(request)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing = tx.query_row(
        "SELECT id FROM init_jobs WHERE job_type=?1 AND log=?2 AND status IN ('pending','running')",
        params![CREATE_JOB, payload], |row| row.get(0),
    ).optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO init_jobs(job_type,status,message,log)
         VALUES(?1,'pending','Création d’un dossier ISO demandée',?2)",
        params![CREATE_JOB, payload],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

pub(crate) fn run_creation(
    database: &Path,
    id: i64,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let payload: Option<String> = tx.query_row(
        "UPDATE init_jobs SET status='running',started_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND job_type=?2 AND status='pending' RETURNING log",
        params![id, CREATE_JOB], |row| row.get(0),
    ).optional()?;
    let Some(payload) = payload else {
        return Ok(());
    };
    let request: DirectoryRequest = serde_json::from_str(&payload)?;
    let (state, message, progress) = match request.create() {
        Ok(()) => ("success", "Dossier ISO créé.", 100),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            ("failed", "Un dossier ou un fichier porte déjà ce nom.", 0)
        }
        Err(error) if error.kind() == io::ErrorKind::ReadOnlyFilesystem => ("failed", READ_ONLY, 0),
        Err(error) => {
            eprintln!("Création du dossier ISO refusée : {error}");
            (
                "failed",
                "Impossible de créer le dossier à cet emplacement. Choisissez un autre dossier.",
                0,
            )
        }
    };
    tx.execute(
        "UPDATE init_jobs SET status=?2,message=?3,progress_percent=?4,log=NULL,
         ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status='running'",
        params![id, state, message, progress],
    )?;
    tx.commit()?;
    Ok(())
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
