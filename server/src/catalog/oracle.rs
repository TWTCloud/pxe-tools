// SPDX-License-Identifier: AGPL-3.0-only

use super::{Entry, Sources, ARCHES};
use std::{fs, path::Path};

const RELEASES: &[(u32, u32, &str, &str)] =
    &[(10, 3, "10.3", "stable"), (9, 9, "9.9", "oldstable")];
pub(crate) const PREFIX: &str = "/pxe/oracle/";
pub(crate) const TREE: &str = "oracle-install";

pub(crate) struct Media {
    pub dvd: String,
    pub boot: String,
    pub checksums: String,
    pub path: String,
    pub repo: String,
    pub appstream: Option<String>,
}

pub(crate) fn media(version: &str, arch: &str) -> Option<Media> {
    let &(major, update, ..) = RELEASES.iter().find(|release| release.2 == version)?;
    let &(_, upstream) = ARCHES.iter().find(|entry| entry.0 == arch)?;
    let release = format!("OracleLinux-R{major}-U{update}");
    let iso = format!("https://yum.oracle.com/ISOS/OracleLinux/OL{major}/u{update}/{upstream}/{release}-{upstream}");
    let kernel = if arch == "arm64" { "boot-uek" } else { "boot" };
    let path = format!("{PREFIX}{version}/{arch}");
    let split_repositories = arch == "amd64" && matches!(version, "9.9" | "10.3");
    Some(Media {
        dvd: format!("{iso}-dvd.iso"),
        boot: format!("{iso}-{kernel}.iso"),
        checksums: format!(
            "https://linux.oracle.com/security/gpg/checksum/{release}-Server-{upstream}.checksum"
        ),
        repo: if split_repositories {
            format!("{path}/repo/BaseOS/")
        } else {
            format!("{path}/repo/")
        },
        appstream: split_repositories.then(|| format!("{path}/repo/AppStream/")),
        path,
    })
}

pub(super) fn entries() -> Vec<Entry> {
    RELEASES
        .iter()
        .flat_map(|&(major, _, version, channel)| {
            ARCHES.iter().map(move |&(arch, _)| Entry {
                major,
                codename: None,
                channel,
                version: version.into(),
                arch,
                urls: Sources {
                    iso: media(version, arch).map(|media| media.dvd),
                    ..Sources::default()
                },
            })
        })
        .collect()
}

pub(crate) fn ready(root: &Path, image: &Path) -> bool {
    let tree = image.join(TREE);
    [
        "linux",
        "initrd.gz",
        "boot/.treeinfo",
        "boot/images/install.img",
        "repo/.treeinfo",
        "repo/BaseOS/repodata/repomd.xml",
        "repo/AppStream/repodata/repomd.xml",
    ]
    .iter()
    .all(|name| {
        let file = tree.join(name);
        fs::symlink_metadata(&file).is_ok_and(|info| info.is_file() && info.len() > 0)
            && file.canonicalize().is_ok_and(|path| path.starts_with(root))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oracle_pairs_each_dvd_with_its_official_boot_iso_and_signed_index() {
        assert_eq!(entries().len(), 4);
        for (version, major, update) in [("9.9", 9, 9), ("10.3", 10, 3)] {
            for (arch, cpu, boot) in [
                ("amd64", "x86_64", "boot"),
                ("arm64", "aarch64", "boot-uek"),
            ] {
                let media = media(version, arch).unwrap();
                let iso = format!("https://yum.oracle.com/ISOS/OracleLinux/OL{major}/u{update}/{cpu}/OracleLinux-R{major}-U{update}-{cpu}");
                assert_eq!(media.dvd, format!("{iso}-dvd.iso"));
                assert_eq!(media.boot, format!("{iso}-{boot}.iso"));
                assert_eq!(media.checksums, format!("https://linux.oracle.com/security/gpg/checksum/OracleLinux-R{major}-U{update}-Server-{cpu}.checksum"));
            }
        }
        assert!(media("10.2", "amd64").is_none());
        assert!(media("10.3", "i386").is_none());
    }
}
