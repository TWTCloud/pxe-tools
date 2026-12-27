// SPDX-License-Identifier: LGPL-3.0-only

use super::{admin, jobs::json_reply, plain, single, Reply, Site};
use crate::{configured_database, connect, media};
use http_body_util::BodyExt;
use hyper::{body::Incoming, http::request::Parts, StatusCode};
use rusqlite::OpenFlags;
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::IpAddr,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, sync::Semaphore, task, time::timeout};

pub(super) const ROUTE: &str = "/api/media/upload";
pub(super) const MAX_DURATION: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_SIZE: u64 = 64 * 1024 * 1024 * 1024;
static UPLOAD: Semaphore = Semaphore::const_new(1);

struct Staged(PathBuf, bool);

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.1 {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn unavailable() -> Reply {
    plain(StatusCode::SERVICE_UNAVAILABLE, "Impossible de stocker ou de préparer le fichier sur le serveur. Vérifiez l’espace disponible.\n")
}

pub(super) async fn receive(
    site: &Site,
    parts: &Parts,
    peer: IpAddr,
    mut body: Incoming,
    active: &AtomicBool,
) -> Reply {
    let authorize = || {
        site.admin
            .serve(parts, peer, &site.database, admin::Action::MediaUpload)
    };
    let gate = authorize().await;
    if gate.status() != StatusCode::NO_CONTENT {
        return gate;
    }
    let length =
        single(&parts.headers, "content-length").and_then(|value| value.parse::<u64>().ok());
    let Some(length) = length.filter(|length| (1..=MAX_SIZE).contains(length)) else {
        return plain(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Choisissez un fichier de 1 octet à 64 Gio.\n",
        );
    };
    if single(&parts.headers, "content-type") != Some("application/octet-stream") {
        return plain(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Le corps de la requête doit contenir le fichier.\n",
        );
    }
    let mut kind = None;
    let mut profile = None;
    let mut expected = None;
    for (field, value) in form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes()) {
        let slot = match field.as_ref() {
            "kind" => &mut kind,
            "profile" => &mut profile,
            "sha256" => &mut expected,
            _ => return plain(StatusCode::BAD_REQUEST, "Paramètre de média invalide\n"),
        };
        if slot.replace(value.into_owned()).is_some() {
            return plain(StatusCode::BAD_REQUEST, "Paramètre de média en double\n");
        }
    }
    let kind = kind.unwrap_or_default();
    let profile = profile.unwrap_or_default();
    let expected = expected
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase());
    if !media::windows_kind(&kind)
        || (if kind == "winpe" {
            !media::profile_id(&profile)
        } else {
            !profile.is_empty()
        })
        || expected.as_ref().is_some_and(|value| !media::digest(value))
    {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Type de média, édition ou empreinte invalide\n",
        );
    }
    let Ok(_permit) = UPLOAD.try_acquire() else {
        return plain(
            StatusCode::CONFLICT,
            "Un envoi de fichier est déjà en cours.\n",
        );
    };
    let Some(database) = configured_database(&site.database) else {
        return unavailable();
    };
    let Ok(source) = crate::random_hex::<16>().map(|suffix| format!("upload-{suffix}")) else {
        return unavailable();
    };
    let directory = media::upload_dir(&database);
    if let Err(error) = tokio::fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .await
    {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return unavailable();
        }
    }
    let Ok(info) = tokio::fs::symlink_metadata(&directory).await else {
        return unavailable();
    };
    if !info.is_dir() || info.uid() != unsafe { libc::geteuid() } || info.mode() & 0o777 != 0o700 {
        return unavailable();
    }
    let filename = directory.join(&source);
    let Ok(mut output) = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&filename)
        .await
    else {
        return unavailable();
    };
    let staged = Staged(filename, false);
    active.store(true, Ordering::Relaxed);
    let mut seen = 0u64;
    let mut digest = Sha256::new();
    loop {
        let frame = match timeout(Duration::from_secs(60), body.frame()).await {
            Ok(Some(Ok(frame))) => frame,
            Ok(None) => break,
            _ => {
                return plain(
                    StatusCode::REQUEST_TIMEOUT,
                    "Envoi interrompu. Recommencez le transfert.\n",
                )
            }
        };
        if let Ok(data) = frame.into_data() {
            seen += data.len() as u64;
            if seen > length {
                return plain(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Taille du fichier invalide\n",
                );
            }
            if output.write_all(&data).await.is_err() {
                return unavailable();
            }
            digest.update(&data);
        }
    }
    if seen != length || output.sync_all().await.is_err() {
        return unavailable();
    }
    drop(output);
    let sha256: String = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if expected.is_some_and(|value| value != sha256) {
        return plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "L’empreinte SHA-256 du fichier n’est pas celle attendue.\n",
        );
    }
    let gate = authorize().await;
    if gate.status() != StatusCode::NO_CONTENT {
        return gate;
    }
    if configured_database(&site.database).as_ref() != Some(&database) {
        return unavailable();
    }
    match task::spawn_blocking(move || {
        commit(
            &database,
            staged,
            media::Import {
                kind,
                source,
                sha256,
                profile,
                remote: false,
                redhat_token: None,
                uploaded: true,
                proxmox_version: None,
                confirmed: false,
            },
        )
    })
    .await
    {
        Ok(Ok(id)) => json_reply(
            StatusCode::CREATED,
            serde_json::json!({"job": format!("/jobs/{id}")}),
        )
        .unwrap_or_else(|_| unavailable()),
        _ => unavailable(),
    }
}

fn commit(
    database: &Path,
    mut staged: Staged,
    request: media::Import,
) -> Result<i64, super::ErrorBox> {
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let id = media::enqueue(&mut db, request)?;
    staged.1 = true;
    Ok(id)
}
