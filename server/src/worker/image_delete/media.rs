// SPDX-License-Identifier: AGPL-3.0-only

//! Le retrait d’un média importé. Renommer son dossier est la décision : avant, rien n’a changé ;
//! après, une reprise n’a plus qu’à finir le nettoyage.

use super::{staged_name, storage, ErrorBox};
use crate::{
    imported_media::{in_use, size, MediaKey},
    iso_storage,
    media::digest,
};
use rusqlite::{Connection, TransactionBehavior};
use serde::Deserialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const MANIFEST_LIMIT: u64 = 32768;
const ISO: &str = "source.iso";

pub(super) enum Outcome {
    Removed(u64),
    Refused(String),
}

pub(super) fn report(freed: u64) -> String {
    let tenths = |unit: u64| (freed + unit / 20) / (unit / 10);
    let giga = tenths(1_000_000_000);
    if giga >= 10 {
        format!("Média retiré. {},{} Go libérés.", giga / 10, giga % 10)
    } else {
        format!("Média retiré. {} Mo libérés.", freed.div_ceil(1_000_000))
    }
}

pub(super) fn remove(
    db: &mut Connection,
    job: i64,
    http: &Path,
    media: &MediaKey,
) -> Result<Outcome, ErrorBox> {
    let (parent, name) = media.location(http);
    let Some(directory) = storage::directory(&parent, false)? else {
        return Ok(Outcome::Removed(0));
    };
    let cache = storage::directory(&http.join("media/windows-cache"), false)?;
    let place = Place {
        parent: storage::descriptor_path(&directory),
        name,
        job,
        owner: 0,
    };
    // La fiche posée à côté du noyau dit sur quel volume l’ISO est gardée.
    let volume = |folder: &str| -> io::Result<Option<File>> {
        match media {
            MediaKey::Proxmox { .. } => iso_storage::retained_directory_in(
                http,
                &parent.join(name),
                &parent.join(folder),
                iso_storage::RETAINED,
            ),
            _ => Ok(None),
        }
    };
    if let Some(refusal) = set_aside(db, media, &place, || volume(name).map(drop))? {
        return Ok(Outcome::Refused(refusal));
    }
    directory.sync_all()?;
    let cache = cache.as_ref().map(storage::descriptor_path);
    let freed = clean(media, &place, cache.as_deref(), |folder| {
        let Some(volume) = volume(folder)? else {
            return Ok(0);
        };
        let freed = remove_file(&storage::descriptor_path(&volume).join(ISO), 0)?;
        volume.sync_all()?;
        Ok(freed)
    })?;
    directory.sync_all()?;
    Ok(Outcome::Removed(freed))
}

/// Met le média de côté, ou dit pourquoi il doit rester. La transaction empêche qu’une installation
/// soit programmée entre la vérification et le renommage.
fn set_aside(
    db: &mut Connection,
    media: &MediaKey,
    place: &Place<'_>,
    volume: impl FnOnce() -> io::Result<()>,
) -> Result<Option<String>, ErrorBox> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if place.decided()? || !place.owned(media)? {
        return Ok(None);
    }
    let users = media.users(&tx)?;
    if !users.is_empty() {
        return Ok(Some(in_use(&users, false)));
    }
    if matches!(media, MediaKey::WindowsImage(_)) && place.shared(media)? {
        return Ok(Some("Un autre média Windows utilise cette image. Retirez-le d’abord.".into()));
    }
    if let Err(error) = volume() {
        eprintln!("Media removal #{}: retained ISO: {error}", place.job);
        return Ok(Some("Le volume qui garde l’ISO de ce média est indisponible. Rebranchez-le, puis recommencez.".into()));
    }
    fs::rename(place.folder(), place.staged())?;
    tx.commit()?;
    Ok(None)
}

/// Efface ce qui est de côté, y compris le reste d’un retrait interrompu.
fn clean(
    media: &MediaKey,
    place: &Place<'_>,
    cache: Option<&Path>,
    remove_iso: impl Fn(&str) -> io::Result<u64>,
) -> io::Result<u64> {
    // Un média réimporté depuis partage l’ISO et le cache : ils sont à lui désormais.
    let replaced = exists(&place.folder())?;
    let mut freed = 0;
    for name in place.leftovers()? {
        let staged = place.parent.join(&name);
        if !replaced {
            freed += remove_iso(&name)?;
            match (media, cache) {
                (MediaKey::WindowsIso(iso), Some(cache)) => {
                    freed += clear_cache(cache, &staged, iso, place.owner)?;
                }
                (MediaKey::WindowsImage(image), Some(cache)) => {
                    for (iso, record) in records(cache)? {
                        if record.is_some_and(|record| record == *image) {
                            forget(cache, &iso, place.owner)?;
                        }
                    }
                }
                _ => {}
            }
        }
        freed += size(&staged, 1)?;
        fs::remove_dir_all(&staged)?;
    }
    Ok(freed)
}

struct Place<'a> {
    parent: PathBuf,
    name: &'a str,
    job: i64,
    owner: u32,
}

