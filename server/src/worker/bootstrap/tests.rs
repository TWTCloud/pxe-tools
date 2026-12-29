// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::alpine::{testing::image, Service};
use std::fs;

const SCHEMA: &str = include_str!("../../../../app/db/schema.sqlite.sql");
const RESTART: &str = "bootstrap:restart_dnsmasq";

struct Bench {
    root: std::path::PathBuf,
    alpine: Service,
}

impl Bench {
    fn new(enabled: &str) -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-test-{}",
            crate::random_hex::<16>().unwrap()
        ));
        fs::create_dir_all(root.join("http")).unwrap();
        let alpine = Service {
            root: root.join("http"),
            required: root.join(".alpine-required"),
            config: root.join("pxe.conf"),
        };
        let bench = Self { root, alpine };
        for script in ["bootstrap-apply-network.sh", "bootstrap-restart-dnsmasq.sh"] {
            fs::write(bench.root.join(script), "exit 0\n").unwrap();
        }
        fs::write(bench.root.join("bootstrap-prepare-alpine.sh"), "exit 0\n").unwrap();
        let db = bench.db();
        db.execute_batch(SCHEMA).unwrap();
        db.execute(
            "INSERT INTO settings(key,value) VALUES('pxe_enabled',?1)",
            [enabled],
        )
        .unwrap();
        bench
    }

    /// The boot network scripts find no verified image.
    fn refuse(&self) {
        let script = format!(": > '{}'\nexit 1\n", self.alpine.required.display());
        for name in ["bootstrap-apply-network.sh", "bootstrap-restart-dnsmasq.sh"] {
            fs::write(self.root.join(name), &script).unwrap();
        }
    }

    fn db(&self) -> Connection {
        Connection::open(self.root.join("test.sqlite")).unwrap()
    }

    fn run(&self, kind: &str) -> (String, String) {
        let db = self.db();
        db.execute(
            "INSERT INTO init_jobs(job_type,status) VALUES(?1,'pending')",
            [kind],
        )
        .unwrap();
        let id = db.last_insert_rowid();
        execute(&self.root.join("test.sqlite"), id, &self.root, &self.alpine).unwrap();
        db.query_row(
            "SELECT status,COALESCE(message,'') FROM init_jobs WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    fn pending(&self) -> Vec<String> {
        let db = self.db();
        let mut jobs = db
            .prepare("SELECT job_type FROM init_jobs WHERE status='pending' ORDER BY id")
            .unwrap();
        let rows = jobs.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_refused_activation_says_to_download_alpine() {
    for kind in [APPLY_NETWORK, RESTART] {
        let bench = Bench::new("on");
        bench.refuse();
        let (status, message) = bench.run(kind);
        assert_eq!(status, "failed");
        assert!(
            message.contains("Alpine") && message.contains("Images PXE"),
            "{message}"
        );
    }
}

#[test]
fn another_failure_does_not_blame_alpine() {
    let bench = Bench::new("on");
    fs::write(bench.root.join("bootstrap-apply-network.sh"), "exit 1\n").unwrap();
    let (status, message) = bench.run(APPLY_NETWORK);
    assert_eq!(
        (status.as_str(), message.contains("Alpine")),
        ("failed", false)
    );
}

#[test]
fn a_refused_activation_resumes_once_alpine_is_ready() {
    let bench = Bench::new("on");
    bench.refuse();
    bench.run(APPLY_NETWORK);
    assert!(bench.alpine.needed());
    assert!(bench.pending().is_empty());

    image(&bench.alpine.root, crate::alpine::version(), true);
    assert_eq!(bench.run(crate::alpine::JOB).0, "success");
    assert_eq!(bench.pending(), [APPLY_NETWORK]);
    assert!(!bench.alpine.needed());
}

#[test]
fn preparation_alone_never_starts_or_restarts_the_boot_network() {
    for (enabled, waiting, expected) in [
        ("on", false, &["bootstrap:render_templates"][..]),
        ("off", true, &[]),
    ] {
        let bench = Bench::new(enabled);
        if waiting {
            fs::write(&bench.alpine.required, "").unwrap();
        }
        image(&bench.alpine.root, crate::alpine::version(), true);
        bench.run(crate::alpine::JOB);
        assert_eq!(bench.pending(), expected, "pxe_enabled={enabled}");
    }
}

#[test]
fn a_console_only_preparation_reports_its_progress_and_why_it_failed() {
    let bench = Bench::new("off");
    let script = |lines: &str| {
        fs::write(bench.root.join("bootstrap-prepare-alpine.sh"), lines).unwrap();
        bench.run(crate::alpine::JOB)
    };
    let (status, message) = script(
        "echo 'progress:42:Téléchargement'\necho 'Échec de la préparation d’Alpine · Le réseau a coupé.'\nexit 1\n",
    );
    assert_eq!((status.as_str(), message.as_str()), ("failed", "Le réseau a coupé."));
    // Without a reason, the last step must not pass for one.
    let (_, message) = script("echo 'progress:42:Téléchargement'\nkill -9 $$\n");
    assert!(message.contains("interrompue"), "{message}");
    let (status, message) = script("echo 'progress:100:Alpine est prête.'\n");
    assert_eq!((status.as_str(), message.as_str()), ("success", "Alpine est prête."));
    assert!(bench.pending().is_empty());
    let log: String = bench
        .db()
        .query_row("SELECT log FROM init_jobs ORDER BY id LIMIT 1", [], |row| row.get(0))
        .unwrap();
    assert!(!log.contains("progress:") && log.contains("Le réseau a coupé."), "{log}");
}

#[test]
fn only_a_progress_line_moves_the_job_forward() {
    assert_eq!(progress("progress:42:À mi-chemin : 3 Mo\n".as_bytes()), Some((42, "À mi-chemin : 3 Mo")));
    for line in ["progress:101:x\n", "progress:42\n", "progress:-1:x\n", "note progress:42:x\n"] {
        assert_eq!(progress(line.as_bytes()), None, "{line}");
    }
}

#[test]
fn an_interrupted_preparation_or_removal_resumes_with_the_worker() {
    let bench = Bench::new("off");
    for kind in [crate::alpine::JOB, crate::alpine::REMOVE] {
        bench
            .db()
            .execute("INSERT INTO init_jobs(job_type,status) VALUES(?1,'running')", [kind])
            .unwrap();
    }
    crate::worker::recover(&bench.root.join("test.sqlite")).unwrap();
    assert_eq!(bench.pending(), [crate::alpine::JOB, crate::alpine::REMOVE]);
}

#[test]
fn a_renewed_key_queues_alpine_to_be_signed_again() {
    for downloaded in [true, false] {
        let bench = Bench::new("on");
        fs::write(bench.root.join("bootstrap-generate-mok.sh"), "exit 0\n").unwrap();
        if downloaded {
            image(&bench.alpine.root, crate::alpine::version(), true);
        }
        fs::write(bench.alpine.root.join("MOK.der"), "certificat-renouvele").unwrap();
        assert_eq!(bench.run("bootstrap:regen_mok").0, "success");
        let expected: &[&str] = if downloaded { &[crate::alpine::JOB] } else { &[] };
        assert_eq!(bench.pending(), expected);
    }
}
