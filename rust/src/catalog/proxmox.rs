// SPDX-License-Identifier: LGPL-3.0-only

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
// This only decodes preparation jobs already stored by the original single-version worker.
pub(crate) const LEGACY_VERSION: &str = "9.2-1";

#[derive(Deserialize, Serialize)]
pub(crate) struct Image {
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

pub(crate) fn version(value: &str) -> Option<(u32, u32, u32)> {
    fn component(value: &str) -> Option<u32> {
        let number = value.parse::<u32>().ok()?;
        (value.len() <= 4 && value == number.to_string()).then_some(number)
    }

    let (release, build) = value.split_once('-')?;
    let (major, minor) = release.split_once('.')?;
    let parts = (component(major)?, component(minor)?, component(build)?);
    // Older ISO layouts predate the PXE mode of the Proxmox preparation assistant.
    (parts >= (9, 2, 1)).then_some(parts)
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
        let Some(stem) = name
            .strip_prefix("proxmox-ve_")
            .and_then(|name| name.strip_suffix(".iso"))
        else {
            continue;
        };
        let (version_name, arch) = stem
            .strip_suffix("-arm64")
            .map_or((stem, "amd64"), |version| (version, "arm64"));
        if version(version_name).is_some() {
            images.push(Image {
                version: version_name.into(),
                arch: arch.into(),
                sha256: digest.into(),
            });
        }
    }
    if names.is_empty() {
        return None;
    }
    images.sort_by_key(|image| (Reverse(version(&image.version)), image.arch.clone()));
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
