// SPDX-License-Identifier: LGPL-3.0-only

use crate::{boot_networks, configured_database, connect, setting, web::windows_boot_target};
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

const HOSTS: &str = "/run/pxe-tools-windows-hosts";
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
                    if applied.as_ref() != Some(&desired) || !Path::new(HOSTS).is_file() {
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

fn selection(config: &Path, database: &Path, loader: &Path) -> Result<Selection, ErrorBox> {
    let mut profiles = Vec::new();
    let mut mac = None;
    let mut fetch = false;
    let mut reservations = None;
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
                    if let Some((client, address)) = &target {
                        if network.contains(IpAddr::V4(*client)) {
                            mac = manages_boot.then(|| address.clone());
                            fetch = true;
                        }
                    }
                    profiles.push(json!({"address": network.address, "multi": true}));
                }
            } else if let Ok(address) = setting(&db, "pxe_ip")?.parse::<Ipv4Addr>() {
                let subnet = setting(&db, "pxe_subnet")?;
                if let Some((_, hardware)) =
                    target.filter(|(client, _)| crate::pxe::client_in_subnet(*client, &subnet))
                {
                    mac = manages_boot.then_some(hardware);
                    fetch = true;
                }
                profiles.push(json!({"address": address, "multi": false}));
            }
        }
    }
    Ok(Selection {
        request: json!({"profiles": profiles, "mac": mac.unwrap_or_default(), "fetch": fetch, "reservations": reservations}),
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
