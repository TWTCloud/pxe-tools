// SPDX-License-Identifier: AGPL-3.0-only

use super::{Entry, Sources, ARCHES};

pub(crate) const LEAP: &str = "16.1";
pub(crate) const SLES: &str = "16.0";
pub(crate) const SLES_PREFIX: &str = "/pxe/sles/";
pub(crate) const FILES: &[&str] = &["linux", "initrd.gz", "source.iso"];

// SHA-512 publiés à côté des ISO hors ligne (Build60.2) sur download.opensuse.org.
pub(crate) fn leap(version: &str, arch: &str) -> Option<(String, &'static str)> {
    if version != LEAP {
        return None;
    }
    let (cpu, sha512) = match arch {
        "amd64" => ("x86_64", "c95738ba232a36eb31dfdf3e5f663beb672232410894ab04b1bfe0c7a803a622868a90fe631fc6c89418eca9ad181979b8817a52fdec3c203a9a5b7b997ba051"),
        "arm64" => ("aarch64", "3f8f2cc57de61d250b71a9e808e934b62dff5d77987eab55f756277d4120b6ae24bbdae9deff38472f50318b2e3bcae828d71525e7c7448e562acca113a55f0f"),
        _ => return None,
    };
    Some((
        format!("https://download.opensuse.org/distribution/leap/{LEAP}/offline/Leap-{LEAP}-offline-installer-{cpu}-Build60.2.install.iso"),
        sha512,
    ))
}

pub(super) fn entries() -> Vec<Entry> {
    ARCHES
        .iter()
        .map(|&(arch, _)| Entry {
            major: 16,
            codename: None,
            channel: "stable",
            version: LEAP.into(),
            arch,
            urls: Sources {
                iso: leap(LEAP, arch).map(|(url, _)| url),
                ..Sources::default()
            },
        })
        .collect()
}
