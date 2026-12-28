// SPDX-License-Identifier: AGPL-3.0-only

use super::{Entry, Sources};
use std::{fs, path::Path};

pub(crate) const FAMILY: &str = "xcp-ng";
pub(crate) const VERSION: &str = "8.3";
pub(crate) const TREE: &str = "xcp-ng-install";
pub(crate) const DIRECTORY: &str = "netboot/xcp-ng/8.3/amd64";
pub(crate) const PREFIX: &str = "/pxe/xcp-ng/";
pub(crate) const FILES: &[&str] = &[
    "boot/xen.gz",
    "boot/vmlinuz",
    "install.img",
    ".treeinfo",
    "repodata/repomd.xml",
];
pub(crate) const ISO: &str = "https://updates.xcp-ng.org/isos/8.3/xcp-ng-8.3.0-20260806.iso";
// SHA256SUMS signed with XCP-ng's key 34AC2EB68248FED6D076838ACD75783A3FD3AC9E.
pub(crate) const SHA256: &str = "1d06e2d88a0fbf9a38384aa46637fd5d1ad568ba0df7ab3ed95fb047655f22e6";

pub(crate) fn ready(root: &Path) -> bool {
    let tree = root.join(DIRECTORY).join(TREE);
    FILES.iter().all(|name| {
        let file = tree.join(name);
        fs::symlink_metadata(&file).is_ok_and(|info| info.is_file() && info.len() > 0)
            && file.canonicalize().is_ok_and(|path| path == file)
    })
}

pub(super) fn entries() -> Vec<Entry> {
    vec![Entry {
        major: 8,
        codename: None,
        channel: "stable",
        version: VERSION.into(),
        arch: "amd64",
        urls: Sources {
            iso: Some(ISO.into()),
            ..Sources::default()
        },
    }]
}
