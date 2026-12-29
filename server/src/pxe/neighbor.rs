// SPDX-License-Identifier: AGPL-3.0-only
//! Le serveur partage le lien des appareils qu’il démarre : le noyau sait quelle carte répond
//! à une adresse.

use super::{card_macs, normalize_mac, owners_of_mac};
use crate::boot_networks;
use rusqlite::{params, Connection};
use std::net::{IpAddr, Ipv4Addr};

pub(crate) const REFUSED: &str = "# Carte réseau inconnue de cet appareil\n";

#[cfg(not(test))]
fn table() -> String {
    std::fs::read_to_string("/proc/net/arp").unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    pub(crate) static TABLE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[cfg(test)]
fn table() -> String {
    TABLE.with_borrow(Clone::clone)
}

pub(crate) fn macs(peer: Ipv4Addr) -> Vec<String> {
    let peer = peer.to_string();
    table()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            (fields.next()? == peer).then_some(())?;
            normalize_mac(fields.nth(2)?).filter(|mac| mac != "00:00:00:00:00:00")
        })
        .collect()
}

/// La carte qui parle, si ce n’est pas celle attendue.
pub(crate) fn other_card(peer: Option<IpAddr>, mac: &str) -> Option<String> {
    let Some(IpAddr::V4(peer)) = peer else {
        return None;
    };
    let seen = macs(peer);
    if seen.iter().any(|card| card.eq_ignore_ascii_case(mac)) {
        return None;
    }
    seen.into_iter().next()
}

/// Un programme de ce serveur n’est pas un appareil.
fn own_address(db: &Connection, peer: Ipv4Addr) -> rusqlite::Result<bool> {
    Ok(peer.is_loopback()
        || crate::setting(db, "pxe_ip")?.parse() == Ok(peer)
        || boot_networks::configured(db)
            .ok()
            .flatten()
            .is_some_and(|networks| networks.iter().any(|network| network.address == peer)))
}

