// SPDX-License-Identifier: AGPL-3.0-only

use crate::{catalog::xcp_ng, connect, iso_storage};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::{
    env,
    error::Error,
    fs, io,
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

type ErrorBox = Box<dyn Error + Send + Sync>;

pub(crate) fn run(database: &Path, id: i64, scripts: &Path) -> Result<(), ErrorBox> {
    if !database.is_absolute() || !scripts.is_absolute() || id <= 0 {
        return Err("Expected a positive image ID and absolute worker paths".into());
    }
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let image = tx
        .query_row(
            "SELECT distro, COALESCE(version_full,version), arch, COALESCE(extract_method,'direct')
         FROM os_images WHERE id=?1 AND enabled=1 AND status='pending'",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((distro, version, arch, method)) = image else {
        return Ok(());
    };
    if distro == xcp_ng::FAMILY {
        if version != xcp_ng::VERSION || arch != "amd64" || method != "iso_extract" {
            fail(
                &tx,
                id,
                "pending",
                "XCP-ng est disponible en version 8.3 sur amd64.",
            )?;
            tx.commit()?;
            return Ok(());
        }
        tx.execute(
            "UPDATE os_images SET iso_url=?2, kernel_url=NULL, initrd_url=NULL, firmware_url=NULL WHERE id=?1",
            params![id, xcp_ng::ISO],
        )?;
    }
    let mut leap_sha512 = None;
    if distro == "opensuse" {
        let Some((url, sha512)) =
            crate::catalog::suse::leap(&version, &arch).filter(|_| method == "iso_extract")
        else {
            fail(
                &tx,
                id,
                "pending",
                "Version ou architecture openSUSE Leap indisponible",
            )?;
            tx.commit()?;
            return Ok(());
        };
        tx.execute(
            "UPDATE os_images SET iso_url=?2, kernel_url=NULL, initrd_url=NULL, firmware_url=NULL WHERE id=?1",
            params![id, url],
        )?;
        leap_sha512 = Some(sha512);
    }
    let oracle = if distro == "oracle" {
        let Some(media) =
            crate::catalog::oracle::media(&version, &arch).filter(|_| method == "iso_extract")
        else {
            fail(
                &tx,
                id,
                "pending",
                "Version ou architecture Oracle Linux indisponible",
            )?;
            tx.commit()?;
            return Ok(());
        };
        tx.execute(
            "UPDATE os_images SET iso_url=?2, kernel_url=NULL, initrd_url=NULL, firmware_url=NULL WHERE id=?1",
            params![id, media.dvd],
        )?;
        Some(media)
    } else {
        None
    };
    if oracle.is_none() && crate::catalog::rpm_label(&distro).is_some() {
        let Some(repo) =
            crate::catalog::rpm_repository(&distro, &version, &arch).filter(|_| method == "direct")
        else {
            fail(
                &tx,
                id,
                "pending",
                "Version ou architecture RPM indisponible",
            )?;
            tx.commit()?;
            return Ok(());
        };
        tx.execute(
            "UPDATE os_images SET kernel_url=?2, initrd_url=?3, firmware_url=NULL WHERE id=?1",
            params![
                id,
                format!("{repo}/images/pxeboot/vmlinuz"),
                format!("{repo}/images/pxeboot/initrd.img")
            ],
        )?;
    }
    let label = format!("{distro} {version} {arch}");
    let extracts_iso = method.eq_ignore_ascii_case("iso_extract");
    let name = if extracts_iso {
        "bootstrap-download-image-iso.sh"
    } else {
        "bootstrap-download-image.sh"
    };
    let script = scripts.join(name);
    if !script.is_file() {
        fail(
            &tx,
            id,
            "pending",
            &format!("Script introuvable : {}", script.display()),
        )?;
        tx.commit()?;
        return Ok(());
    }
    let configured = if extracts_iso {
        iso_storage::configured(&tx)?
    } else {
        String::new()
    };
    let storage = match iso_storage::validate(&configured) {
        Ok(storage) => storage,
        Err(_) => {
            fail(
                &tx,
                id,
                "pending",
                "Le répertoire de stockage des ISO est indisponible.",
            )?;
            tx.commit()?;
            return Ok(());
        }
    };
    tx.execute(
        "UPDATE os_images SET status='downloading', message=?2, progress_percent=0,
             error_msg=NULL, updated_at=CURRENT_TIMESTAMP WHERE id=?1",
        params![id, format!("{label} · initialisation…")],
    )?;
    tx.commit()?;

    let staging = stage_name(database, id);
    clear_staging(&staging, &configured);
    // The download helpers publish a verified image and its database metadata
    // together. Their output goes to the service log.
    println!("[worker:image:{id}] {label} · téléchargement");
    let mut command = Command::new("/bin/bash");
    command
        .arg(&script)
        .env("IMAGE_ID", id.to_string())
        .env("IMAGE_STAGE_NAME", &staging)
        .env("IMAGE_STAGE_ROOT", staging_root())
        .env_remove(iso_storage::ENV)
        .process_group(0);
    if let Some(storage) = storage {
        command.env(iso_storage::ENV, storage);
    }
    if let Some(media) = oracle {
        command
            .env("ORACLE_BOOT_URL", media.boot)
            .env("ORACLE_CHECKSUM_URL", media.checksums);
    }
    command.env_remove("OPENSUSE_ISO_SHA512");
    if let Some(sha512) = leap_sha512 {
        command.env("OPENSUSE_ISO_SHA512", sha512);
    }
    command.env_remove("XCP_NG_ISO_SHA256");
    if distro == xcp_ng::FAMILY {
        command.env("XCP_NG_ISO_SHA256", xcp_ng::SHA256);
    }
    let result = command.spawn().and_then(|mut child| loop {
        // Le groupe contient aussi les sondes et les processus de transfert.
        if matches!(stop_requested(&db, id), Ok(true))
            && unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) } == 0
        {
            break child.wait();
        }
        if let Some(status) = child.try_wait()? {
            break Ok(status);
        }
        thread::sleep(Duration::from_millis(250));
    });
    let error = match result {
        Ok(status) if status.success() => {
            // A successful helper must have published the new database state.
            // Preserve a verified old image when the helper leaves one in place.
            let published = db.execute(
                "UPDATE os_images SET updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status='downloaded'",
                [id],
            )?;
            if published == 1 {
                println!("[worker:image:{id}] {label} → downloaded");
                return Ok(());
            }
            "Le script n’a pas publié l’image.".to_owned()
        }
        Ok(status) => format!(
            "Le script de téléchargement a échoué ({}).",
            status
                .code()
                .map_or_else(|| status.to_string(), |code| code.to_string())
        ),
        Err(error) => format!("Échec lancement : {error}"),
    };
    if db.execute(
        "UPDATE os_images SET status='failed', error_msg=?2, updated_at=CURRENT_TIMESTAMP
         WHERE id=?1 AND status IN ('downloading','finalizing')",
        params![id, error],
    )? == 1
    {
        println!("[worker:image:{id}] {label} → failed ({error})");
    } else if stop_requested(&db, id)? {
        clear_staging(&staging, &configured);
        complete_cancellation(&db, id)?;
    }
    Ok(())
}