impl Place<'_> {
    fn folder(&self) -> PathBuf {
        self.parent.join(self.name)
    }

    fn staged(&self) -> PathBuf {
        self.parent.join(staged_name(self.name, self.job))
    }

    fn decided(&self) -> io::Result<bool> {
        exists(&self.staged())
    }

    /// Le dossier existe et TWT Deploy l’a lui-même préparé : tout autre dossier est une erreur.
    fn owned(&self, media: &MediaKey) -> io::Result<bool> {
        let folder = self.folder();
        if !exists(&folder)? {
            return Ok(false);
        }
        self.protected_folder(&folder)?;
        let marked = media.marks().iter().any(|mark| {
            fs::symlink_metadata(folder.join(mark))
                .is_ok_and(|info| info.is_file() && info.uid() == self.owner)
        });
        if !marked {
            return Err(storage::invalid("Dossier non préparé par TWT Deploy"));
        }
        Ok(true)
    }

    fn protected_folder(&self, folder: &Path) -> io::Result<()> {
        let info = fs::symlink_metadata(folder)?;
        if !info.is_dir() || info.uid() != self.owner || info.mode() & 0o022 != 0 {
            return Err(storage::invalid("Dossier de média non protégé"));
        }
        Ok(())
    }

    fn shared(&self, media: &MediaKey) -> io::Result<bool> {
        for mark in media.marks() {
            match fs::symlink_metadata(self.folder().join(mark)) {
                Ok(info) if info.nlink() > 1 => return Ok(true),
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(false)
    }

    fn leftovers(&self) -> io::Result<Vec<String>> {
        let prefix = format!("{}.pxe-delete-", self.name);
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.parent)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str().filter(|name| {
                name.strip_prefix(&prefix).is_some_and(|job| {
                    !job.is_empty() && job.bytes().all(|byte| byte.is_ascii_digit())
                })
            }) else {
                continue;
            };
            self.protected_folder(&self.parent.join(name))?;
            names.push(name.to_owned());
        }
        Ok(names)
    }
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Efface un fichier ordinaire et rend sa place, nulle s’il porte encore un autre nom.
fn remove_file(path: &Path, owner: u32) -> io::Result<u64> {
    let info = match fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    if !info.is_file() || info.uid() != owner {
        return Err(storage::invalid("Fichier de média non protégé"));
    }
    fs::remove_file(path)?;
    Ok(if info.nlink() == 1 { info.len() } else { 0 })
}

#[derive(Deserialize)]
struct Installation {
    install_image: String,
    install_sha256: String,
}

fn installation(path: &Path) -> Option<Installation> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    file.take(MANIFEST_LIMIT + 1).read_to_end(&mut raw).ok()?;
    if raw.len() as u64 > MANIFEST_LIMIT {
        return None;
    }
    serde_json::from_slice::<Installation>(&raw).ok().filter(|value| {
        matches!(value.install_image.as_str(), "install.wim" | "install.esd") && digest(&value.install_sha256)
    })
}

/// Les ISO déjà extraites, et l’image que chacune a donnée si sa fiche se lit encore.
fn records(cache: &Path) -> io::Result<Vec<(String, Option<String>)>> {
    let mut records = Vec::new();
    for entry in fs::read_dir(cache)? {
        let entry = entry?;
        let name = entry.file_name();
        let iso = name
            .to_str()
            .and_then(|name| name.strip_prefix("iso-")?.strip_suffix(".json"))
            .filter(|iso| digest(iso));
        if let Some(iso) = iso {
            let image = installation(&entry.path()).map(|record| record.install_sha256);
            records.push((iso.to_owned(), image));
        }
    }
    Ok(records)
}

/// Sans sa fiche, une ISO réimportée est extraite de nouveau au lieu de chercher une image effacée.
fn forget(cache: &Path, iso: &str, owner: u32) -> io::Result<()> {
    for suffix in ["json", "no-winpe"] {
        remove_file(&cache.join(format!("iso-{iso}.{suffix}")), owner)?;
    }
    Ok(())
}

/// L’image extraite de l’ISO existe sous deux noms, le média et le cache : effacer le premier seul ne
/// libérerait rien. Celle qu’une autre ISO ou une archive WinPE utilise reste.
fn clear_cache(cache: &Path, staged: &Path, iso: &str, owner: u32) -> io::Result<u64> {
    forget(cache, iso, owner)?;
    let Some(source) = installation(&staged.join("media.json")) else {
        return Ok(0);
    };
    let mut freed = remove_file(&staged.join(&source.install_image), owner)?;
    let wanted = records(cache)?
        .iter()
        .any(|(_, image)| image.as_ref().is_none_or(|image| *image == source.install_sha256));
    let folder = cache.join(&source.install_sha256);
    let image = folder.join(&source.install_image);
    let alone = fs::symlink_metadata(&folder).is_ok_and(|info| info.is_dir())
        && fs::symlink_metadata(&image).is_ok_and(|info| info.nlink() == 1);
    if !wanted && alone {
        freed += remove_file(&image, owner)?;
        fs::remove_dir(&folder)?;
    }
    Ok(freed)
}

#[cfg(test)]
mod tests;
