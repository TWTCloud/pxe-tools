// SPDX-License-Identifier: AGPL-3.0-only

use crate::{configured_database, connect, setting};
use rusqlite::{Connection, OpenFlags};
use std::{io, path::PathBuf, thread, time::Duration};

const KEY: &str = "worker_seen_at";
const PERIOD: Duration = Duration::from_secs(30);
// Several missed beats, so a busy database does not look like a stopped worker.
const SILENT_AFTER: i64 = 150;

// A separate thread, because a download or a playbook can hold the main loop for an hour.
pub(super) fn watch(config: PathBuf, database: PathBuf) -> io::Result<()> {
    thread::Builder::new()
        .name("worker-pulse".into())
        .spawn(move || loop {
            // The main loop pauses when the configured database changes, and so does the pulse.
            if configured_database(&config).as_ref() == Some(&database) {
                let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
                if let Err(error) = connect(&database, flags).and_then(|db| beat(&db, crate::now()))
                {
                    eprintln!("[worker] Signe de vie : {error}");
                }
            }
            thread::sleep(PERIOD);
        })?;
    Ok(())
}

fn beat(db: &Connection, now: i64) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [KEY, &now.to_string()],
    )?;
    crate::applications::expire(db, now)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Health {
    Active,
    Silent(i64),
    Unknown,
}

pub(crate) fn health(db: &Connection, now: i64) -> rusqlite::Result<Health> {
    Ok(match setting(db, KEY)?.parse() {
        Ok(seen) if now - seen <= SILENT_AFTER => Health::Active,
        Ok(seen) => Health::Silent(seen),
        Err(_) => Health::Unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worker_is_silent_after_several_missed_beats() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        assert_eq!(health(&db, 1_000).unwrap(), Health::Unknown);

        beat(&db, 1_000).unwrap();
        beat(&db, 1_030).unwrap();
        assert_eq!(health(&db, 1_090).unwrap(), Health::Active);
        assert_eq!(health(&db, 1_300).unwrap(), Health::Silent(1_030));
    }

    #[test]
    fn the_worker_thread_signals_the_configured_database_only() {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-pulse-{}",
            crate::random_hex::<16>().unwrap()
        ));
        std::fs::create_dir(&root).unwrap();
        let [used, other] = ["used.sqlite", "other.sqlite"].map(|name| {
            let path = root.join(name);
            Connection::open(&path)
                .unwrap()
                .execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
                .unwrap();
            path
        });
        let config = root.join("db.conf");
        let content = serde_json::json!({"driver": "sqlite", "path": used});
        std::fs::write(&config, content.to_string()).unwrap();
        let seen = |path| health(&Connection::open(path).unwrap(), crate::now()).unwrap();

        watch(config.clone(), other.clone()).unwrap();
        watch(config, used.clone()).unwrap();
        let start = std::time::Instant::now();
        while seen(&used) != Health::Active && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(20));
        }

        assert_eq!(seen(&used), Health::Active);
        assert_eq!(seen(&other), Health::Unknown);
        std::fs::remove_dir_all(root).unwrap();
    }
}
