// SPDX-License-Identifier: LGPL-3.0-only

use crate::{linux_install, preseed};
use serde_json::Value;

pub const SYSTEMS: &[(&str, &str)] = &[
    ("debian", "Debian"),
    ("ubuntu", "Ubuntu"),
    ("fedora", "Fedora"),
    ("centos", "CentOS Stream"),
    ("almalinux", "AlmaLinux"),
    ("rocky", "Rocky Linux"),
    ("rhel", "Red Hat Enterprise Linux"),
    ("proxmox", "Proxmox VE"),
    ("windows", "Windows"),
];

pub const VARIANT: &str = "netboot";

pub fn system(id: &str) -> Option<&'static str> {
    SYSTEMS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(key, _)| *key)
}

pub fn label(id: &str) -> &str {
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

pub fn valid(system_id: &str, login: &str, hash: &str, version: &str, advanced: &Value) -> bool {
    if system(system_id).is_none() || system_id == "debian" {
        return false;
    }
    if system_id == "windows" {
        return login.is_empty() && hash.is_empty() && edition(version);
    }
    let version_ok = version.is_empty()
        || ((1..=24).contains(&version.len())
            && version
                .split(['.', '-'])
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())));
    version_ok
        && hash.starts_with("$6$")
        && preseed::sanitized_hash(hash).is_some()
        && if system_id == "proxmox" {
            login == "root"
                && advanced["deployment"]["proxmox_email"]
                    .as_str()
                    .is_some_and(linux_install::valid_email)
        } else {
            preseed::technical_account(login)
        }
}
