// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    catalog::proxmox::Product,
    linux_install::{self, Regional},
    preseed,
};
use serde_json::Value;

pub const SYSTEMS: &[(&str, &str)] = &[
    ("debian", "Debian"),
    ("ubuntu", "Ubuntu"),
    ("fedora", "Fedora"),
    ("centos", "CentOS Stream"),
    ("almalinux", "AlmaLinux"),
    ("rocky", "Rocky Linux"),
    ("oracle", "Oracle Linux"),
    ("opensuse", "openSUSE Leap"),
    ("sles", "SUSE Linux Enterprise Server"),
    ("rhel", "Red Hat Enterprise Linux"),
    ("proxmox", "Proxmox VE"),
    ("proxmox-backup", "Proxmox Backup Server"),
    ("windows", "Windows"),
];

pub const VARIANT: &str = "netboot";

pub fn system(id: &str) -> Option<&'static str> {
    SYSTEMS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(key, _)| *key)
}

/// Les systèmes installés par un Kickstart.
pub fn kickstart(id: &str) -> bool {
    matches!(
        id,
        "fedora" | "centos" | "almalinux" | "rocky" | "rhel" | "oracle"
    )
}

pub fn label(id: &str) -> &str {
    if id == crate::catalog::xcp_ng::FAMILY {
        return "XCP-ng";
    }
    SYSTEMS
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(id, |(_, label)| *label)
}

pub fn edition(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// A shared ISO can supply several editions, each tied to its actual WIM index.
pub fn windows_iso_edition(value: &str) -> Option<(&str, u8)> {
    let (digest, raw_index) = value.strip_prefix("iso:")?.split_once(':')?;
    let index = raw_index.parse::<u8>().ok()?;
    (crate::media::digest(digest) && (1..=128).contains(&index) && raw_index == index.to_string())
        .then_some((digest, index))
}

pub fn valid(system_id: &str, login: &str, hash: &str, version: &str, advanced: &Value) -> bool {
    if system(system_id).is_none() || system_id == "debian" {
        return false;
    }
    if system_id == "windows" {
        return login.is_empty()
            && hash.is_empty()
            && (edition(version) || windows_iso_edition(version).is_some());
    }
    let version_ok = version.is_empty()
        || ((1..=24).contains(&version.len())
            && version
                .split(['.', '-'])
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())));
    version_ok
        && hash.starts_with("$6$")
        && preseed::sanitized_hash(hash).is_some()
        && if let Some(product) = Product::from_family(system_id) {
            (product == Product::Ve || version.is_empty() || product.supports(version, "amd64"))
                && login == "root"
                && advanced["deployment"]["proxmox_email"]
                    .as_str()
                    .is_some_and(linux_install::valid_email)
        } else {
            preseed::technical_account(login)
                && (!kickstart(system_id) || Regional::saved(advanced).refusal().is_none())
        }
}
