// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::{
    alpine::{all_ready_at, latest, queue, staged_name, testing::image, version, versions, JOB},
    web::{ACTIVATE_PXE, DEFERRED_NETWORK},
    worker::bootstrap::{APPLY_NETWORK, RESTART_NETWORK},
};
use std::{os::unix::fs::symlink, path::PathBuf};

const SCHEMA: &str = include_str!("../../../../app/db/schema.sqlite.sql");
const OLD: &str = "3.19.7";

struct Bench {
    root: PathBuf,
    db: Connection,
    service: Service,
}

impl Bench {
    /// The current and a previous version, with PXE off.
    fn new() -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-test-{}",
            crate::random_hex::<16>().unwrap()
        ));
        fs::create_dir_all(&root).unwrap();
        let db = Connection::open(root.join("test.sqlite")).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO settings(key,value) VALUES('pxe_enabled','off'),('alpine_boot_menus_version','3.0.0')",
        )
        .unwrap();
        let service = Service {
            root: root.join("http"),
            required: root.join(".alpine-required"),
            config: root.join("pxe.conf"),
        };
        image(&service.root, version(), true);
        image(&service.root, OLD, true);
        Self { root, db, service }
    }

    fn versions(&self) -> PathBuf {
        versions(&self.service.root)
    }

    fn remove(&mut self) -> Result<Outcome, ErrorBox> {
        let versions = self.versions();
        let owner = fs::metadata(&versions).unwrap().uid();
        remove(&mut self.db, 12, &self.service, &versions, owner)
    }

    fn refusal(&mut self) -> &'static str {
        let outcome = self.remove().unwrap();
        assert!(all_ready_at(&self.service.root));
        assert!(self.versions().join(OLD).is_dir());
        match outcome {
            Outcome::Refused(reason) => reason,
            Outcome::Removed(_) => panic!("Alpine was removed"),
        }
    }

    fn job(&self, kind: &str, status: &str) {
        self.db
            .execute(
                "INSERT INTO init_jobs(job_type,status,ended_at) VALUES(?1,?2,CURRENT_TIMESTAMP)",
                [kind, status],
            )
            .unwrap();
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn names(path: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn every_version_goes_and_nothing_else() {
    let mut bench = Bench::new();
    let versions = bench.versions();
    fs::create_dir(versions.join("notes")).unwrap();
    let Outcome::Removed(freed) = bench.remove().unwrap() else {
        panic!("refused");
    };
    assert!(freed > 0);
    assert_eq!(names(&versions), ["notes"]);
    assert!(!all_ready_at(&bench.service.root));
    assert_eq!(crate::setting(&bench.db, "alpine_boot_menus_version").unwrap(), "");
    assert_eq!(bench.remove().unwrap(), Outcome::Removed(0));
}

#[test]
fn alpine_stays_while_the_boot_network_needs_it() {
    let mut bench = Bench::new();
    // An older instance without this setting serves the boot network.
    for change in [
        "UPDATE settings SET value='on' WHERE key='pxe_enabled'",
        "DELETE FROM settings WHERE key='pxe_enabled'",
    ] {
        bench.db.execute(change, []).unwrap();
        assert!(bench.refusal().contains("Désactivez-le"));
    }
    bench
        .db
        .execute("INSERT INTO settings(key,value) VALUES('pxe_enabled','off')", [])
        .unwrap();
    for kind in [APPLY_NETWORK, RESTART_NETWORK, ACTIVATE_PXE, JOB] {
        for status in ["pending", "running"] {
            bench.job(kind, status);
            assert!(bench.refusal().contains("Attendez sa fin"), "{kind} {status}");
            bench.db.execute("DELETE FROM init_jobs", []).unwrap();
        }
    }
    bench
        .db
        .execute("INSERT INTO settings(key,value) VALUES(?1,'{}')", [DEFERRED_NETWORK])
        .unwrap();
    assert!(bench.refusal().contains("attend Alpine"));
    bench.db.execute("DELETE FROM settings WHERE key=?1", [DEFERRED_NETWORK]).unwrap();
    fs::write(&bench.service.config, "port=0\nenable-tftp\n").unwrap();
    assert_eq!(bench.refusal(), STILL_SERVING);
    fs::write(&bench.service.config, "port=0\nno-dhcp-interface=*\n").unwrap();
    assert!(matches!(bench.remove().unwrap(), Outcome::Removed(_)));
}

#[test]
fn an_interrupted_removal_ends_even_after_pxe_came_back() {
    let mut bench = Bench::new();
    let versions = bench.versions();
    fs::rename(versions.join(OLD), versions.join(staged_name(OLD, 9))).unwrap();
    fs::rename(versions.join(version()), versions.join(staged_name(version(), 12))).unwrap();
    assert!(!all_ready_at(&bench.service.root));
    image(&bench.service.root, version(), true);
    bench.db.execute("UPDATE settings SET value='on' WHERE key='pxe_enabled'", []).unwrap();
    assert!(matches!(bench.remove().unwrap(), Outcome::Refused(_)));
    assert_eq!(names(&versions), [version()]);
    assert!(all_ready_at(&bench.service.root));
}

#[test]
fn links_are_neither_followed_nor_replaced() {
    let mut bench = Bench::new();
    let versions = bench.versions();
    let outside = bench.root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("kept"), "kept").unwrap();

    // A link inside a version goes with it; what it names stays.
    symlink(&outside, versions.join(OLD).join("link")).unwrap();
    assert!(matches!(bench.remove().unwrap(), Outcome::Removed(_)));
    assert_eq!(names(&outside), ["kept"]);

    // A link in place of a version stops everything before any change.
    image(&bench.service.root, version(), true);
    for name in [OLD.to_owned(), staged_name(OLD, 3)] {
        symlink(&outside, versions.join(&name)).unwrap();
        assert!(bench.remove().is_err(), "{name}");
        assert_eq!(names(&outside), ["kept"]);
        assert!(all_ready_at(&bench.service.root));
        fs::remove_file(versions.join(&name)).unwrap();
    }
}

#[test]
fn a_directory_another_account_could_write_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mut bench = Bench::new();
    let versions = bench.versions();
    fs::set_permissions(versions.join(OLD), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(bench.remove().is_err());
    let other = fs::metadata(&versions).unwrap().uid() + 1;
    assert!(remove(&mut bench.db, 12, &bench.service, &versions, other).is_err());
    assert!(all_ready_at(&bench.service.root));
}

#[test]
fn only_the_worker_reaches_the_served_files() {
    let bench = Bench::new();
    bench
        .db
        .execute("INSERT INTO init_jobs(id,job_type,status) VALUES(12,?1,'pending')", [REMOVE])
        .unwrap();
    run(&bench.root.join("test.sqlite"), 12, &bench.service).unwrap();
    let job = latest(&bench.db).unwrap().unwrap();
    assert_eq!((job.id, job.status.as_str()), (12, "failed"));
    assert!(job.message.unwrap().contains("Relancez-le"));
    assert!(all_ready_at(&bench.service.root));
}

#[test]
fn turning_pxe_back_on_prepares_alpine_again_after_a_removal() {
    let bench = Bench::new();
    let queued = |status: &str| {
        queue(&bench.db, false).unwrap();
        let job = latest(&bench.db).unwrap().unwrap();
        assert_eq!((job.removal, job.status.as_str()), (false, status));
    };
    bench.job(JOB, "failed");
    queued("failed");
    bench.job(REMOVE, "success");
    queued("pending");
}
