// SPDX-License-Identifier: LGPL-3.0-only

use crate::media::digest;
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Deserialize)]
pub(super) struct Media {
    pub(super) iso_sha256: String,
    arch: String,
    pub(super) editions: Vec<Image>,
    pub(super) install_image: String,
    pub(super) install_sha256: String,
    pub(super) install_size: u64,
    boot_sha256: String,
    boot_size: u64,
    wimboot_size: u64,
}

#[derive(Deserialize)]
pub(super) struct Image {
    pub(super) index: u8,
    pub(super) id: String,
    pub(super) label: String,
}

impl Media {
    pub(super) fn read(root: &Path, identifier: &str) -> Option<Self> {
        if !digest(identifier) {
            return None;
        }
        let media = root.join("media");
        let library = media.join("windows");
        let directory = library.join(identifier);
        if [&media, &library, &directory]
            .iter()
            .any(|path| !fs::symlink_metadata(path).is_ok_and(|info| info.is_dir()))
        {
            return None;
        }
        let manifest = directory.join("media.json");
        let value: Self = super::read_manifest(&manifest).ok()?;
        if value.iso_sha256 != identifier
            || value.arch != "amd64"
            || !matches!(value.install_image.as_str(), "install.wim" | "install.esd")
            || !digest(&value.install_sha256)
            || !digest(&value.boot_sha256)
            || value.editions.is_empty()
            || value.editions.len() > 128
        {
            return None;
        }
        let mut distinct = BTreeSet::new();
        if value.editions.iter().any(|entry| {
            !(1..=128).contains(&entry.index)
                || !distinct.insert(entry.index)
                || !(1..=40).contains(&entry.id.len())
                || !entry.id.bytes().all(|byte| byte.is_ascii_alphanumeric())
                || entry.label.trim().is_empty()
                || entry.label.len() > 120
                || entry.label.chars().any(char::is_control)
        }) {
            return None;
        }
        for (name, size) in [
            (value.install_image.as_str(), value.install_size),
            ("boot.wim", value.boot_size),
            ("wimboot", value.wimboot_size),
        ] {
            if size == 0
                || !fs::symlink_metadata(directory.join(name))
                    .is_ok_and(|info| info.is_file() && info.len() == size)
            {
                return None;
            }
        }
        Some(value)
    }
}

pub(super) fn collection(root: &Path) -> Vec<Media> {
    fs::read_dir(root.join("media/windows"))
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let item = item.ok()?;
            Media::read(root, item.file_name().to_str()?)
        })
        .take(32)
        .collect()
}

pub(super) fn installer(
    root: &Path,
    edition: &str,
    serial: &str,
    key: &str,
    first_boot_key: Option<&str>,
    origin: &str,
    secure_answer: Option<(&str, &str)>,
) -> Option<super::LaunchFiles> {
    if !(1..=128).contains(&serial.len())
        || !serial
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return None;
    }
    let (digest, index) = crate::deployment_model::windows_iso_edition(edition)?;
    let media = Media::read(root, digest)?;
    if !media.editions.iter().any(|image| image.index == index) {
        return None;
    }
    let media_url = format!("{origin}{STOCK}{digest}/{}", media.install_image);
    let report_url = format!("{origin}{}{key}/installed", super::LAUNCHER);
    let answer = first_boot_key.filter(|_| secure_answer.is_none()).map(|key| {
        let url = format!("{origin}{}{key}/first-boot", super::LAUNCHER);
        super::answer::interactive(&url)
    });
    let (answer_url, cert_pin) = secure_answer.unwrap_or_default();
    let commands = include_str!("../../../../tools/windows-pxe/start.cmd")
            .replace("@MEDIA_URL@", &media_url)
            .replace("@REPORT_URL@", &report_url)
            .replace("@MEDIA_SIZE@", &media.install_size.to_string())
            .replace("@MEDIA_SHA256@", &media.install_sha256)
            .replace("@IMAGE_INDEX@", &index.to_string())
            .replace("@IMAGE_NAME@", &media.install_image)
            .replace("@DISK_SERIAL@", serial)
            .replace("@ESP_LABEL@", &super::esp_label(key))
            .replace("@DISK_MINIMUM@", "64000000000")
            .replace("@EXPECT_ANSWER@", if answer.is_some() || secure_answer.is_some() { "yes" } else { "no" })
            .replace("@ANSWER_URL@", answer_url)
            .replace("@TLS_PIN@", cert_pin)
            .replace("\n", "\r\n");
    Some(super::LaunchFiles { commands, answer })
}

use super::STOCK;
