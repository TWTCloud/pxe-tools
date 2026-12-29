// SPDX-License-Identifier: AGPL-3.0-only

use crate::pxe::{
    log_event, menu_label, neighbor, normalize_mac, owners_of_mac, parse_subnet, room_for_device,
    set_machine_status, SHARED_CARD,
};
use crate::{header, linux_install, response, setting, HttpResponse, TEXT};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr};

const DISCOVERY: &str = include_str!("../assets/pxe/grub-discovery.cfg").trim_ascii_end();
const INSTALL: &str = include_str!("../assets/pxe/grub-install.cfg").trim_ascii_end();
const LOCAL: &str = include_str!("../assets/pxe/grub-local.cfg").trim_ascii_end();
const RESCUE: &str = include_str!("../assets/pxe/grub-rescue.cfg").trim_ascii_end();
const DISK_TEST: &str = include_str!("../assets/pxe/grub-disktest.cfg").trim_ascii_end();
const WIPE: &str = include_str!("../assets/pxe/grub-wipe.cfg").trim_ascii_end();

struct Machine {
    status: String,
    hostname: String,
    architecture: Option<String>,
    codename: Option<String>,
    preset_distro: Option<String>,
    config: Option<String>,
    protocol: String,
    rescue: bool,
    local_boot: String,
}

