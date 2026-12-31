// SPDX-License-Identifier: AGPL-3.0-only

//! The read-only NFS share of the retained ISOs: its settings and its job. The privileged part is
//! `iso-share.py`, run by `pxe-tools-nfs.service`.

use crate::{connect, setting};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{fmt, net::Ipv4Addr, path::Path, str::FromStr};

pub(crate) const JOB: &str = "system:apply_iso_share";
pub(crate) const IMPORT: &str = "system:import_shared_iso";
pub(crate) const REMOVE: &str = "system:remove_shared_iso";
pub(crate) const IMAGE_KEY: &str = "iso_share_image_";
pub(crate) const REMOVE_KEY: &str = "iso_share_remove_";
pub(crate) const ENABLED: &str = "iso_share_enabled";
pub(crate) const CLIENTS: &str = "iso_share_clients";
/// Wider than the largest private network, a subnet no longer restricts anything.
const WIDEST_PREFIX: u8 = 8;

/// An address or a subnet allowed to mount the share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Client {
    address: Ipv4Addr,
    prefix: u8,
}

impl FromStr for Client {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        let malformed = || {
            "Indiquez une adresse IPv4 ou un sous-réseau, par exemple 192.0.2.10 ou 192.0.2.0/24."
                .to_owned()
        };
        let (address, prefix) = value.split_once('/').unwrap_or((value, "32"));
        let address: Ipv4Addr = address.parse().map_err(|_| malformed())?;
        let prefix = Some(prefix)
            .filter(|prefix| prefix.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|prefix| prefix.parse::<u8>().ok())
            .filter(|prefix| *prefix <= 32)
            .ok_or_else(malformed)?;
        if prefix < WIDEST_PREFIX {
            return Err("Ce sous-réseau est trop large. Limitez l’accès au réseau des hyperviseurs.".into());
        }
        if matches!(address.octets()[0], 0 | 127 | 224..) {
            return Err("Cette adresse ne peut pas être celle d’un hyperviseur.".into());
        }
        let network = Ipv4Addr::from(u32::from(address) & u32::MAX << (32 - prefix));
        if network != address {
            return Err(format!(
                "Cette adresse n’est pas celle du sous-réseau. Indiquez {network}/{prefix}, ou {address} seule."
            ));
        }
        Ok(Self { address, prefix })
    }
}

impl fmt::Display for Client {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.address)?;
        if self.prefix < 32 {
            write!(formatter, "/{}", self.prefix)?;
        }
        Ok(())
    }
}

pub(crate) fn enabled(db: &Connection) -> rusqlite::Result<bool> {
    Ok(setting(db, ENABLED)? == "on")
}

pub(crate) fn clients(db: &Connection) -> rusqlite::Result<Vec<String>> {
    Ok(serde_json::from_str(&setting(db, CLIENTS)?).unwrap_or_default())
}

/// A job that has not started yet will read the latest settings and images.
pub(crate) fn queue(db: &Connection, message: &str) -> rusqlite::Result<i64> {
    let pending = db
        .query_row(
            "SELECT id FROM init_jobs WHERE job_type=?1 AND status='pending'",
            [JOB],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = pending {
        return Ok(id);
    }
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
        [JOB, message],
    )?;
    Ok(db.last_insert_rowid())
}

/// Follow the images that were just added or removed.
pub(crate) fn refresh(database: &Path) -> rusqlite::Result<()> {
    let db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if enabled(&db)? {
        queue(&db, "Mise à jour des images du partage NFS")?;
    }
    Ok(())
}

/// An interrupted job may have left a share that the settings no longer ask for.
pub(crate) fn resume(database: &Path) -> rusqlite::Result<()> {
    let db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let last: Option<String> = db
        .query_row(
            "SELECT status FROM init_jobs WHERE job_type=?1 ORDER BY id DESC LIMIT 1",
            [JOB],
            |row| row.get(0),
        )
        .optional()?;
    if last.as_deref() == Some("failed") {
        queue(&db, "Reprise de l’application du partage NFS")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_addresses_and_subnets_are_allowed() {
        for (value, kept) in [
            ("192.0.2.10", "192.0.2.10"),
            ("192.0.2.10/32", "192.0.2.10"),
            ("192.0.2.0/24", "192.0.2.0/24"),
            ("10.0.0.0/8", "10.0.0.0/8"),
        ] {
            assert_eq!(value.parse::<Client>().unwrap().to_string(), kept);
        }
        for value in [
            "", "*", "hyperviseur.example", "@groupe", "2001:db8::1", "192.0.2", "192.0.2.0/", "192.0.2.0/33",
            "192.0.2.0/+24", "192.0.2.0/255.255.255.0", "192.0.2.10(rw)", "192.0.2.10 *", "192.0.2.10\n",
            "0.0.0.0/0", "0.0.0.0", "8.0.0.0/7", "127.0.0.1", "224.0.0.1", "255.255.255.255",
        ] {
            assert!(value.parse::<Client>().is_err(), "{value}");
        }
        let message = "192.0.2.10/24".parse::<Client>().unwrap_err();
        assert!(message.contains("192.0.2.0/24"), "{message}");
    }

    #[test]
    fn image_changes_only_matter_to_an_active_share() {
        let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-test-{}.sqlite",
            crate::random_hex::<16>().unwrap()
        ));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("../../../../app/db/schema.sqlite.sql")).unwrap();
        let pending = || -> i64 {
            db.query_row(
                "SELECT COUNT(*) FROM init_jobs WHERE job_type=?1 AND status='pending'",
                [JOB],
                |row| row.get(0),
            )
            .unwrap()
        };
        refresh(&path).unwrap();
        resume(&path).unwrap();
        assert_eq!(pending(), 0);

        db.execute("INSERT INTO settings(key,value) VALUES(?1,'on')", [ENABLED]).unwrap();
        refresh(&path).unwrap();
        refresh(&path).unwrap();
        assert_eq!(pending(), 1);

        // The stop of a share is resumed too.
        db.execute("UPDATE settings SET value='off' WHERE key=?1", [ENABLED]).unwrap();
        db.execute("UPDATE init_jobs SET status='failed'", []).unwrap();
        refresh(&path).unwrap();
        assert_eq!(pending(), 0);
        resume(&path).unwrap();
        assert_eq!(pending(), 1);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
