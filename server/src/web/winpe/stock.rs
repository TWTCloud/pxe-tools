// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    disk_identity::{valid_wwid, SOLE_DISK},
    media::digest,
};
use serde::Deserialize;
use std::{collections::BTreeSet, fs, net::Ipv4Addr, path::Path};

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

/// La commande qui fait retrouver le disque cible à WinPE, avant de l’effacer.
fn locate_disk(value: &str, identity: &str) -> Option<String> {
    let named = (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
    match identity {
        "" if named => Some(format!("locate \"{value}\"")),
        // Les 16 octets de l’identifiant NAA, que WinPE relit sur le disque.
        "wwid" if valid_wwid(value) && value.starts_with("NAA.6") => {
            Some(format!("locate \"{}\"", &value[4..]))
        }
        // Sans identifiant : le seul disque présent, à la taille relevée.
        SOLE_DISK
            if (1..=18).contains(&value.len())
                && !value.starts_with('0')
                && value.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Some(format!("sole {value}"))
        }
        _ => None,
    }
}

pub(super) fn installer(
    root: &Path,
    edition: &str,
    serial: &str,
    identity: &str,
    key: &str,
    first_boot_key: Option<&str>,
    origin: &str,
    secure_answer: Option<(&str, &str)>,
    setup_script: Option<&str>,
) -> Option<super::LaunchFiles> {
    let locate = locate_disk(serial, identity)?;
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
            .replace("@DISK_LOCATE@", &locate)
            .replace("@ESP_LABEL@", &super::esp_label(key))
            .replace("@DISK_MINIMUM@", "64000000000")
            .replace("@EXPECT_ANSWER@", if answer.is_some() || secure_answer.is_some() { "yes" } else { "no" })
            .replace("@ANSWER_URL@", answer_url)
            .replace("@INTERACTIVE_ANSWER_URL@", &format!("{origin}{}{key}/{}", super::LAUNCHER, super::ANSWER))
            .replace("@SETUP_URL@", setup_script.unwrap_or_default())
            .replace("@TLS_PIN@", cert_pin)
            .replace("\n", "\r\n");
    Some(super::LaunchFiles { commands, answer })
}

// Every value is ASCII without quotes: the account, the key type and its
// base64, an address, a URL built by TWT Deploy and a hexadecimal pin.
pub(super) fn setup_script(account: &str, public_key: &str, server: Ipv4Addr, ready: &str, pin: &str) -> String {
    include_str!("../../../../tools/windows-pxe/pxe-tools-ssh.ps1")
        .replace("@ACCOUNT@", account)
        .replace("@PUBLIC_KEY@", public_key)
        .replace("@PXE_ADDRESS@", &server.to_string())
        .replace("@READY_URL@", ready)
        .replace("@TLS_PIN@", pin)
        .replace('\n', "\r\n")
}

use super::STOCK;

#[cfg(test)]
mod tests {
    use super::{installer, setup_script};
    use crate::web::testing::WindowsMedia;
    use std::net::Ipv4Addr;

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const PUBLIC_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFixtureFixtureFixtureFixtureFixtureFixture1";
    const READY: &str = "https://192.0.2.1:8443/pxe/windows/start/fedcba9876543210fedcba9876543210/ready";

    fn pin() -> String {
        "ab".repeat(32)
    }

    #[test]
    fn winpe_receives_the_identity_of_the_disk_to_erase() {
        let media = WindowsMedia::new(&[(1, "ServerStandard", "Windows Server 2025 Standard")]);
        let commands = |value: &str, identity: &str| {
            installer(&media.root, &media.edition(1), value, identity, KEY, None, "http://192.0.2.1", None, None)
                .map(|files| files.commands)
        };
        for (value, identity, locate) in [
            ("DEMO-01", "", r#"locate "DEMO-01""#),
            ("NAA.60022480112233445566778899AABBCC", "wwid", r#"locate "60022480112233445566778899AABBCC""#),
            ("137438953472", "single", "sole 137438953472"),
        ] {
            let commands = commands(value, identity).unwrap();
            let line = format!(r#""%helper%" {locate} 64000000000 > "%work%\disk-number.txt" || goto :failed"#);
            let checked = commands.find(&line).expect("disk check");
            assert!(checked < commands.find("echo clean").unwrap(), "{commands}");
        }
        for (value, identity) in [
            ("DEMO 01", ""),
            ("NAA.50022480112233445566778899AABBCC", "wwid"),
            ("DEMO-01", "wwid"),
            ("64 Go", "single"),
            ("0", "single"),
            ("DEMO-01", "autre"),
        ] {
            assert!(commands(value, identity).is_none(), "{identity} {value}");
        }
    }

    #[test]
    fn ssh_script_opens_the_account_to_the_pxe_server_only() {
        let script = setup_script("ansible", PUBLIC_KEY, Ipv4Addr::new(192, 0, 2, 1), READY, &pin());

        assert!(script.contains("New-LocalUser -Name 'ansible'"));
        assert!(script.contains(&format!("'{PUBLIC_KEY}'")));
        assert!(script.contains("-RemoteAddress '192.0.2.1'"));
        // On the registry provider, New-Item -Force recreates an existing key.
        assert!(!script.contains("New-Item -Path 'HKLM:\\SOFTWARE\\OpenSSH' -Force"));
        assert!(script.contains(&format!("ready '{READY}' '{}'", pin())));
        assert!(!script.contains('@'), "every placeholder is filled");
        assert!(!script.replace("\r\n", "").contains('\n'), "Windows line endings");
    }

    #[test]
    fn start_script_installs_the_ssh_script_only_when_provisioned() {
        let media = WindowsMedia::new(&[(1, "ServerStandard", "Windows Server 2025 Standard")]);
        let pin = pin();
        let answer = format!("https://192.0.2.1:8443/pxe/windows/start/{KEY}/unattend-secure.xml");
        let setup = format!("https://192.0.2.1:8443/pxe/windows/start/{KEY}/pxe-tools-ssh.ps1");
        let first_boot = "f".repeat(32);
        let install = |setup: Option<&str>| {
            installer(&media.root, &media.edition(1), "DEMO-01", "", KEY, Some(&first_boot), "http://192.0.2.1",
                      Some((&answer, &pin)), setup).unwrap().commands
        };

        let provisioned = install(Some(&setup));
        assert!(provisioned.contains(&format!(r#""%helper%" answer "{setup}" "{pin}" "%TEMP%\pxe-tools-ssh.ps1""#)));
        assert!(provisioned.contains(r"> W:\Windows\Setup\Scripts\SetupComplete.cmd ("));
        assert!(provisioned.contains(r#"-File "%%SystemRoot%%\Setup\Scripts\pxe-tools-ssh.ps1""#));
        assert!(install(None).contains(r#"if not ""=="" ("#));
    }
}