pub fn serve(
    db: &mut Connection,
    peer: Option<IpAddr>,
    raw_mac: &str,
    boot_arch: &str,
    link: Option<&crate::boot_networks::Network>,
) -> rusqlite::Result<HttpResponse> {
    let Some((network, mask)) = parse_subnet(
        &link.map_or_else(|| setting(db, "pxe_subnet"), |item| Ok(item.subnet.clone()))?,
    ) else {
        return Ok(reply(
            503,
            "# PXE network configuration missing or invalid\n",
        ));
    };
    let Some(IpAddr::V4(peer)) =
        peer.filter(|peer| matches!(peer, IpAddr::V4(ip) if u32::from(*ip) & mask == network))
    else {
        return Ok(reply(403, "# accès refusé : hôte hors subnet PXE\n"));
    };
    let Ok(server) = link
        .map_or_else(
            || setting(db, "pxe_ip"),
            |item| Ok(item.address.to_string()),
        )?
        .parse::<Ipv4Addr>()
    else {
        return Ok(reply(503, "# PXE address unavailable\n"));
    };
    let mac = normalize_mac(raw_mac).or_else(|| neighbor::macs(peer).into_iter().next());
    if neighbor::refused(db, Some(IpAddr::V4(peer)), raw_mac)? {
        return Ok(reply(403, neighbor::REFUSED));
    }
    let boot_arch = architecture(boot_arch);
    let default_arch = std::env::var("DEBIAN_ARCH").unwrap_or_default();
    let default_distro = std::env::var("DEBIAN_DEFAULT_VERSION").unwrap_or_default();
    let default_distro = codename(&default_distro).unwrap_or("trixie");
    let kernel = std::env::var("KERNEL_OPTS").unwrap_or_else(|_| {
        "language=fr country=FR locale=fr_FR.UTF-8 keymap=fr ipv6.disable=1".to_owned()
    });
    let kernel = kernel.trim_end_matches('\\');
    if kernel.contains(['\r', '\n', '\0']) {
        return Ok(reply(503, "# Invalid PXE kernel options\n"));
    }
    let Ok(token) = crate::random_token() else {
        return Ok(reply(503, "# PXE boot token unavailable\n"));
    };

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Une carte commune à plusieurs appareils n’en désigne aucun : ni action, ni nouvelle fiche.
    let owners = match mac.as_deref() {
        Some(mac) => owners_of_mac(&tx, mac)?,
        None => Vec::new(),
    };
    let shared = owners.len() > 1;
    for owner in owners.iter().filter(|_| shared) {
        log_event(&tx, *owner, "warning", SHARED_CARD, None, None)?;
    }
    let mut id = owners.first().copied().filter(|_| !shared);
    let machine =
        if let Some(id) = id {
            Some(tx.query_row(
            "SELECT m.status, COALESCE(m.hostname,''), m.boot_arch, p.codename, p.distro,
                    m.install_config_json, COALESCE(m.boot_mode,'http'), COALESCE(m.rescue_mode,0),
                    COALESCE(m.local_boot_source,'none')
             FROM machines m LEFT JOIN presets p ON p.id = m.preset_id WHERE m.id = ?",
            [id],
            |row| Ok(Machine {
                status: row.get(0)?, hostname: row.get(1)?, architecture: row.get(2)?,
                codename: row.get(3)?, preset_distro: row.get(4)?, config: row.get(5)?,
                protocol: row.get(6)?, rescue: row.get::<_,i64>(7)? == 1, local_boot: row.get(8)?,
            }),
        )?)
        } else {
            let room = !shared && room_for_device(&tx)?;
            if let Some(mac) = mac.as_deref().filter(|_| room) {
                tx.execute(
                    "INSERT INTO machines (mac,status,last_seen_at,boot_arch)
                 VALUES (?,'inventorying',CURRENT_TIMESTAMP,?)",
                    params![mac, boot_arch],
                )?;
                id = Some(tx.last_insert_rowid());
            }
            None
        };

    let action = if let Some(id) = id {
        tx.query_row(
            "SELECT id, type FROM actions WHERE machine_id = ? AND status IN ('pending','running')
             ORDER BY id DESC LIMIT 1",
            [id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        ).optional()?
    } else {
        None
    };
    let config: Value = machine
        .as_ref()
        .and_then(|machine| machine.config.as_deref())
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let native_plan = config.get("linux_deployment");
    let install_ready = if let (Some(id), Some((action, _))) = (id, action.as_ref()) {
        if crate::install::boot_action_available(&tx, id, *action)? {
            match native_plan {
                Some(plan) => serde_json::from_value::<linux_install::Plan>(plan.clone())
                    .is_ok_and(|plan| plan.valid() && plan.client == peer
                        && mac.as_deref() == Some(plan.boot_mac.as_str())),
                None => crate::preseed::boot_disk_identified(&config),
            }
        } else {
            false
        }
    } else {
        false
    };
    let menu = match machine.as_ref() {
        Some(machine) if machine.rescue => "rescue",
        Some(machine) if machine.status == "testing" => "disktest",
        Some(machine) if machine.status == "wiping" => "wipe",
        Some(_) if install_ready => "install",
        Some(machine)
            if !matches!(
                machine.status.as_str(),
                "installing"
                    | "inventorying"
                    | "unknown"
                    | "discovered"
                    | "tested"
                    | "failed"
                    | "wiped"
            ) && matches!(machine.local_boot.as_str(), "pxe" | "manual") =>
        {
            "local"
        }
        _ => "discovery",
    };
    let boot = if let (Some(id), Some(mac)) = (id, mac.as_deref()) {
        if menu == "discovery" && machine.as_ref().is_some_and(|m| m.status == "unknown") {
            set_machine_status(&tx, id, "unknown", "inventorying")?;
        }
        let action_id = action.as_ref().map(|(id, _)| *id);
        tx.execute(
            "INSERT INTO boot_sessions (machine_id,action_id,mac,default_menu,token,client_ip)
             VALUES (?,?,?,?,?,?)",
            params![id, action_id, mac, menu, token, peer.to_string()],
        )?;
        let boot = tx.last_insert_rowid();
        let label = menu_label(menu).expect("known GRUB menu");
        log_event(
            &tx,
            id,
            "info",
            &format!("Menu GRUB servi par défaut : {label}"),
            None,
            action_id,
        )?;
        let code = match action.as_ref().map(|(_, kind)| (menu, kind.as_str())) {
            Some(("install", "install_only" | "reinstall")) => Some("grub_config_served_install"),
            Some(("disktest", "disktest")) => Some("grub_config_served_disktest"),
            Some(("wipe", "wipe_only" | "reinstall")) => Some("grub_config_served_wipe"),
            _ => None,
        };
        if let Some(code) = code {
            let fields = json!({"mac": mac, "ip": peer.to_string(), "src": "grub.php"});
            log_event(
                &tx,
                id,
                "info",
                &format!("checkpoint:{code} {fields}"),
                Some(code),
                action_id,
            )?;
        }
        Some(boot)
    } else {
        None
    };
    let signal = |selected| {
        boot.map(|id| format!(
            "source \"(http,{server})/api/boot-selected?boot_id={id}&token={token}&menu={selected}\""
        ))
        .unwrap_or_default()
    };
    let arch = machine
        .as_ref()
        .and_then(|m| m.architecture.as_deref())
        .and_then(architecture)
        .or(boot_arch)
        .or_else(|| architecture(&default_arch))
        .unwrap_or("amd64");
    let proto = if menu == "discovery" {
        setting(&tx, "discovery_boot_proto")?
    } else {
        machine
            .as_ref()
            .map(|m| m.protocol.clone())
            .unwrap_or_default()
    };
    let proto = if proto == "tftp" { "tftp" } else { "http" };
    let mut body = format!("set timeout=3\nset default=0\nset net_default_server={server}\n\n");
    if let Some(service) = crate::alpine::grub(server, arch, menu, proto, &signal(menu), kernel) {
        body.push_str(&service);
        tx.commit()?;
        return Ok(reply(200, &body));
    }
    let render = |template: &str, selected, machine: Option<&Machine>| {
        let hostname: String = machine
            .map(|m| m.hostname.to_ascii_lowercase())
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
            .collect();
        let hostname = if hostname.is_empty() {
            "unassigned"
        } else {
            &hostname
        };
        let distro = machine.and_then(machine_codename).unwrap_or(default_distro);
        let install_image = machine
            .filter(|_| selected == "install")
            .and_then(|_| {
                config["version_full"].as_str()
                    .filter(|version| version.as_bytes().first().is_some_and(u8::is_ascii_digit)
                        && crate::images::safe_netboot_component(version))
                    .map(|version| format!("debian/{version}"))
            })
            .unwrap_or_else(|| distro.to_owned());
        template
            .replace("\\$", "$")
            .replace(
                "$label",
                match selected {
                    "discovery" => "Identification du matériel",
                    "rescue" => "Mode de récupération (rescue)",
                    "disktest" => "Tests de disque (SMART + badblocks)",
                    "wipe" => "Effacement sécurisé des disques",
                    _ => "Installation automatique : $hostname (Debian $distro)",
                },
            )
            .replace("$hostname", hostname)
            .replace("$default_distro", default_distro)
            .replace("$distro", distro)
            .replace("$install_image", &install_image)
            .replace("$default_arch", arch)
            .replace("$proto", proto)
            .replace(
                "$preseedUrl",
                &format!(
                    "http://{server}/{}-preseed.cfg",
                    match selected {
                        "disktest" | "wipe" => selected,
                        _ => "discovery",
                    }
                ),
            )
            .replace("$orch_ip", &server.to_string())
            // La carte démarrée : le preseed prépare le réseau à partir d’elle.
            .replace("$mac", mac.as_deref().unwrap_or_default())
            .replace("$signal", &signal(selected))
            .replace("$kernel_opts", kernel)
    };
    match menu {
        "install" if native_plan.is_some() => {
            if let Some(id) = boot {
                let port = std::env::var("PXE_HTTP_PORT")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(80);
                let host = linux_install::authority(server, port);
                let prefix = linux_install::PREFIX;
                body.push_str(&format!(
                    "menuentry 'Installation Linux programmée' {{\n\
                     \x20   if [ \"$grub_platform\" = efi ]; then\n\
                     \x20       set pxe_boot_selected=0\n\
                     \x20       source \"(http,{host})/api/boot-selected?boot_id={id}&token={token}&menu=install\"\n\
                     \x20       if [ \"$pxe_boot_selected\" = 1 ]; then\n\
                     \x20           if configfile (http,{host}){prefix}{id}/{token}/grub.cfg; then\n\
                     \x20               true\n\
                     \x20           else\n\
                     \x20               echo 'Impossible de charger le menu d’installation.'\n\
                     \x20               echo 'Vérifiez que le système est prêt dans TWT Deploy.'\n\
                     \x20               sleep 10\n\
                     \x20           fi\n\
                     \x20       else\n\
                     \x20           echo 'Cette installation est indisponible. Consultez le suivi dans TWT Deploy.'\n\
                     \x20           sleep 10\n\
                     \x20       fi\n\
                     \x20   fi\n}}\n"
                ));
            }
        }
        "install" => body.push_str(&render(INSTALL, menu, machine.as_ref())),
        "rescue" => body.push_str(&render(RESCUE, menu, machine.as_ref())),
        "disktest" => body.push_str(&render(DISK_TEST, menu, machine.as_ref())),
        "wipe" => body.push_str(&render(WIPE, menu, machine.as_ref())),
        "local" => {
            let local = render(LOCAL, menu, machine.as_ref());
            let loader = match (config["distro"].as_str().and_then(efi_folder), arch) {
                (Some(folder @ ("opensuse" | "sles")), _) => format!("/EFI/{folder}/shim.efi"),
                (Some(folder), "arm64") => format!("/EFI/{folder}/shimaa64.efi"),
                (Some(folder), _) => format!("/EFI/{folder}/shimx64.efi"),
                (None, "arm64") => "/EFI/debian/grubaa64.efi".into(),
                (None, _) => "/EFI/debian/shimx64.efi".into(),
            };
            let mut local = local.replace("/EFI/debian/shimx64.efi", &loader);
            if config["distro"] == "oracle" {
                let oracle = loader.replace("/redhat/", "/oracle/");
                let search = format!("    if search --no-floppy --file --set=root {loader}; then");
                local = local.replace(&search, &format!(
                    "    if search --no-floppy --file --set=root {oracle}; then\n        if chainloader {oracle}; then\n            boot\n        fi\n    fi\n{search}"
                ));
            }
            if config["distro"] == "xcp-ng" {
                let fallback = "/EFI/xenserver/grubx64.efi";
                let firmware = "    echo \"Retour au firmware dans 10 secondes.\"";
                local = local.replace(firmware, &format!(
                    "    if search --no-floppy --file --set=root {fallback}; then\n        if chainloader {fallback}; then\n            boot\n        fi\n    fi\n{firmware}"
                ));
            }
            body.push_str(&local);
        }
        _ => body.push_str(&render(DISCOVERY, menu, machine.as_ref())),
    }
    body.push_str(&format!(
        "\nmenuentry 'Autres options de démarrage' {{\n    {}\n    configfile (tftp,{server})/grub/grub.cfg\n}}\n",
        signal("other")
    ));
    tx.commit()?;
    Ok(reply(200, body))
}

fn efi_folder(distro: &str) -> Option<&'static str> {
    match distro {
        "almalinux" => Some("almalinux"),
        "centos" => Some("centos"),
        "fedora" => Some("fedora"),
        "proxmox" | "proxmox-backup" => Some("proxmox"),
        "rhel" | "oracle" => Some("redhat"),
        "rocky" => Some("rocky"),
        "opensuse" => Some("opensuse"),
        "sles" => Some("sles"),
        "xcp-ng" => Some("xenserver"),
        "ubuntu" => Some("ubuntu"),
        _ => None,
    }
}