/// La demande ne vient d’aucune carte de l’appareil. Le refus est noté dans son journal.
pub(crate) fn foreign(
    db: &Connection,
    peer: Option<IpAddr>,
    machine: i64,
) -> rusqlite::Result<bool> {
    let Some(IpAddr::V4(peer)) = peer else {
        return Ok(false);
    };
    if own_address(db, peer)? {
        return refuse(db, machine, "Demande réseau refusée : elle vient de ce serveur, et non de cet appareil.");
    }
    let seen = macs(peer);
    let Some(card) = seen.first() else {
        return Ok(false);
    };
    let (mac, inventory): (String, Option<String>) = db.query_row(
        "SELECT mac, inventory_json FROM machines WHERE id = ?",
        [machine],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut known = card_macs(inventory.as_deref());
    known.push(mac.to_ascii_lowercase());
    if seen.iter().any(|card| known.contains(card)) {
        return Ok(false);
    }
    let message = format!("Demande réseau refusée : {peer} répond avec la carte {card}, qui n’est pas celle de cet appareil.");
    refuse(db, machine, &message)
}

fn refuse(db: &Connection, machine: i64, message: &str) -> rusqlite::Result<bool> {
    db.execute(
        "INSERT INTO machine_events(machine_id, level, message)
         SELECT ?1, 'warning', ?2 WHERE NOT EXISTS (
             SELECT 1 FROM machine_events WHERE machine_id = ?1 AND level = 'warning'
             AND message LIKE 'Demande réseau refusée%' AND created_at >= datetime('now','-10 minutes'))",
        params![machine, message],
    )?;
    Ok(true)
}

/// Même question pour un appareil désigné par la MAC de la demande.
pub(crate) fn refused(
    db: &Connection,
    peer: Option<IpAddr>,
    raw_mac: &str,
) -> rusqlite::Result<bool> {
    let Some(mac) = normalize_mac(raw_mac) else {
        return Ok(false);
    };
    let owners = owners_of_mac(db, &mac)?;
    for owner in &owners {
        if !foreign(db, peer, *owner)? {
            return Ok(false);
        }
    }
    Ok(!owners.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{handle_request, Method, PxeRequest, Routes};
    use rusqlite::Connection;
    use std::path::{Path, PathBuf};

    const WIPED: &str = "02:00:00:00:00:0a";
    const SECOND: &str = "02:00:00:00:00:0b";
    const TESTED: &str = "02:00:00:00:00:0c";
    const OTHER: &str = "02:00:00:00:00:66";
    const ARP: &str = "IP address       HW type     Flags       HW address            Mask     Device
192.0.2.10       0x1         0x2         02:00:00:00:00:0b     *        eth0
192.0.2.12       0x1         0x2         02:00:00:00:00:0c     *        eth0
192.0.2.66       0x1         0x2         02:00:00:00:00:66     *        eth0
192.0.2.67       0x1         0x0         00:00:00:00:00:00     *        eth0
";

    struct Site(PathBuf);

    impl Drop for Site {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Site {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("pxe-neighbor-{}", crate::random_hex::<8>().unwrap()));
            std::fs::create_dir(&root).unwrap();
            let site = Self(root);
            let db = site.open();
            db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql")).unwrap();
            db.execute_batch(&format!(
                r#"INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1');
                INSERT INTO machines(id,mac,status,next_action,inventory_json) VALUES
                    (1,'{WIPED}','wiping','reboot','{{"interfaces":[{{"mac":"{WIPED}"}},{{"mac":"{SECOND}"}}]}}'),
                    (2,'{TESTED}','testing',NULL,'{{"interfaces":[{{"mac":"{TESTED}"}}]}}');
                INSERT INTO actions(id,machine_id,type,status,token) VALUES
                    (1,1,'wipe_only','pending','{}'),(2,2,'disktest','pending','{}');
                INSERT INTO wipes(machine_id,disks_json,wipe_mode,wipe_status,action_id)
                    VALUES(1,'[{{"name":"sda","mode":"partial"}}]','partial','pending',1);
                INSERT INTO disk_tests(machine_id,jobs_json,parallel,job_status,action_id)
                    VALUES(2,'[{{"disk":"/dev/sda","mode":"smart_short"}}]',0,'pending',2);"#,
                "a".repeat(64),
                "b".repeat(64),
            ))
            .unwrap();
            site
        }

        fn path(&self) -> PathBuf {
            self.0.join("test.sqlite")
        }

        fn open(&self) -> Connection {
            Connection::open(self.path()).unwrap()
        }

        fn ask(&self, peer: &str, uri: &str, bearer: &str) -> (u16, String) {
            self.send(Method::Get, peer, uri, bearer, "")
        }

        fn send(&self, method: Method, peer: &str, uri: &str, bearer: &str, body: &str) -> (u16, String) {
            let catalog = serde_json::from_str(include_str!("../checkpoints.json")).unwrap();
            let mut body = body.as_bytes();
            let mut request = PxeRequest {
                uri: uri.to_owned(),
                method,
                headers: vec![("Authorization".to_owned(), format!("Bearer {bearer}"))],
                body: &mut body,
                network: None,
            };
            let path: &Path = &self.path();
            let reply = handle_request(&mut request, &Routes::Full(path), &catalog, Some(peer.parse().unwrap()));
            let status = reply.status_code().0;
            let mut text = String::new();
            std::io::Read::read_to_string(&mut reply.into_reader(), &mut text).unwrap();
            (status, text)
        }
    }

    #[test]
    fn an_operation_is_only_given_to_a_card_of_its_device() {
        TABLE.set(ARP.to_owned());
        let site = Site::new();
        let requests = [
            format!("/wipe.sh?mac={WIPED}"),
            format!("/api/discovery-action?mac={WIPED}"),
            format!("/api/machine-ready?mac={WIPED}"),
            format!("/api/discovery?phase=action_poweroff&mac={WIPED}"),
            format!("{}?mac={WIPED}", crate::PRESEED),
            format!("{}?mac={WIPED}&arch=amd64", crate::GRUB_CONFIG),
            format!("{}?mac={WIPED}", crate::BIOS_CONFIG),
            format!("/api/disktest-job?mac={TESTED}"),
        ];
        for uri in &requests {
            let (status, body) = site.ask("192.0.2.66", uri, "");
            assert_eq!(status, 403, "{uri}: {body}");
        }
        let db = site.open();
        let state: (String, i64, i64) = db
            .query_row(
                "SELECT next_action,(SELECT COUNT(*) FROM boot_sessions),
                        (SELECT COUNT(*) FROM machine_events WHERE level='warning') FROM machines WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(state, ("reboot".to_owned(), 0, 2));

        // Its second card, recorded by the inventory, speaks for the device.
        for uri in &requests[..7] {
            assert_ne!(site.ask("192.0.2.10", uri, "").0, 403, "{uri}");
        }
        assert_eq!(site.ask("192.0.2.12", &requests[7], "").0, 200);
        // Without an entry in the table, the request is served as before.
        for peer in ["192.0.2.67", "192.0.2.68"] {
            assert_eq!(site.ask(peer, &requests[0], "").0, 200);
        }
        // Outside the PXE network or from this server, a waiting order stays with its device.
        db.execute("UPDATE machines SET next_action='reboot' WHERE id=1", []).unwrap();
        for peer in ["198.51.100.5", "127.0.0.1", "::ffff:127.0.0.1", "192.0.2.1"] {
            for uri in &requests[1..4] {
                assert_eq!(site.ask(peer, uri, "").0, 403, "{peer} {uri}");
            }
        }
        for uri in &requests[..7] {
            assert_eq!(site.ask("192.0.2.1", uri, "").0, 403, "{uri}");
        }
        let order: String = db.query_row("SELECT next_action FROM machines WHERE id=1", [], |row| row.get(0)).unwrap();
        assert_eq!(order, "reboot");
        // A card recorded on two devices designates neither.
        db.execute(
            r#"UPDATE machines SET inventory_json='{"interfaces":[{"mac":"02:00:00:00:00:0b"},{"mac":"02:00:00:00:00:0c"}]}' WHERE id=1"#,
            [],
        )
        .unwrap();
        for uri in [format!("/api/disktest-job?mac={TESTED}"), format!("/api/discovery-action?mac={TESTED}"), format!("/wipe.sh?mac={TESTED}"),
            format!("/api/machine-ready?mac={TESTED}"), format!("/api/discovery?phase=action_poweroff&mac={TESTED}")] {
            assert_eq!(site.ask("192.0.2.12", &uri, "").0, 409, "{uri}");
        }
        TABLE.set(String::new());
    }

    #[test]
    fn les_declarations_d_installation_sont_verifiees_sur_le_reseau() {
        TABLE.set(ARP.to_owned());
        let token = "c".repeat(64);
        for (peer, accepted) in [
            ("192.0.2.66", false),
            ("192.0.2.10", true),
            ("192.0.2.68", true),
        ] {
            let site = Site::new();
            let db = site.open();
            db.execute_batch(&format!(
                "UPDATE machines SET status='installing' WHERE id=1;
                 INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,1,'install_only','running','{token}');
                 INSERT INTO installations(machine_id,action_id,install_status) VALUES(1,3,'in_progress');"
            ))
            .unwrap();
            let (status, _) = site.send(
                Method::Post,
                peer,
                &format!("/api/install-end?mac={WIPED}"),
                &token,
                "",
            );
            let (_, receipt) = site.send(
                Method::Post,
                peer,
                &format!("/api/internal/checkpoint?mac={WIPED}&code=os_first_boot&ack=1"),
                &token,
                "{}",
            );
            let boot: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id=3 AND checkpoint='os_first_boot')",
                [],
                |row| row.get(0),
            ).unwrap();
            assert_eq!(
                (status, receipt.as_str(), boot),
                if accepted {
                    (200, "accepted\n", true)
                } else {
                    (403, "", false)
                },
                "{peer}"
            );
        }
    }

    #[test]
    fn an_inventory_is_only_replaced_from_a_card_of_its_device() {
        TABLE.set(ARP.to_owned());
        let site = Site::new();
        let report = |mac: &str| {
            format!(r#"{{"mac":"{mac}","inventory":{{}},"disks":[],"interfaces":[{{"mac":"{WIPED}"}},{{"mac":"{mac}"}}]}}"#)
        };
        for mac in [WIPED, OTHER] {
            let (status, body) = site.send(Method::Post, "192.0.2.66", "/api/discovery", "", &report(mac));
            assert_eq!(status, 403, "{body}");
        }
        let (status, body) = site.send(Method::Post, "192.0.2.10", "/api/discovery", "", &report(WIPED));
        assert_eq!(status, 200, "{body}");
        // Without a recorded card, the first inventory comes from the address of the device.
        site.open().execute("UPDATE machines SET inventory_json=NULL WHERE id=1", []).unwrap();
        for mac in [WIPED, OTHER] {
            let (status, body) = site.send(Method::Post, "192.0.2.66", "/api/discovery", "", &report(mac));
            assert_eq!(status, 403, "{body}");
        }
        let empty: bool = site
            .open()
            .query_row("SELECT inventory_json IS NULL FROM machines WHERE id=1", [], |row| row.get(0))
            .unwrap();
        assert!(empty);
        TABLE.set(ARP.replace(SECOND, WIPED));
        let (status, body) = site.send(Method::Post, "192.0.2.10", "/api/discovery", "", &report(WIPED));
        assert_eq!(status, 200, "{body}");
        TABLE.set(ARP.to_owned());
        // The report that creates a device from another card asks for a check.
        let created = "02:00:00:00:00:77";
        let body = format!(r#"{{"mac":"{created}","inventory":{{}},"disks":[],"interfaces":[{{"mac":"{created}"}},{{"mac":"{OTHER}"}}]}}"#);
        let (status, body) = site.send(Method::Post, "192.0.2.66", "/api/discovery", "", &body);
        assert_eq!(status, 200, "{body}");
        let warned: bool = site
            .open()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM machine_events WHERE message LIKE 'Premier inventaire reçu%'
                 AND machine_id=(SELECT id FROM machines WHERE mac=?))",
                [created],
                |row| row.get(0),
            )
            .unwrap();
        assert!(warned);
        TABLE.set(String::new());
    }

    #[test]
    fn a_step_is_recorded_with_the_token_of_its_installation() {
        let site = Site::new();
        let db = site.open();
        let token = "c".repeat(64);
        db.execute_batch(&format!(
            "INSERT INTO machines(id,mac,status) VALUES(3,'{OTHER}','installing');
             INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,3,'install_only','running','{token}');
             INSERT INTO installations(id,machine_id,install_status,action_id) VALUES(9,3,'in_progress',3);"
        ))
        .unwrap();
        let uri = format!("/api/task-phase?task=install&mac={OTHER}&phase=disk-guard&status=success");
        let steps = || -> i64 { db.query_row("SELECT COUNT(*) FROM task_phases", [], |row| row.get(0)).unwrap() };
        assert_eq!(site.ask("192.0.2.66", "/api/task-phase", "").0, 400);
        for (uri, token) in [
            (uri.clone(), String::new()),
            (uri.clone(), "a".repeat(64)),
            (format!("{uri}&id=9"), String::new()),
            (uri.replace("task=install", "task=wipe"), token.clone()),
            (uri.replace(OTHER, WIPED), token.clone()),
        ] {
            assert_eq!(site.ask("192.0.2.66", &uri, &token).0, 404, "{uri}");
        }
        assert_eq!(steps(), 0);
        assert_eq!(site.ask("192.0.2.66", &uri, &token).0, 204);
        assert_eq!(steps(), 1);
        db.execute("UPDATE installations SET install_status='success' WHERE id=9", []).unwrap();
        assert_eq!(site.ask("192.0.2.66", &uri.replace("disk-guard", "finished"), &token).0, 404);
        assert_eq!(steps(), 1);
    }
}
