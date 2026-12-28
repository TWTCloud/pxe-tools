// SPDX-License-Identifier: AGPL-3.0-only

//! Les médias importés de Proxmox VE, Red Hat et Windows présents sur le serveur, même incomplets :
//! un média abîmé doit pouvoir se retirer.

use crate::catalog::proxmox::Product;
use super::{linux_boot, winpe, ErrorBox};
use crate::{
    deployment_model,
    imported_media::{self, MediaKey},
    iso_storage, media,
};
use rusqlite::{Connection, OptionalExtension};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

pub(super) struct Item {
    pub(super) key: MediaKey,
    pub(super) title: String,
    pub(super) version: Option<String>,
    pub(super) arch: String,
    pub(super) editions: Vec<String>,
    /// Place rendue par le retrait ; inconnue si la console ne peut pas lire le dossier.
    pub(super) size: Option<u64>,
    pub(super) ready: bool,
    pub(super) managed: bool,
}

pub(super) fn list(db: &Connection, root: &Path) -> Result<Vec<Item>, ErrorBox> {
    let mut items = proxmox(db, root, Product::Ve)?;
    items.extend(proxmox(db, root, Product::Backup)?);
    items.extend(dvds(root, "rhel9"));
    items.extend(dvds(root, "sles"));
    items.extend(windows(root));
    Ok(items)
}

pub(super) fn find(db: &Connection, root: &Path, key: &MediaKey) -> Result<Option<Item>, ErrorBox> {
    Ok(list(db, root)?.into_iter().find(|item| item.key == *key))
}