fn stage_name(database: &Path, id: i64) -> String {
    let database = URL_SAFE_NO_PAD.encode(Sha256::digest(database.as_os_str().as_encoded_bytes()));
    format!("pxe-image.{database}.{id}")
}

fn staging_root() -> PathBuf {
    if cfg!(test) {
        env::temp_dir()
    } else {
        PathBuf::from("/var/tmp")
    }
}

fn clear_staging(name: &str, configured: &str) {
    let remove = |stage: PathBuf| {
        fs::symlink_metadata(&stage).and_then(|metadata| {
            if metadata.is_dir()
                && metadata.uid() == unsafe { libc::geteuid() }
                && metadata.mode() & 0o777 == 0o700
            {
                fs::remove_dir_all(&stage)
            } else {
                Err(io::Error::other("Dossier temporaire non reconnu"))
            }
        })
    };
    let local = remove(staging_root().join(name));
    let iso = if configured.is_empty() {
        Ok(())
    } else {
        let value = configured.to_owned();
        let name = name.to_owned();
        iso_storage::on_volume(Path::new(configured), move || {
            let Some(storage) = iso_storage::validate(&value)? else {
                return Ok(None);
            };
            let stage = storage.join(name);
            Ok(stage.try_exists()?.then_some(stage))
        })
        .and_then(|stage| stage.map_or(Ok(()), remove))
    };
    for removed in [local, iso] {
        if let Err(error) = removed {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("[worker:image] Nettoyage des fichiers partiels impossible : {error}");
            }
        }
    }
}

