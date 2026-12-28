// SPDX-License-Identifier: LGPL-3.0-only

use crate::pxe::boot_events::{bios_reboot, log_once, PXELINUX};
use crate::{boot_networks::Network, header, install, pxe, response, setting, HttpResponse, TEXT};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr};

struct Machine {
    id: i64,
    hostname: String,
    status: String,
    rescue: bool,
    local_boot_source: String,
    config: Option<String>,
}

pub fn serve(
    db: &mut Connection,
    peer: Option<IpAddr>,
    raw_mac: &str,
    boot_id: &str,
    token: &str,
    link: Option<&Network>,
) -> rusqlite::Result<HttpResponse> {
    let subnet = link.map_or_else(|| setting(db, "pxe_subnet"), |item| Ok(item.subnet.clone()))?;
    if pxe::parse_subnet(crate::php_trim(&subnet)).is_none() {
        return Ok(reply(503, "# Invalid PXE network configuration\n"));
    }
    let Some(IpAddr::V4(peer)) =
        peer.filter(|peer| matches!(peer, IpAddr::V4(ip) if pxe::client_in_subnet(*ip, &subnet)))
    else {
        return Ok(reply(403, "# Client outside PXE subnet\n"));
    };
    let server = link.map_or_else(
        || setting(db, "pxe_ip"),
        |item| Ok(item.address.to_string()),
    )?;
    let Ok(server) = server.parse::<Ipv4Addr>() else {
        return Ok(reply(503, "# PXE address unavailable\n"));
    };
    let Some(mac) = pxe::normalize_mac(raw_mac) else {
        return Ok(reply(400, "# Invalid PXE MAC address\n"));
    };
    if pxe::neighbor::refused(db, Some(IpAddr::V4(peer)), &mac)? {
        return Ok(reply(403, pxe::neighbor::REFUSED));
    }
    let port = std::env::var("PXE_HTTP_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(80);
    let host = crate::linux_install::authority(server, port);
    let selecting = !boot_id.is_empty() || !token.is_empty();

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Une carte commune à plusieurs appareils n’en désigne aucun : repli en découverte.
    let owner = match pxe::owners_of_mac(&tx, &mac)?.as_slice() {
        [id] => Some(*id),
        _ => None,
    };
    let machine = tx
        .query_row(
            "SELECT id,COALESCE(hostname,''),status,rescue_mode,local_boot_source,install_config_json
             FROM machines WHERE id=?1",
            [owner],
            |row| {
                Ok(Machine {
                    id: row.get(0)?,
                    hostname: row.get(1)?,
                    status: row.get(2)?,
                    rescue: row.get::<_, i64>(3)? == 1,
                    local_boot_source: row.get(4)?,
                    config: row.get(5)?,
                })
            },
        )
        .optional()?;
    let fallback = fallback_menu(server, machine.as_ref());
    let Some(machine) = machine else {
        return Ok(if selecting {
            rejected()
        } else {
            reply(200, fallback)
        });
    };
    let client = peer.to_string();
    let session_action = if selecting {
        let session = tx
            .query_row(
                "SELECT action_id FROM boot_sessions
                 WHERE id=?1 AND token=?2 AND client_ip=?3 AND mac=?4
                 AND machine_id=?5 AND default_menu='install'",
                params![boot_id, token, client, mac, machine.id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?;
        let Some(action) = session else {
            return Ok(rejected());
        };
        action
    } else {
        None
    };

    let action = tx
        .query_row(
            "SELECT id FROM actions WHERE machine_id=?1 AND status IN ('pending','running')
             ORDER BY id DESC LIMIT 1",
            [machine.id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    let Some(action) = action.filter(|action| !selecting || session_action == Some(*action)) else {
        return Ok(reply(200, fallback));
    };
    if !install::boot_action_available(&tx, machine.id, action)? {
        if !selecting {
            bios_reboot(&tx, machine.id, action, "bios.cfg")?;
            tx.commit()?;
        }
        return Ok(reply(200, fallback));
    }
    let Some(installer) = install_menu(&tx, &machine, &host, &mac)? else {
        return Ok(reply(200, fallback));
    };
    if selecting {
        let accepted = pxe::record_boot_selection_in_transaction(
            &tx,
            boot_id,
            token,
            "install",
            Some(peer.into()),
            "PXELINUX",
        )?;
        if accepted {
            let data = json!({"bootloader": PXELINUX, "ip": peer, "src": "bios.cfg"});
            log_once(&tx, machine.id, action, "grub_config_served_install", &data)?;
            pxe::enqueue_menus(&tx)?;
        }
        tx.commit()?;
        return Ok(reply(200, if accepted { installer } else { fallback }));
    }

    let Ok(token) = crate::random_token() else {
        return Ok(reply(200, fallback));
    };
    tx.execute(
        "INSERT INTO boot_sessions (machine_id,action_id,mac,default_menu,token,client_ip)
         VALUES (?1,?2,?3,'install',?4,?5)",
        params![machine.id, action, mac, token, client],
    )?;
    let boot_id = tx.last_insert_rowid();
    // dnsmasq ne signale ni les baux déjà connus, ni l’adresse des clients en proxy.
    let data = json!({"mac": mac, "dhcp_ip": peer, "src": "bios.cfg"});
    log_once(&tx, machine.id, action, "dhcp_request_install", &data)?;
    tx.commit()?;
    let path = crate::BIOS_CONFIG;
    Ok(reply(
        200,
        format!(
            "DEFAULT install\nPROMPT 0\nTIMEOUT 30\nLABEL install\n  \
             CONFIG http://{host}{path}?mac={mac}&boot_id={boot_id}&token={token}\n"
        ),
    ))
}

fn install_menu(
    db: &Connection,
    machine: &Machine,
    host: &str,
    mac: &str,
) -> rusqlite::Result<Option<String>> {
    let config: Value = machine
        .config
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    // Native Linux deployment uses a distinct EFI-only installer. Debian's
    // preseed route does not serve these plans.
    if config.get("linux_deployment").is_some() || !crate::preseed::boot_disk_identified(&config) {
        return Ok(None);
    }
    let distro = config["distro"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("debian");
    let arch = std::env::var("DEBIAN_ARCH").unwrap_or_default();
    let arch = if arch.is_empty() { "amd64" } else { &arch };
    let version = config["version_full"].as_str().unwrap_or_default();
    if !valid_menu_component(distro) || !valid_menu_component(arch) {
        return Ok(None);
    }
    let version = if version.is_empty() {
        db.query_row(
            "SELECT version_full FROM os_images WHERE distro=?1 AND enabled=1 AND status='downloaded'
             AND version_full IS NOT NULL AND version_full!='' ORDER BY version_full DESC LIMIT 1",
            [distro],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default()
    } else {
        version.to_owned()
    };
    let base = if version.is_empty() {
        format!("http://{host}/netboot/{distro}/{arch}")
    } else if valid_menu_component(&version) {
        format!("http://{host}/netboot/{distro}/{version}/{arch}")
    } else {
        return Ok(None);
    };
    let kernel = std::env::var("KERNEL_OPTS").unwrap_or_default();
    let kernel = if kernel.is_empty() {
        "language=fr country=FR locale=fr_FR.UTF-8 keymap=fr ipv6.disable=1"
    } else {
        &kernel
    };
    if kernel.contains(['\n', '\r', '\0']) {
        return Ok(None);
    }
    let hostname: String = machine
        .hostname
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect();
    let hostname = if hostname.is_empty() {
        "unassigned"
    } else {
        &hostname
    };
    Ok(Some(format!(
        "DEFAULT install\nPROMPT 0\nTIMEOUT 30\nLABEL install\n  KERNEL {base}/linux\n  \
         APPEND vga=788 initrd={base}/initrd.gz {kernel} auto=true priority=critical \
         url=http://{host}/pxe/preseed.cfg?mac={mac} interface={mac} netcfg/dhcp_timeout=30 \
         hostname={hostname}\n  IPAPPEND 2\n"
    )))
}

fn valid_menu_component(component: &str) -> bool {
    // Match the worker's existing netboot path component format, including '+'.
    component.len() <= 128
        && component
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && !component.contains("..")
        && component
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}

fn fallback_menu(server: Ipv4Addr, machine: Option<&Machine>) -> String {
    if machine.is_some_and(|machine| {
        !machine.rescue
            && !matches!(
                machine.status.as_str(),
                "installing"
                    | "inventorying"
                    | "wiping"
                    | "testing"
                    | "unknown"
                    | "discovered"
                    | "tested"
                    | "failed"
                    | "wiped"
            )
            && matches!(machine.local_boot_source.as_str(), "pxe" | "manual")
    }) {
        "DEFAULT localboot\nPROMPT 0\nTIMEOUT 30\nLABEL localboot\n  LOCALBOOT 0\n".to_owned()
    } else {
        format!(
            "DEFAULT discovery\nPROMPT 0\nTIMEOUT 30\nLABEL discovery\n  \
             CONFIG tftp://{server}/pxelinux.cfg/default\n"
        )
    }
}

fn rejected() -> HttpResponse {
    reply(404, "# PXELINUX selection rejected\n")
}

fn reply(status: u16, body: impl Into<String>) -> HttpResponse {
    response(status, TEXT, body).with_header(header("Cache-Control", "no-store"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "02:00:00:00:00:0a";
    const B: &str = "02:00:00:00:00:0b";
    const CLIENT_A: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
    const CLIENT_B: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 11));

    fn fixture() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO settings (key,value) VALUES
             ('pxe_ip','192.0.2.1'),('pxe_subnet','192.0.2.0/24');",
        )
        .unwrap();
        for (mac, name) in [(A, "target-a"), (B, "target-b")] {
            db.execute(
                "INSERT INTO machines (mac,hostname,status,local_boot_source)
                 VALUES (?1,?2,'configured','manual')",
                params![mac, name],
            )
            .unwrap();
        }
        db
    }

    fn arm(db: &Connection, attempt: u8) -> (i64, Value) {
        db.execute(
            "INSERT INTO actions (machine_id,type,status,token)
             SELECT id,'install_only','pending',?1 FROM machines WHERE mac=?2",
            params![format!("{attempt:064x}"), A],
        )
        .unwrap();
        let action = db.last_insert_rowid();
        let snapshot = json!({
            "_pending_action_id": action,
            "distro": "debian",
            "version_full": "13.4.0",
            "system_disk_path": "/dev/sda",
            "system_disk_identity": {"kind": "serial", "value": "FIXTURE-A-ONLY", "status": "valid"}
        });
        put_snapshot(db, &snapshot);
        (action, snapshot)
    }

    fn put_snapshot(db: &Connection, snapshot: &Value) {
        db.execute(
            "UPDATE machines SET install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), A],
        )
        .unwrap();
    }

    fn body(res: HttpResponse, expected_status: u16) -> String {
        assert_eq!(res.status_code().0, expected_status);
        assert!(res.headers().iter().any(|header| {
            header.field.equiv("Cache-Control") && header.value.as_str() == "no-store"
        }));
        String::from_utf8(res.into_reader().into_inner()).unwrap()
    }

    fn menu(db: &mut Connection, mac: &str, peer: IpAddr) -> String {
        body(serve(db, Some(peer), mac, "", "", None).unwrap(), 200)
    }

    fn selection_menu(db: &mut Connection) -> (String, String) {
        let menu = menu(db, A, CLIENT_A);
        assert!(menu.starts_with("DEFAULT install\n"), "{menu}");
        assert!(
            !menu.contains("KERNEL") && !menu.contains("preseed"),
            "{menu}"
        );
        let query = menu
            .lines()
            .find_map(|line| line.trim().strip_prefix("CONFIG http://"))
            .and_then(|url| url.split_once("/pxe/bios.cfg?"))
            .unwrap()
            .1;
        let params = crate::parse_query(query.as_bytes());
        assert_eq!(crate::param(&params, "mac"), A);
        (
            crate::param(&params, "boot_id").to_owned(),
            crate::param(&params, "token").to_owned(),
        )
    }

    fn select(
        db: &mut Connection,
        boot: &(String, String),
        mac: &str,
        peer: IpAddr,
    ) -> HttpResponse {
        serve(db, Some(peer), mac, &boot.0, &boot.1, None).unwrap()
    }

    fn assert_local(menu: &str) {
        assert!(menu.starts_with("DEFAULT localboot\n"), "{menu}");
        assert!(menu.contains("LOCALBOOT 0"), "{menu}");
        assert!(
            !menu.contains("LABEL install") && !menu.contains("preseed"),
            "{menu}"
        );
    }

    #[test]
    fn two_targets_only_boot_the_installer_for_one_explicit_selection() {
        let mut db = fixture();
        assert_local(&menu(&mut db, A, CLIENT_A));
        assert_local(&menu(&mut db, B, CLIENT_B));

        let (action, snapshot) = arm(&db, 1);
        // A copy of the snapshot cannot arm the other machine.
        db.execute(
            "UPDATE machines SET install_config_json=?1 WHERE mac=?2",
            params![snapshot.to_string(), B],
        )
        .unwrap();
        assert_local(&menu(&mut db, B, CLIENT_B));
        let first = selection_menu(&mut db);
        let parallel = selection_menu(&mut db);
        assert_ne!(first, parallel);
        assert!(!body(select(&mut db, &first, A, CLIENT_B), 404).contains("preseed"));
        assert!(!body(select(&mut db, &first, B, CLIENT_A), 404).contains("preseed"));

        let installer = body(select(&mut db, &first, A, CLIENT_A), 200);
        assert!(installer.starts_with("DEFAULT install\n"), "{installer}");
        assert!(installer.contains("/netboot/debian/13.4.0/"), "{installer}");
        assert!(installer.contains(&format!("/pxe/preseed.cfg?mac={A} interface={A}")));
        assert_local(&body(select(&mut db, &first, A, CLIENT_A), 200));
        assert_local(&body(select(&mut db, &parallel, A, CLIENT_A), 200));
        assert_local(&menu(&mut db, A, CLIENT_A));
        assert_local(&menu(&mut db, B, CLIENT_B));

        let consumed = db
            .query_row(
                "SELECT count(*) FROM boot_sessions WHERE action_id=?1 AND selected_menu='install'",
                [action],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        assert_eq!(consumed, 1);
        let pending_renders: i64 = db.query_row(
            "SELECT count(*) FROM init_jobs WHERE job_type='bootstrap:render_templates' AND status='pending'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(pending_renders, 1);
    }

    #[test]
    fn stale_selection_cannot_start_a_replacement_action() {
        let mut db = fixture();
        let (action, _) = arm(&db, 1);
        let old = selection_menu(&mut db);
        db.execute(
            "UPDATE actions SET status='cancelled' WHERE id=?1",
            [action],
        )
        .unwrap();
        assert_local(&body(select(&mut db, &old, A, CLIENT_A), 200));

        arm(&db, 2);
        assert_local(&body(select(&mut db, &old, A, CLIENT_A), 200));
        let current = selection_menu(&mut db);
        assert!(body(select(&mut db, &current, A, CLIENT_A), 200).contains("preseed"));
    }

    #[test]
    fn unbootable_disk_and_ineligible_snapshots_fall_back_to_discovery() {
        let mut db = fixture();
        db.execute("UPDATE machines SET local_boot_source='none'", [])
            .unwrap();
        let assert_discovery = |menu: String| {
            assert!(menu.starts_with("DEFAULT discovery\n"), "{menu}");
            assert!(
                menu.contains("CONFIG tftp://192.0.2.1/pxelinux.cfg/default"),
                "{menu}"
            );
            assert!(
                !menu.contains("LABEL install") && !menu.contains("preseed"),
                "{menu}"
            );
        };
        assert_discovery(menu(&mut db, B, CLIENT_B));

        let (_, snapshot) = arm(&db, 1);
        let mut unidentified = snapshot.clone();
        unidentified
            .as_object_mut()
            .unwrap()
            .remove("system_disk_identity");
        put_snapshot(&db, &unidentified);
        assert_discovery(menu(&mut db, A, CLIENT_A));

        let mut native = snapshot;
        native["linux_deployment"] = json!({});
        put_snapshot(&db, &native);
        assert_discovery(menu(&mut db, A, CLIENT_A));
    }

    #[test]
    fn a_recorded_secondary_card_reaches_the_installer_unless_it_is_shared() {
        let mut db = fixture();
        arm(&db, 1);
        let second = "02:00:00:00:00:0c";
        db.execute(
            "UPDATE machines SET inventory_json=?1 WHERE mac=?2",
            params![json!({"interfaces":[{"mac": second}]}).to_string(), A],
        )
        .unwrap();

        let offered = menu(&mut db, second, CLIENT_A);
        assert!(offered.starts_with("DEFAULT install\n"), "{offered}");
        assert!(offered.contains(&format!("mac={second}")), "{offered}");

        db.execute(
            "UPDATE machines SET inventory_json=?1 WHERE mac=?2",
            params![json!({"interfaces":[{"mac": second}]}).to_string(), B],
        )
        .unwrap();
        let shared = menu(&mut db, second, CLIENT_A);
        assert!(shared.starts_with("DEFAULT discovery\n"), "{shared}");
    }
}
