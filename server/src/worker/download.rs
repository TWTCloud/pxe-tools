// SPDX-License-Identifier: AGPL-3.0-only

use crate::{catalog::xcp_ng, connect, iso_storage};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{error::Error, path::Path, process::Command};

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

    // The download helpers publish a verified image and its database metadata
    // together. Their output goes to the service log.
    println!("[worker:image:{id}] {label} · téléchargement");
    let mut command = Command::new("/bin/bash");
    command
        .arg(&script)
        .env("IMAGE_ID", id.to_string())
        .env_remove(iso_storage::ENV);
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
    let result = command.status();
    let exit = match result {
        Ok(status) if status.success() => {
            // A successful helper must have published the new database state.
            // Preserve a verified old image when the helper leaves one in place.
            let published = db.execute(
                "UPDATE os_images SET updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status='downloaded'",
                [id],
            )?;
            if published == 1 {
                println!("[worker:image:{id}] {label} → downloaded");
            } else {
                let error = "Le script n’a pas publié l’image";
                if fail(&db, id, "downloading", error)? == 1 {
                    println!("[worker:image:{id}] {label} → failed ({error})");
                }
            }
            return Ok(());
        }
        Ok(status) => format!(
            "Script exit code {}",
            status
                .code()
                .map_or_else(|| status.to_string(), |code| code.to_string())
        ),
        Err(error) => format!("Échec lancement : {error}"),
    };
    fail(&db, id, "downloading", &exit)?;
    println!("[worker:image:{id}] {label} → failed ({exit})");
    Ok(())
}

fn fail(db: &Connection, id: i64, expected: &str, error: &str) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE os_images SET status='failed', error_msg=?3, updated_at=CURRENT_TIMESTAMP
                WHERE id=?1 AND status=?2",
        params![id, expected, error],
    )
}