fn architecture(raw: &str) -> Option<&'static str> {
    match raw {
        "amd64" | "x86_64" => Some("amd64"),
        "arm64" | "aarch64" => Some("arm64"),
        "i386" | "i686" => Some("i386"),
        _ => None,
    }
}

pub(crate) fn codename(raw: &str) -> Option<&'static str> {
    match raw {
        "bullseye" => Some("bullseye"),
        "bookworm" => Some("bookworm"),
        "trixie" => Some("trixie"),
        "forky" => Some("forky"),
        _ => None,
    }
}

fn machine_codename(machine: &Machine) -> Option<&'static str> {
    let config: Value =
        serde_json::from_str(machine.config.as_deref().unwrap_or_default()).unwrap_or_default();
    let name = config["codename"].as_str().filter(|name| !name.trim().is_empty()).or(machine.codename.as_deref());
    name.and_then(|name| codename(&name.trim().to_ascii_lowercase()))
        .or_else(
            || match config["version_full"].as_str()?.split('.').next()? {
                "11" => Some("bullseye"),
                "12" => Some("bookworm"),
                "13" => Some("trixie"),
                "14" => Some("forky"),
                _ => None,
            },
        )
        .or_else(|| machine.preset_distro.as_deref().and_then(codename))
}

fn reply(status: u16, body: impl Into<String>) -> HttpResponse {
    response(status, TEXT, body).with_header(header("Cache-Control", "no-store"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    #[test]
    fn two_targets_only_boot_the_installer_for_one_explicit_selection() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql")).unwrap();
        let a = "02:00:00:00:00:0a";
        let b = "02:00:00:00:00:0b";
        let client_a = Ipv4Addr::new(192, 0, 2, 10);
        let client_b = Ipv4Addr::new(192, 0, 2, 11);
        db.execute_batch(
            "INSERT INTO settings(key,value) VALUES
             ('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');",
        ).unwrap();
        // Both machines are known to have a system on their local disk.
        for (mac, name) in [(a, "cible-a"), (b, "cible-b")] {
            db.execute(
                "INSERT INTO machines(mac,hostname,status,local_boot_source) VALUES (?,?,'installed','manual')",
                params![mac, name],
            ).unwrap();
        }
        let menu = |db: &mut Connection, mac, client: Ipv4Addr| {
            let response = serve(db, Some(client.into()), mac, "amd64", None).unwrap();
            assert_eq!(response.status_code().0, 200);
            let body = String::from_utf8(response.into_reader().into_inner()).unwrap();
            let session = db.query_row(
                "SELECT id,token,default_menu,action_id FROM boot_sessions WHERE mac=?1 ORDER BY id DESC LIMIT 1",
                [mac],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?,
                          row.get::<_, String>(2)?, row.get::<_, Option<i64>>(3)?)),
            ).unwrap();
            assert!(body.contains("set default=0"));
            assert!(!body.contains("if source"), "GRUB's source always succeeds: {body}");
            let first = body.lines().find(|line| line.starts_with("menuentry ")).unwrap();
            match session.2.as_str() {
                "local" => {
                    assert!(first.contains("Démarrer sur le système installé"));
                    assert!(!body.contains("Installation automatique"));
                }
                "install" => {
                    assert!(first.contains("Installation automatique : cible-a"));
                    assert!(body.contains(&format!("/pxe/preseed.cfg?mac={mac}")));
                    assert_selection_guard(&body, "    set pxe_boot_selected=0\n    source \"(http,192.0.2.1)/api/boot-selected?",
                        "    if [ \"$pxe_boot_selected\" = 1 ]; then\n        linux ");
                }
                "discovery" => assert!(first.contains("Identification du matériel")),
                other => panic!("unexpected menu {other}: {first}"),
            }
            println!("{mac} → {}", session.2);
            session
        };
        assert_eq!(menu(&mut db, a, client_a).2, "local");
        assert_eq!(menu(&mut db, b, client_b).2, "local");
        db.execute("UPDATE machines SET status='configured' WHERE mac=?", [a]).unwrap();
        assert_eq!(menu(&mut db, a, client_a).2, "local", "an unarmed configured target still uses its disk");
        let token = "a".repeat(64);
        db.execute(
            "INSERT INTO actions(machine_id,type,status,token) SELECT id,'install_only','pending',?1 FROM machines WHERE mac=?2",
            params![token, a],
        ).unwrap();
        let action = db.last_insert_rowid();
        let mut snapshot = json!({
            "_pending_action_id": action, "distro": "debian", "codename": "trixie",
            "system_disk_path": "/dev/sda"
        });
        db.execute("UPDATE machines SET install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), a]).unwrap();
        assert_eq!(menu(&mut db, a, client_a).2, "local", "an action without an identified disk cannot start");
        snapshot["system_disk_identity"] = json!({"kind":"serial", "value":"FIXTURE-A-ONLY", "status":"valid"});
        db.execute(
            "UPDATE machines SET status='configured',install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), a],
        ).unwrap();
        let first = menu(&mut db, a, client_a);
        assert_eq!((first.2.as_str(), first.3), ("install", Some(action)));
        let unselected = menu(&mut db, a, client_a);
        snapshot["system_disk_identity"]["value"] = json!("FIXTURE-B-ONLY");
        db.execute(
            "UPDATE machines SET status='configured',install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), b],
        ).unwrap();
        let other_target = menu(&mut db, b, client_b);
        assert_eq!((other_target.2.as_str(), other_target.3), ("local", None));
        let select = |db: &mut Connection, boot: &(i64, String, String, Option<i64>), peer: Ipv4Addr| {
            crate::pxe::record_boot_selection(db, &boot.0.to_string(), &boot.1, "install", Some(peer.into())).unwrap()
        };
        assert!(!select(&mut db, &first, client_b));
        assert!(select(&mut db, &first, client_a));
        println!("Sélection consommée pour A");
        assert_eq!(menu(&mut db, a, client_a).2, "local", "an accepted selection consumes this PXE boot");
        assert_eq!(menu(&mut db, b, client_b).2, "local");
        assert!(!select(&mut db, &unselected, client_a));
        assert!(!select(&mut db, &first, client_a));

        let response = crate::preseed::serve(&mut db, Some(client_a), a, None).unwrap();
        assert_eq!(response.status_code().0, 200);
        let seed = String::from_utf8(response.into_reader().into_inner()).unwrap();
        assert!(seed.contains("partman/early_command"));
        assert!(seed.contains(&format!("'/dev/sda:{}'", STANDARD.encode("FIXTURE-A-ONLY"))));
        assert_eq!(
            menu(&mut db, a, client_a).2,
            "discovery",
            "the disk is not marked bootable while the installer is running"
        );
        assert_eq!(
            crate::install::end(
                &mut db,
                true,
                a,
                &token,
                crate::install::EndReport {
                    status: "success",
                    ..Default::default()
                }
            )
            .unwrap()
            .0,
            200
        );
        assert_eq!(menu(&mut db, a, client_a).2, "local");
        assert_eq!(menu(&mut db, b, client_b).2, "local");
    }

    fn assert_selection_guard(body: &str, source: &str, guarded: &str) {
        let source = body.find(source).unwrap_or_else(|| panic!("missing selection source: {body}"));
        let guarded = body.find(guarded).unwrap_or_else(|| panic!("missing selection test: {body}"));
        assert!(source < guarded, "the selection must be recorded before it is tested: {body}");
    }

    #[test]
    fn native_install_entry_only_continues_when_the_reply_sets_the_variable() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql")).unwrap();
        let mac = "02:00:00:00:00:0c";
        let client = Ipv4Addr::new(192, 0, 2, 12);
        db.execute_batch(
            "INSERT INTO settings(key,value) VALUES
             ('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');",
        ).unwrap();
        db.execute(
            "INSERT INTO machines(mac,hostname,status) VALUES (?1,'cible-c','configured')",
            [mac],
        ).unwrap();
        let machine = db.last_insert_rowid();
        db.execute(
            "INSERT INTO actions(machine_id,type,status,token) VALUES (?1,'install_only','pending',?2)",
            params![machine, "c".repeat(64)],
        ).unwrap();
        let action = db.last_insert_rowid();
        let plan = json!({
            "_pending_action_id": action,
            "linux_deployment": {
                "source": {"Ubuntu": "24.04"}, "arch": "amd64", "boot_mac": mac,
                "client": client, "disk": "/dev/sda", "serial": "FIXTURE-C",
                "hostname": "cible-c", "login": "technique",
                "password_hash": "$6$fixturesalt$fixturehash"
            }
        });
        db.execute(
            "UPDATE machines SET install_config_json=?1 WHERE id=?2",
            params![plan.to_string(), machine],
        ).unwrap();

        let response = serve(&mut db, Some(client.into()), mac, "amd64", None).unwrap();
        let body = String::from_utf8(response.into_reader().into_inner()).unwrap();
        let (boot, token): (i64, String) = db.query_row(
            "SELECT id,token FROM boot_sessions WHERE default_menu='install'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert!(body.contains("menuentry 'Installation Linux programmée'"), "{body}");
        assert!(!body.contains("if source"), "GRUB's source always succeeds: {body}");
        assert_selection_guard(
            &body,
            &format!("        set pxe_boot_selected=0\n        source \"(http,192.0.2.1)/api/boot-selected?boot_id={boot}&token={token}&menu=install\"\n"),
            &format!("        if [ \"$pxe_boot_selected\" = 1 ]; then\n            if configfile (http,192.0.2.1)/pxe/linux/auto/{boot}/{token}/grub.cfg; then\n"),
        );
        assert!(body.contains("Impossible de charger le menu d’installation."));
        assert!(body.contains("Cette installation est indisponible."));

        let select = |db: &mut Connection| {
            let accepted = crate::pxe::record_boot_selection(
                db, &boot.to_string(), &token, "install", Some(client.into()),
            ).unwrap();
            crate::pxe::boot_selection_reply(accepted)
        };
        let (status, accepted) = select(&mut db);
        assert_eq!(status, 200);
        assert!(accepted.lines().any(|line| line == "set pxe_boot_selected=1"), "{accepted}");
        let (status, replayed) = select(&mut db);
        assert_eq!(status, 404);
        assert!(!replayed.contains("pxe_boot_selected"), "{replayed}");
    }

    #[test]
    fn dhcp_observation_does_not_start_inventory_but_serving_discovery_does() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO settings(key,value) VALUES
             ('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');",
        )
        .unwrap();
        let mac = "02:00:00:00:00:33";
        let client = Ipv4Addr::new(192, 0, 2, 22);
        crate::pxe::boot_events::dhcp(&mut db, &Default::default(), mac, Some(client), true)
            .unwrap();
        let status = |db: &Connection| {
            db.query_row("SELECT status FROM machines WHERE mac=?1", [mac], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
        };
        assert_eq!(status(&db), "unknown");

        serve(&mut db, Some(client.into()), mac, "amd64", None).unwrap();
        assert_eq!(status(&db), "inventorying");
        let menu: String = db
            .query_row("SELECT default_menu FROM boot_sessions", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(menu, "discovery");
    }

    #[test]
    fn the_local_menu_starts_the_loader_of_the_installed_system() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO settings(key,value) VALUES
             ('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');
             INSERT INTO machines(mac,status,local_boot_source) VALUES('02:00:00:00:00:44','installed','pxe');",
        )
        .unwrap();
        for (distro, arch, loader) in [
            ("almalinux", "amd64", "/EFI/almalinux/shimx64.efi"),
            ("rocky", "arm64", "/EFI/rocky/shimaa64.efi"),
            ("rhel", "amd64", "/EFI/redhat/shimx64.efi"),
            ("oracle", "amd64", "/EFI/redhat/shimx64.efi"),
            ("oracle", "arm64", "/EFI/redhat/shimaa64.efi"),
            ("opensuse", "amd64", "/EFI/opensuse/shim.efi"),
            ("opensuse", "arm64", "/EFI/opensuse/shim.efi"),
            ("sles", "amd64", "/EFI/sles/shim.efi"),
            ("sles", "arm64", "/EFI/sles/shim.efi"),
            ("xcp-ng", "amd64", "/EFI/xenserver/shimx64.efi"),
            ("ubuntu", "amd64", "/EFI/ubuntu/shimx64.efi"),
            ("ubuntu", "arm64", "/EFI/ubuntu/shimaa64.efi"),
            ("proxmox", "amd64", "/EFI/proxmox/shimx64.efi"),
            ("proxmox-backup", "amd64", "/EFI/proxmox/shimx64.efi"),
            ("proxmox", "arm64", "/EFI/proxmox/shimaa64.efi"),
            ("debian", "amd64", "/EFI/debian/shimx64.efi"),
            ("debian", "arm64", "/EFI/debian/grubaa64.efi"),
        ] {
            db.execute(
                "UPDATE machines SET boot_arch=?1,install_config_json=json_object('distro',?2)",
                [arch, distro],
            )
            .unwrap();
            let client = Ipv4Addr::new(192, 0, 2, 23);
            let response =
                serve(&mut db, Some(client.into()), "02:00:00:00:00:44", arch, None).unwrap();
            let body = String::from_utf8(response.into_reader().into_inner()).unwrap();
            assert!(body.contains(&format!("if chainloader {loader}; then")), "{body}");
            let fallback = if distro == "oracle" {
                let oracle = loader.replace("/redhat/", "/oracle/");
                assert!(
                    body.contains(&format!("if chainloader {oracle}; then")),
                    "{body}"
                );
                body.matches(&oracle).count()
            } else if distro == "xcp-ng" {
                let grub = "/EFI/xenserver/grubx64.efi";
                assert!(
                    body.contains(&format!("if chainloader {grub}; then")),
                    "{body}"
                );
                body.matches(grub).count()
            } else {
                0
            };
            assert_eq!(
                body.matches("/EFI/").count(),
                body.matches(loader).count() + fallback,
                "{body}"
            );
        }
    }

    #[test]
    fn a_recorded_secondary_card_gets_the_install_menu_unless_it_is_shared() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            r#"INSERT INTO settings(key,value) VALUES
               ('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');
               INSERT INTO machines(id,mac,hostname,status,inventory_json,install_config_json)
               VALUES(1,'02:00:00:00:00:01','cible','configured',
                 '{"interfaces":[{"mac":"02:00:00:00:00:02"}]}',
                 '{"distro":"debian","codename":"trixie","system_disk_path":"/dev/sda",
                   "system_disk_identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}');
               INSERT INTO actions(machine_id,type,status,token)
               VALUES(1,'install_only','pending',printf('%064d',0));
               UPDATE machines SET install_config_json=json_set(install_config_json,'$._pending_action_id',1);"#,
        )
        .unwrap();
        let second = "02:00:00:00:00:02";
        let menu = |db: &mut Connection| {
            let response = serve(db, Some(Ipv4Addr::new(192, 0, 2, 10).into()), second, "amd64", None)
                .unwrap();
            String::from_utf8(response.into_reader().into_inner()).unwrap()
        };
        let devices = |db: &Connection| {
            db.query_row("SELECT count(*) FROM machines", [], |row| row.get::<_, i64>(0))
                .unwrap()
        };

        let body = menu(&mut db);
        assert!(body.contains(&format!("/pxe/preseed.cfg?mac={second}")), "{body}");
        assert_eq!(devices(&db), 1);

        db.execute_batch(
            r#"INSERT INTO machines(id,mac,inventory_json)
               VALUES(2,'02:00:00:00:00:09','{"interfaces":[{"mac":"02:00:00:00:00:02"}]}');"#,
        )
        .unwrap();
        let body = menu(&mut db);
        assert!(!body.contains("/pxe/preseed.cfg"), "{body}");
        assert!(body.contains("Identification du matériel"), "{body}");
        assert_eq!(devices(&db), 2, "a shared card must not create a third record");
    }
}