fn stop_requested(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM os_images WHERE id=?1
                           AND status NOT IN ('pending','cancelling','cancelled'))",
        [id],
        |row| row.get(0),
    )
}

fn complete_cancellation(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE os_images SET status=CASE WHEN downloaded_at IS NULL THEN 'cancelled' ELSE 'downloaded' END,
         message=NULL, error_msg=NULL, updated_at=CURRENT_TIMESTAMP,
         progress_percent=CASE WHEN downloaded_at IS NULL THEN 0 ELSE 100 END
         WHERE id=?1 AND status='cancelling'",
        [id],
    )?;
    Ok(())
}

pub(super) fn recover(db: &Connection, database: &Path) -> rusqlite::Result<usize> {
    let mut statement = db.prepare(
        "SELECT id, status, COALESCE(extract_method,'direct') FROM os_images
         WHERE status IN ('downloading','finalizing','cancelling')",
    )?;
    let images = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, status, method) in images {
        let configured = if method == "iso_extract" {
            iso_storage::configured(db)?
        } else {
            String::new()
        };
        clear_staging(&stage_name(database, id), &configured);
        if status == "cancelling" {
            complete_cancellation(db, id)?;
        }
    }
    db.execute(
        "UPDATE os_images SET status='pending', updated_at=CURRENT_TIMESTAMP,
         error_msg=COALESCE(error_msg,'') || ' [reaper: worker redémarré]'
         WHERE status IN ('downloading','finalizing')",
        [],
    )
}

fn fail(db: &Connection, id: i64, expected: &str, error: &str) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE os_images SET status='failed', error_msg=?3, updated_at=CURRENT_TIMESTAMP
                WHERE id=?1 AND status=?2",
        params![id, expected, error],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::DirBuilderExt, time::Instant};

    #[test]
    fn cancellation_stops_the_transfer_and_restarts_the_queue_without_touching_ready_files() {
        let temporary = env::temp_dir().canonicalize().unwrap();
        let root = temporary.join(format!(
            "pxe-download-test-{}",
            crate::random_hex::<16>().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let database = root.join("images.sqlite");
        let db = connect(
            &database,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO os_images(id,distro,version,enabled,status,downloaded_at)
             VALUES(1,'ubuntu','1',1,'pending','2026-01-01'),
                   (2,'ubuntu','2',1,'cancelling',NULL),
                   (3,'ubuntu','3',1,'pending',NULL);",
        )
        .unwrap();
        let published = root.join("linux");
        fs::write(&published, b"verified").unwrap();
        let stage = temporary.join(stage_name(&database, 1));
        let interrupted = temporary.join(stage_name(&database, 2));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&interrupted)
            .unwrap();
        fs::write(interrupted.join(".tmp.iso"), b"partial").unwrap();
        fs::write(root.join("bootstrap-download-image.sh"), format!(
            "set -e\nstage='{}'\nmkdir -m 700 \"$stage\"\n(sleep 1; touch '{}') &\nprintf partial > \"$stage/linux.tmp\"\nwait\n",
            stage.display(), root.join("child-survived").display(),
        )).unwrap();

        thread::scope(|scope| {
            let worker = scope.spawn(|| run(&database, 1, &root).unwrap());
            let deadline = Instant::now() + Duration::from_secs(3);
            while !stage.join("linux.tmp").exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            assert!(stage.join("linux.tmp").is_file());
            assert_eq!(
                db.execute(
                    "UPDATE os_images SET status='cancelling' WHERE id=1 AND status='downloading'",
                    []
                )
                .unwrap(),
                1
            );
            worker.join().unwrap();
            assert!(Instant::now() < deadline);
        });
        thread::sleep(Duration::from_secs(1));
        assert!(!root.join("child-survived").exists());
        assert!(!stage.exists());
        assert_eq!(fs::read(&published).unwrap(), b"verified");
        super::super::recover(&database).unwrap();
        assert!(!interrupted.exists());
        let status = |id| {
            db.query_row("SELECT status FROM os_images WHERE id=?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
        };
        assert_eq!(status(1), "downloaded");
        assert_eq!(status(2), "cancelled");
        assert_eq!(status(3), "pending");
        fs::remove_dir_all(&root).unwrap();
    }
}
