// SPDX-License-Identifier: AGPL-3.0-only

use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::BTreeSet,
    env, fs,
    os::unix::fs::DirBuilderExt,
    process::{Command, Stdio},
};

const INDEX: &str = "https://download.proxmox.com/iso/SHA256SUMS";
const SIGNATURE: &str = "https://download.proxmox.com/iso/SHA256SUMS.asc";
const KEYRING: &[u8] = include_bytes!("../../../docker/pxe-tools/keyrings/pxe-proxmox-release.gpg");
const CACHE: &str = "proxmox_iso_catalog";
const LIMIT: usize = 64 * 1024;
// The original preparation request encoded the architecture without a version.
pub(crate) const LEGACY_VERSION: &str = "9.2-1";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Product {
    #[default]
    Ve,
    Backup,
}

impl Product {
    pub(crate) const ALL: [Self; 2] = [Self::Ve, Self::Backup];

    pub(crate) fn from_family(family: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|product| product.family() == family)
    }

    pub(crate) fn family(self) -> &'static str {
        match self {
            Self::Ve => "proxmox",
            Self::Backup => "proxmox-backup",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Ve => "Proxmox VE",
            Self::Backup => "Proxmox Backup Server",
        }
    }

    pub(crate) fn supports(self, version: &str, arch: &str) -> bool {
        match self {
            Self::Ve => {
                matches!(arch, "amd64" | "arm64")
                    && release_parts(version).is_some_and(|parts| parts >= (9, 2, 1))
            }
            Self::Backup => {
                arch == "amd64"
                    && release_parts(version)
                        .is_some_and(|(major, minor, _)| major == 4 && minor >= 1)
            }
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Image {
    #[serde(default)]
    pub product: Product,
    pub version: String,
    pub arch: String,
    pub sha256: String,
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Snapshot {
    pub images: Vec<Image>,
    pub checked: bool,
    pub unavailable: bool,
}

pub(crate) fn snapshot(db: &Connection) -> rusqlite::Result<Snapshot> {
    let raw = crate::setting(db, CACHE)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

pub(crate) fn release_parts(value: &str) -> Option<(u32, u32, u32)> {
    fn component(value: &str) -> Option<u32> {
        let number = value.parse::<u32>().ok()?;
        (value.len() <= 4 && value == number.to_string()).then_some(number)
    }

    let (release, build) = value.split_once('-')?;
    let (major, minor) = release.split_once('.')?;
    Some((component(major)?, component(minor)?, component(build)?))
}

fn parse(index: &str) -> Option<Vec<Image>> {
    let mut images = Vec::new();
    let mut names = BTreeSet::new();
    for line in index.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_ascii_whitespace();
        let digest = fields.next()?;
        let name = fields.next()?.trim_start_matches('*');
        if !crate::media::digest(digest) || fields.next().is_some() || !names.insert(name) {
            return None;
        }
        let Some(stem) = name.strip_suffix(".iso") else {
            continue;
        };
        let (product, stem) = if let Some(stem) = stem.strip_prefix("proxmox-ve_") {
            (Product::Ve, stem)
        } else if let Some(stem) = stem.strip_prefix("proxmox-backup-server_") {
            (Product::Backup, stem)
        } else {
            continue;
        };
        let (version_name, arch) = stem
            .strip_suffix("-arm64")
            .map_or((stem, "amd64"), |version| (version, "arm64"));
        if match product {
            Product::Ve => release_parts(version_name).is_some(),
            Product::Backup => product.supports(version_name, arch),
        } {
            images.push(Image {
                product,
                version: version_name.into(),
                arch: arch.into(),
                sha256: digest.into(),
            });
        }
    }
    if names.is_empty() {
        return None;
    }
    images.sort_by_key(|image| {
        (
            image.product,
            Reverse(release_parts(&image.version)),
            image.arch.clone(),
        )
    });
    Some(images)
}

fn verify(index: &str, signature: &str) -> Option<()> {
    if index.len() > LIMIT || signature.len() > LIMIT || signature.is_empty() {
        return None;
    }
    let mut nonce = [0; 16];
    SystemRandom::new().fill(&mut nonce).ok()?;
    let dir = env::temp_dir().join(format!("pxe-proxmox-{:032x}", u128::from_ne_bytes(nonce)));
    fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
    let valid = (|| {
        let keyring = dir.join("release.gpg");
        let detached = dir.join("SHA256SUMS.asc");
        let checksums = dir.join("SHA256SUMS");
        fs::write(&keyring, KEYRING).ok()?;
        fs::write(&detached, signature).ok()?;
        fs::write(&checksums, index).ok()?;
        Command::new("gpgv")
            .arg("--homedir")
            .arg(&dir)
            .arg("--keyring")
            .arg(keyring)
            .arg(detached)
            .arg(checksums)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?
            .success()
            .then_some(())
    })();
    let _ = fs::remove_dir_all(&dir);
    valid
}

pub(super) fn refresh(
    db: &Connection,
    fetch: impl Fn(&str) -> Option<String>,
) -> Result<Option<usize>, super::ErrorBox> {
    let current = (|| {
        let index = fetch(INDEX)?;
        let signature = fetch(SIGNATURE)?;
        verify(&index, &signature)?;
        parse(&index)
    })();
    let count = current.as_ref().map(Vec::len);
    let next = match current {
        Some(images) => Snapshot {
            images,
            checked: true,
            unavailable: false,
        },
        None => Snapshot {
            unavailable: true,
            ..snapshot(db)?
        },
    };
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![CACHE, serde_json::to_string(&next)?],
    )?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_index_entries_include_older_incompatible_releases() {
        let checksum = "a".repeat(64);
        let index = [
            "proxmox-ve_8.4-1.iso",
            "proxmox-ve_9.3-1-arm64.iso",
            "proxmox-ve_9.10-1.iso",
            "proxmox-ve_9.3-1.iso",
            "proxmox-backup-server_4.1-1.iso",
            "proxmox-backup-server_4.2-1.iso",
            "proxmox-backup-server_4.2-1-arm64.iso",
            "proxmox-backup-server_3.4-1.iso",
            "proxmox-backup-server_5.1-1.iso",
        ]
        .into_iter()
        .map(|name| format!("{checksum}  {name}\n"))
        .collect::<String>();
        let images = parse(&index).unwrap();
        let releases: Vec<_> = images
            .iter()
            .map(|image| (image.product, image.version.as_str(), image.arch.as_str()))
            .collect();
        assert_eq!(
            releases,
            [
                (Product::Ve, "9.10-1", "amd64"),
                (Product::Ve, "9.3-1", "amd64"),
                (Product::Ve, "9.3-1", "arm64"),
                (Product::Ve, "8.4-1", "amd64"),
                (Product::Backup, "4.2-1", "amd64"),
                (Product::Backup, "4.1-1", "amd64"),
            ],
        );
        assert!(!Product::Ve.supports("8.4-1", "amd64"));
        assert!(Product::Ve.supports("9.2-1", "arm64"));
    }
}
