// SPDX-License-Identifier: LGPL-3.0-only

use crate::{boot_networks, configured_database, connect, setting, web::{windows_boot_target, windows_native_files, windows_script_public_key, BootTarget}, WINDOWS_HOSTS};
use rusqlite::OpenFlags;
use serde_json::{json, Value};
use std::{
    env,
    error::Error,
    fs,
    io::Write,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime},
};

type ErrorBox = Box<dyn Error + Send + Sync>;

const BINARIES: [&str; 2] = ["ipxe-shim.efi", "ipxe.efi"];

#[derive(PartialEq, Eq)]
struct Selection {
    request: Value,
    assets: [Option<(SystemTime, u64)>; 2],
}

pub(super) fn watch(config: PathBuf, database: PathBuf, scripts: &Path) -> Result<(), ErrorBox> {
    if env::var("PXE_RUST_DIRECT_HTTP").as_deref() != Ok("1")
        || !(env::var("PXE_SERVICE_MANAGER").as_deref() == Ok("systemd")
            || Path::new("/run/service/dnsmasq").is_dir())
    {
        return Ok(());
    }
    let helper = scripts.join("boot-network-files.py");
    let assets = env::var_os("HTTP_ROOT")
        .map_or_else(|| PathBuf::from("/srv/http"), PathBuf::from)
        .join("media/windows-loader");
    thread::Builder::new()
        .name("windows-pxe".into())
        .spawn(move || {
            let mut applied = None;
            loop {
                let result = selection(&config, &database, &assets).and_then(|desired| {
                    if applied.as_ref() != Some(&desired) || !Path::new(WINDOWS_HOSTS).is_file() {
                        refresh(&helper, &desired.request)?;
                        applied = Some(desired);
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    eprintln!("[worker] Démarrage Windows : {error}");
                    thread::sleep(Duration::from_secs(30));
                } else {
                    thread::sleep(Duration::from_secs(5));
                }
            }
        })?;
    Ok(())
}

/// `PXE_WINDOWS_LOADER` : iPXE par défaut, ou le chargeur de Microsoft seul.
fn microsoft_loader(value: Option<&str>) -> Result<bool, ErrorBox> {
    match value {
        None | Some("" | "ipxe") => Ok(false),
        Some("microsoft") => Ok(true),
        Some(other) => Err(format!("PXE_WINDOWS_LOADER doit valoir ipxe ou microsoft, pas « {other} »").into()),
    }
}

// Sans média, le script retire les fichiers et laisse la machine démarrer sur son disque.
fn native_request(served: Option<(&BootTarget, Ipv4Addr)>, port: u16, public_key: &str) -> Value {
    match served {
        Some((BootTarget { mac, media: Some(media), script_nonce, .. }, address)) => {
            let files: serde_json::Map<_, _> = windows_native_files(address, port, mac, public_key, script_nonce)
                .into_iter()
                .map(|(name, content)| (name.to_owned(), content.into()))
                .collect();
            json!({"address": address, "media": media, "files": files})
        }
        _ => json!({"address": "", "media": "", "files": {}}),
    }
}

fn selection(config: &Path, database: &Path, loader: &Path) -> Result<Selection, ErrorBox> {
    let mut profiles = Vec::new();
    let mut mac = None;
    let mut fetch = false;
    let mut reservations = None;
    let mut served = None;
    let mut native = Value::Null;
    let microsoft = microsoft_loader(env::var("PXE_WINDOWS_LOADER").ok().as_deref())?;
    if configured_database(config).as_deref() == Some(database) {
        let db = connect(
            database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let dhcp = crate::dhcp_server::configured(&db)?;
        if let Some((link, config)) = dhcp.as_ref() {
            reservations = Some(crate::dhcp_server::reservations(&db, link, config)?);
        }
        if setting(&db, "pxe_enabled")? == "on"
            && env::var("UEFI_ENABLED").as_deref() != Ok("false")
        {
            let target = windows_boot_target(&db)?;
            let manages_boot = dhcp.is_some() || setting(&db, "dhcp_proxy_enabled")? == "on";
            if let Some(networks) = boot_networks::active(config, true)? {
                for network in networks {
                    if let Some(target) = &target {
                        if network.contains(IpAddr::V4(target.client)) {
                            mac = manages_boot.then(|| target.mac.clone());
                            fetch = !microsoft;
                            served = Some(network.address);
                        }
                    }
                    profiles.push(json!({"address": network.address, "multi": true}));
                }
            } else if let Ok(address) = setting(&db, "pxe_ip")?.parse::<Ipv4Addr>() {
                let subnet = setting(&db, "pxe_subnet")?;
                if let Some(target) = target
                    .as_ref()
                    .filter(|target| crate::pxe::client_in_subnet(target.client, &subnet))
                {
                    mac = manages_boot.then(|| target.mac.clone());
                    fetch = !microsoft;
                    served = Some(address);
                }
                profiles.push(json!({"address": address, "multi": false}));
            }
            if microsoft {
                let port = env::var("PXE_HTTP_PORT").ok().map_or(Ok(80), |port| port.parse())?;
                let selected = target.as_ref().zip(served);
                let public_key = if selected.is_some_and(|(target, _)| target.media.is_some()) {
                    let writer = connect(database, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
                    windows_script_public_key(&writer)?
                } else {
                    String::new()
                };
                native = native_request(selected, port, &public_key);
            }
        }
    }
    Ok(Selection {
        request: json!({"profiles": profiles, "mac": mac.unwrap_or_default(), "fetch": fetch, "reservations": reservations, "native": native}),
        assets: BINARIES.map(|name| {
            let metadata = fs::symlink_metadata(loader.join(name)).ok()?;
            metadata
                .is_file()
                .then_some((metadata.modified().ok()?, metadata.len()))
        }),
    })
}

fn refresh(helper: &Path, request: &Value) -> Result<(), ErrorBox> {
    let mut process = Command::new("/usr/bin/python3")
        .arg(helper)
        .arg("windows-refresh")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let write = process
        .stdin
        .take()
        .expect("Windows boot helper stdin")
        .write_all(request.to_string().as_bytes());
    let status = process.wait()?;
    write?;
    if !status.success() {
        return Err("Impossible de publier le chargeur Windows".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{microsoft_loader, native_request, BootTarget};
    use std::net::Ipv4Addr;

    const SERVER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

    fn target(media: Option<&str>) -> BootTarget {
        BootTarget {
            client: Ipv4Addr::new(192, 0, 2, 50),
            mac: "02:00:00:00:00:07".into(),
            script_nonce: "b".repeat(64),
            media: media.map(str::to_owned),
        }
    }

    #[test]
    fn ipxe_stays_the_default_and_an_unknown_loader_is_refused() {
        for value in [None, Some(""), Some("ipxe")] {
            assert!(!microsoft_loader(value).unwrap(), "{value:?}");
        }
        assert!(microsoft_loader(Some("microsoft")).unwrap());
        assert!(microsoft_loader(Some("wds")).is_err());
    }

    #[test]
    fn the_image_served_by_tftp_checks_the_script_before_starting_it() {
        let public_key = "a".repeat(128);
        let target = target(Some("abc"));
        let request = native_request(Some((&target, SERVER)), 8080, &public_key);
        assert_eq!((&request["address"], &request["media"]), (&"192.0.2.1".into(), &"abc".into()));
        let script = request["files"]["pxe-start.cmd"].as_str().unwrap();
        let fetch = script.lines().find(|line| line.contains("fetch-script"));
        assert!(fetch.is_some(), "WinPE must verify the script before starting it");
        let fetch = fetch.unwrap();
        assert!(fetch.contains(&format!(
            "http://192.0.2.1:8080/pxe/windows/native/02-00-00-00-00-07/{}/pxe-install.signed",
            target.script_nonce
        )));
        assert!(fetch.ends_with(" || goto :failed"));
        assert!(fetch.contains(&public_key));
        assert!(fetch.contains(&target.script_nonce));
        assert!(script.lines().any(|line| line.contains("/bootstrap-failed")));
        assert!(!script.replace("@echo", "").contains('@'), "every placeholder is filled");
        assert!(!script.replace("\r\n", "").contains('\n'), "Windows line endings");
        assert!(request["files"]["winpeshl.ini"].as_str().unwrap().contains("pxe-start.cmd"));
    }

    #[test]
    fn an_applied_image_leaves_no_file_to_serve() {
        for served in [None, Some((&target(None), SERVER))] {
            let request = native_request(served, 80, "");
            assert_eq!(request["media"], "");
            assert_eq!(request["files"], serde_json::json!({}));
        }
    }
}