fn folders(parent: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn proxmox(db: &Connection, root: &Path, product: Product) -> Result<Vec<Item>, ErrorBox> {
    let family = product.family();
    let library = root.join("netboot").join(family);
    let mut items = Vec::new();
    for version in folders(&library).into_iter().rev() {
        for arch in ["amd64", "arm64"] {
            let folder = library.join(&version).join(arch);
            let Some(key) = MediaKey::parse(&format!("{family}/{version}/{arch}")) else {
                continue;
            };
            let managed = folder.join(".managed-answer").is_file();
            if !fs::symlink_metadata(&folder).is_ok_and(|info| info.is_dir())
                || !(managed || folder.join("linux").is_file())
            {
                continue;
            }
            // Une ancienne image Proxmox garde sa fiche, et sa propre suppression.
            let recorded = db
                .query_row(
                    "SELECT 1 FROM os_images WHERE distro=?3 AND version_full=?1 AND arch=?2",
                    [version.as_str(), arch, family],
                    |_| Ok(()),
                )
                .optional()?;
            if recorded.is_some() {
                continue;
            }
            let retained = match iso_storage::open_retained(root, &folder) {
                Ok(Some(iso)) => iso.len(),
                _ => 0,
            };
            items.push(Item {
                key,
                title: format!("{} {version}", product.title()),
                version: Some(version.clone()),
                arch: arch.into(),
                editions: Vec::new(),
                size: imported_media::size(&folder, 1).ok().map(|size| size + retained),
                ready: linux_boot::proxmox_ready(root, &version, arch, product),
                managed,
            });
        }
    }
    Ok(items)
}

fn dvds(root: &Path, kind: &str) -> Vec<Item> {
    let library = root.join("media").join(kind);
    let mut items: Vec<_> = folders(&library)
        .into_iter()
        .filter(|name| media::digest(name))
        .filter_map(|sha256| {
            let folder = library.join(&sha256);
            let (family, (version, arch, ready)) = if kind == "sles" {
                let (arch, ready) = linux_boot::sles_media(&folder)?;
                ("sles", (crate::catalog::suse::SLES.into(), arch, ready))
            } else {
                ("rhel", linux_boot::rhel_media(&folder)?)
            };
            Some(Item {
                key: MediaKey::parse(&format!("{kind}/{sha256}"))?,
                title: format!("{} {version}", deployment_model::label(family)),
                version: Some(version),
                arch,
                editions: Vec::new(),
                size: tree_size(&folder),
                ready,
                managed: true,
            })
        })
        .collect();
    items.sort_by(|a, b| b.version.cmp(&a.version).then(a.arch.cmp(&b.arch)));
    items
}

/// Un DVD Red Hat compte des milliers de fichiers qui ne changent plus : il n’est mesuré qu’une fois.
fn tree_size(folder: &Path) -> Option<u64> {
    static SIZES: Mutex<BTreeMap<PathBuf, (SystemTime, u64)>> = Mutex::new(BTreeMap::new());
    let prepared = fs::symlink_metadata(folder.join(".pxe-media.json")).ok()?.modified().ok()?;
    let known = SIZES.lock().ok()?.get(folder).copied();
    if let Some((_, size)) = known.filter(|(date, _)| *date == prepared) {
        return Some(size);
    }
    let size = imported_media::size(folder, 1).ok()?;
    SIZES.lock().ok()?.insert(folder.to_owned(), (prepared, size));
    Some(size)
}

fn windows(root: &Path) -> Vec<Item> {
    let item = |key, title, editions, size, ready| Item {
        key,
        title,
        version: None,
        arch: "amd64".into(),
        editions,
        size,
        ready,
        managed: true,
    };
    let mut items = Vec::new();
    let mut used = BTreeSet::new();
    let library = root.join("media/windows");
    for sha256 in folders(&library).into_iter().filter(|name| media::digest(name)) {
        let folder = library.join(&sha256);
        if !folder.join("media.json").is_file() {
            continue;
        }
        let media = winpe::iso_contents(root, &sha256);
        used.extend(media.install_sha256);
        items.push(item(
            MediaKey::WindowsIso(sha256),
            iso_title(&media.editions),
            media.editions,
            // L’image est aussi dans le cache, d’où elle part avec le média.
            imported_media::size(&folder, 2).ok(),
            media.ready,
        ));
    }
    let library = root.join("winpe/amd64");
    for id in folders(&library).into_iter().filter(|name| deployment_model::edition(name)) {
        let folder = library.join(&id);
        let media = winpe::archive_contents(&folder);
        used.extend(media.install_sha256);
        let managed = folder.join(".pxe-bundle-sha256").is_file();
        items.push(Item {
            managed,
            ..item(
                MediaKey::WinPe(id.clone()),
                format!("Archive WinPE {id}"),
                media.editions,
                imported_media::size(&folder, 1).ok(),
                media.ready,
            )
        });
    }
    let cache = root.join("media/windows-cache");
    let recorded = winpe::cached_sizes(&cache);
    for sha256 in folders(&cache).into_iter().filter(|name| media::digest(name) && !used.contains(name)) {
        // Le dossier d’une image tirée d’une ISO n’est lisible que par root : sa fiche en dit la taille.
        let size = imported_media::size(&cache.join(&sha256), 1)
            .ok()
            .filter(|size| *size > 0)
            .or_else(|| recorded.get(&sha256).copied());
        let Some(size) = size else { continue };
        let title = format!("Image Windows {}", &sha256[..8]);
        items.push(item(MediaKey::WindowsImage(sha256), title, Vec::new(), Some(size), true));
    }
    items.sort_by(|a, b| a.title.cmp(&b.title));
    items
}

/// Les premiers mots communs aux éditions : « Windows 11 », « Windows Server 2025 ».
fn iso_title(editions: &[String]) -> String {
    let mut labels = editions.iter().map(|label| label.split_whitespace().collect::<Vec<_>>());
    let mut common = labels.next().unwrap_or_default();
    for words in labels {
        let shared = common.iter().zip(&words).take_while(|(a, b)| a == b).count();
        common.truncate(shared);
    }
    if common.len() < 2 {
        return "ISO Windows x64".into();
    }
    common.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, WindowsMedia};

    #[test]
    fn une_iso_windows_porte_le_nom_commun_de_ses_editions() {
        let title = |labels: &[&str]| iso_title(&labels.iter().map(|label| (*label).into()).collect::<Vec<_>>());
        assert_eq!(title(&["Windows 11 Famille", "Windows 11 Professionnel"]), "Windows 11");
        assert_eq!(title(&["Windows Server 2025 Standard"]), "Windows Server 2025 Standard");
        assert_eq!(title(&["Windows 11 Famille", "Windows 10 Famille"]), "ISO Windows x64");
        assert_eq!(title(&[]), "ISO Windows x64");
    }

    #[test]
    fn la_liste_reunit_les_medias_meme_incomplets() {
        let media = WindowsMedia::new(&[(1, "Core", "Windows 11 Famille")]);
        let root = &media.root;
        let folder = root.join("netboot/proxmox/9.2-1/amd64");
        fs::create_dir_all(&folder).unwrap();
        for name in ["linux", "initrd.gz", "source.iso", ".managed-answer"] {
            fs::write(folder.join(name), b"x").unwrap();
        }
        fs::create_dir_all(root.join("netboot/proxmox/9.2-1/arm64.pxe-delete-4")).unwrap();
        let rhel = root.join("media/rhel9").join("b".repeat(64));
        fs::create_dir_all(&rhel).unwrap();
        fs::write(rhel.join(".pxe-media.json"), br#"{"version":"9.9","arch":"arm64"}"#).unwrap();
        let used = root.join("media/windows-cache").join("a".repeat(64));
        let alone = root.join("media/windows-cache").join("c".repeat(64));
        for image in [&used, &alone] {
            fs::create_dir_all(image).unwrap();
            fs::write(image.join("install.wim"), b"image").unwrap();
        }

        let db = database();
        let items = list(&db, root).unwrap();
        let found: Vec<_> = items.iter().map(|item| (item.key.to_string(), item.title.as_str(), item.ready)).collect();
        assert_eq!(
            found,
            [
                ("proxmox/9.2-1/amd64".to_owned(), "Proxmox VE 9.2-1", true),
                (format!("rhel9/{}", "b".repeat(64)), "Red Hat Enterprise Linux 9.9", false),
                (format!("windows-image/{}", "c".repeat(64)), "Image Windows cccccccc", true),
                (format!("windows/{}", media.digest), "Windows 11 Famille", true),
            ]
        );
        assert_eq!(items[0].size, Some(4));
        assert_eq!(items[2].size, Some(5));

        db.execute(
            "INSERT INTO os_images(distro,version,version_full,arch) VALUES('proxmox','9.2-1','9.2-1','amd64')",
            [],
        )
        .unwrap();
        assert!(find(&db, root, &items[0].key).unwrap().is_none());
    }
}
