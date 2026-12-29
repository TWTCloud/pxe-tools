// SPDX-License-Identifier: AGPL-3.0-only

//! Les systèmes du serveur et le catalogue pour la nouvelle console. Les refus de suppression, de
//! téléchargement et d’import sont ceux des pages HTML.

#[cfg(test)]
mod tests;

use super::{
    activity::utc,
    device_actions::{read, Nothing},
    devices::device_id,
    error, method_not_allowed, not_found,
};
use crate::{
    catalog::proxmox::{self, Product},
    connect, deployment_model,
    images::{self, BlockReason, Change, Changed},
    imported_media::{self, MediaKey},
    media, setting,
    web::{
        access::{Account, Permission},
        images as pages,
        jobs::json_reply,
        media_library::{self, Item},
        ui::components::{CatalogSeries, CatalogState},
        ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

const CHOICES: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Enabled {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Confirmed {
    confirmed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Selection {
    images: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Automatic {
    enabled: bool,
    interval_hours: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Media {
    kind: String,
    source: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    profile: String,
    #[serde(default)]
    confirmed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct RedHat {
    images: Vec<String>,
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Evaluation {
    versions: Vec<String>,
    language: String,
}

pub(in crate::web) enum Route {
    List,
    Usages(i64),
    Enable(i64, Option<Enabled>),
    Download(i64, Option<Nothing>),
    CancelDownload(i64, Option<Confirmed>),
    Delete(i64),
    Catalog,
    Select(Option<Selection>),
    Refresh(Option<Nothing>),
    Automatic(Option<Automatic>),
    Media(Option<Media>),
    Offers,
    RedHat(Option<RedHat>),
    Evaluation(Option<Evaluation>),
    MediaUsages(MediaKey),
    RemoveMedia(MediaKey),
}

impl Route {
    /// `None` : l’adresse n’est pas celle d’un système.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let image = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let (expected, route) = match segments[..] {
            ["systems"] => (Method::GET, Self::List),
            ["systems", id, "usages"] => (Method::GET, Self::Usages(image(id)?)),
            ["systems", id, "download"] => (Method::POST, Self::Download(image(id)?, read(body))),
            ["systems", id, "download", "cancel"] => {
                (Method::POST, Self::CancelDownload(image(id)?, read(body)))
            }
            ["systems", id] if *method == Method::DELETE => {
                (Method::DELETE, Self::Delete(image(id)?))
            }
            ["systems", id] => (Method::PUT, Self::Enable(image(id)?, read(body))),
            ["catalog"] => (Method::GET, Self::Catalog),
            ["catalog", "selection"] => (Method::POST, Self::Select(read(body))),
            ["catalog", "refresh"] => (Method::POST, Self::Refresh(read(body))),
            ["catalog", "auto"] => (Method::PUT, Self::Automatic(read(body))),
            ["media"] => (Method::POST, Self::Media(read(body))),
            ["media", "offers"] => (Method::GET, Self::Offers),
            ["media", "rhel"] => (Method::POST, Self::RedHat(read(body))),
            ["media", "windows-evaluation"] => (Method::POST, Self::Evaluation(read(body))),
            ["media", ref key @ .., "usages"] => {
                (Method::GET, Self::MediaUsages(media_key(key).ok_or_else(not_found)?))
            }
            ["media", ref key @ ..] => {
                (Method::DELETE, Self::RemoveMedia(media_key(key).ok_or_else(not_found)?))
            }
            _ => return Ok(None),
        };
        if *method == expected || (expected == Method::GET && readable) {
            Ok(Some(route))
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::List | Self::Usages(_) | Self::MediaUsages(_) | Self::Catalog => Permission::ImagesRead,
            _ => Permission::ImagesEdit,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        proxmox_profile: Option<&str>,
        root: &Path,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::List => list(db, account, root),
            Self::Usages(id) => usages(db, account, *id),
            Self::MediaUsages(key) => media_usages(db, account, root, key),
            Self::RemoveMedia(key) => remove_media(path, account, root, key),
            Self::Catalog => catalog(db, proxmox_profile),
            Self::Enable(id, Some(body)) => change(path, *id, Change::Enable(Some(body.enabled))),
            Self::Download(id, Some(_)) => change(path, *id, Change::Download),
            Self::CancelDownload(id, Some(body)) if body.confirmed => cancel_download(path, *id),
            Self::CancelDownload(_, _) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "confirmation_required",
                "Confirmez l’annulation du téléchargement.",
                Some("confirmed"),
            )),
            Self::Delete(id) => change(path, *id, Change::Delete),
            Self::Refresh(Some(_)) => write(path, |db| {
                pages::refresh_catalog(db)?;
                Ok(accepted())
            }),
            Self::Automatic(Some(body)) => write(path, |db| automatic(db, body)),
            Self::Select(Some(body)) => select(path, &body.images, proxmox_profile),
            Self::Media(Some(body)) => import(path, body),
            Self::Offers => offers(db),
            Self::RedHat(Some(body)) => Ok(downloading(
                pages::download_redhat(path, &body.images, &body.token)?,
            )),
            Self::Evaluation(Some(body)) => Ok(downloading(
                pages::download_evaluation(path, &body.versions, &body.language)?,
            )),
            Self::Enable(_, None)
            | Self::Download(_, None)
            | Self::Refresh(None)
            | Self::Automatic(None)
            | Self::Select(None)
            | Self::Media(None)
            | Self::RedHat(None)
            | Self::Evaluation(None) => Ok(unreadable()),
        }
    }
}

fn unreadable() -> Reply {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request",
        "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
        None,
    )
}

fn accepted() -> Reply {
    json_reply(StatusCode::ACCEPTED, json!({})).expect("valid API reply")
}

const TRANSFERRING: &str =
    "Un téléchargement de cette image est en attente ou en cours. Attendez sa fin.";

fn blocked(reason: &BlockReason) -> Reply {
    let (code, message) = match reason {
        BlockReason::Transfer => ("image_transferring", TRANSFERRING),
        BlockReason::InUse => (
            "image_in_use",
            "Une opération PXE utilise cette image. Attendez la fin de l’opération.",
        ),
        BlockReason::Rescue => ("last_rescue", pages::RESCUE_IMAGE_HINT),
        BlockReason::Deleting => (
            "image_deleting",
            "La suppression de cette image est déjà programmée.",
        ),
        BlockReason::Models(_) => (
            "required_by_models",
            "Cette image est requise par des modèles d’installation. Modifiez les modèles avant de la supprimer.",
        ),
    };
    error(StatusCode::CONFLICT, code, message, None)
}

/// Une réponse de refus abandonne tout ce que la demande avait commencé à écrire.
fn write(
    path: &Path,
    run: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<Reply, ErrorBox>,
) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let reply = run(&tx)?;
    if reply.status().is_success() {
        tx.commit()?;
    }
    Ok(reply)
}

fn media_key(parts: &[&str]) -> Option<MediaKey> {
    MediaKey::parse(&parts.join("/"))
}

const PREPARED_BY_HAND: &str =
    "Ce média a été préparé manuellement, sans passer par TWT Deploy. Effacez ses fichiers directement sur le serveur.";
const PREPARING: &str =
    "Une préparation de ce média est en attente ou en cours. Attendez sa fin.";

/// Pourquoi le média doit rester. Le worker vérifie de nouveau les installations avant d’agir.
fn retained(
    db: &Connection,
    account: &Account,
    item: &Item,
) -> Result<Option<(&'static str, String)>, ErrorBox> {
    if !item.managed {
        return Ok(Some(("media_not_managed", PREPARED_BY_HAND.into())));
    }
    if item.key.preparing(db)? {
        return Ok(Some(("media_preparing", PREPARING.into())));
    }
    let users = item.key.users(db)?;
    Ok((!users.is_empty()).then(|| {
        let named = account.allows(Permission::DevicesRead);
        ("media_in_use", imported_media::in_use(&users, named))
    }))
}

fn remove_media(
    path: &Path,
    account: &Account,
    root: &Path,
    key: &MediaKey,
) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        if !imported_media::removing(db)?.contains(key) {
            let Some(item) = media_library::find(db, root, key)? else {
                return Ok(not_found());
            };
            if let Some((code, message)) = retained(db, account, &item)? {
                return Ok(error(StatusCode::CONFLICT, code, &message, None));
            }
        }
        let job = key.queue_removal(db)?;
        Ok(json_reply(StatusCode::ACCEPTED, json!({ "job": job.to_string() }))?)
    })
}

fn change(path: &Path, id: i64, requested: Change) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        Ok(match images::change(db, id, requested)? {
            Changed::Updated => json_reply(StatusCode::OK, json!({}))?,
            Changed::Queued(job) => {
                json_reply(StatusCode::ACCEPTED, json!({ "job": job.to_string() }))?
            }
            Changed::Unavailable => not_found(),
            Changed::Blocked(reason) => blocked(&reason),
        })
    })
}

fn cancel_download(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        let updated = db.execute(
            "UPDATE os_images SET status=CASE
                WHEN status='downloading' THEN 'cancelling'
                WHEN downloaded_at IS NOT NULL THEN 'downloaded' ELSE 'cancelled' END,
             message=NULL, error_msg=NULL, updated_at=CURRENT_TIMESTAMP,
             progress_percent=CASE WHEN status='pending' AND downloaded_at IS NOT NULL THEN 100 ELSE 0 END
             WHERE id=?1 AND enabled=1 AND status IN ('pending','downloading')",
            [id],
        )?;
        if updated == 1 {
            return Ok(accepted());
        }
        let status: Option<String> = db
            .query_row("SELECT status FROM os_images WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(match status.as_deref() {
            None => not_found(),
            Some("cancelling") => accepted(),
            Some("finalizing") => error(
                StatusCode::CONFLICT,
                "download_finalizing",
                "La préparation finale a commencé. Attendez la fin du téléchargement.",
                None,
            ),
            _ => error(
                StatusCode::CONFLICT,
                "no_download_to_cancel",
                "Aucun téléchargement de cette image n’est en attente ou en cours.",
                None,
            ),
        })
    })
}

fn automatic(db: &Connection, body: &Automatic) -> Result<Reply, ErrorBox> {
    let enabled = if body.enabled {
        "catalog_auto_refresh_enabled=on&"
    } else {
        ""
    };
    let form = format!(
        "{enabled}catalog_auto_refresh_interval_hours={}",
        body.interval_hours
    );
    if !pages::auto_refresh(db, form_urlencoded::parse(form.as_bytes()))? {
        return Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_interval",
            "Choisissez une actualisation chaque jour, chaque semaine ou tous les 30 jours.",
            Some("interval_hours"),
        ));
    }
    Ok(json_reply(StatusCode::OK, json!({}))?)
}

fn select(path: &Path, choices: &[String], profile: Option<&str>) -> Result<Reply, ErrorBox> {
    let unavailable = || {
        error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_unavailable",
            "Une image de la sélection est indisponible. Actualisez le catalogue.",
            None,
        )
    };
    let mut images = Vec::new();
    let mut proxmox = BTreeSet::new();
    for choice in choices.iter().take(CHOICES + 1) {
        let release = choice.split_once(':').and_then(|(family, release)| {
            Some((Product::from_family(family)?, release.to_owned()))
        });
        if let Some(release) = release {
            proxmox.insert(release);
        } else if let Some(id) = device_id(choice) {
            images.push(id);
        } else {
            return Ok(unavailable());
        }
    }
    if choices.is_empty() || choices.len() > CHOICES {
        return Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_selection",
            "Choisissez entre 1 et 200 images.",
            Some("images"),
        ));
    }
    if !proxmox.is_empty() && profile.is_none() {
        return Ok(error(
            StatusCode::CONFLICT,
            "pxe_disabled",
            "Activez le service PXE avant de préparer le média Proxmox.",
            None,
        ));
    }
    write(path, |db| {
        for id in images {
            match pages::request_catalog_image(db, id)? {
                Ok(true) => {}
                Ok(false) => return Ok(unavailable()),
                Err(reason) => return Ok(blocked(&reason)),
            }
        }
        if pages::queue_catalog_proxmox(db, proxmox, profile)?.is_some() {
            return Ok(error(
                StatusCode::CONFLICT,
                "proxmox_unavailable",
                "Une ISO Proxmox de la sélection est indisponible ou incompatible. Revenez au catalogue pour choisir une ISO disponible.",
                None,
            ));
        }
        Ok(accepted())
    })
}

fn import(path: &Path, body: &Media) -> Result<Reply, ErrorBox> {
    let source = body.source.trim();
    let request = media::Import {
        kind: body.kind.trim().to_owned(),
        source: source.to_owned(),
        sha256: body.sha256.trim().to_ascii_lowercase(),
        profile: body.profile.trim().to_owned(),
        remote: source.starts_with("https://"),
        redhat_token: None,
        uploaded: false,
        proxmox_version: None,
        confirmed: body.confirmed,
    };
    if request.kind == "windows-iso" {
        let mode = if request.remote {
            media::WindowsSource::Microsoft
        } else {
            media::WindowsSource::Server
        };
        if let Some(message) = pages::windows_source_error(mode, &request) {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_media",
                message,
                None,
            ));
        }
    }
    if Product::from_family(&request.kind).is_some() || !request.valid() {
        return Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_media",
            "Type de média, source ou empreinte invalide.",
            None,
        ));
    }
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let job = media::enqueue(&mut db, request)?;
    Ok(json_reply(
        StatusCode::ACCEPTED,
        json!({ "job": job.to_string() }),
    )?)
}

fn downloading(outcome: Result<(), &str>) -> Reply {
    match outcome {
        Ok(()) => accepted(),
        Err(message) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_media",
            message,
            None,
        ),
    }
}

/// Ce que l’éditeur met à disposition : les DVD Red Hat et les évaluations de Windows Server.
fn offers(db: &Connection) -> Result<Reply, ErrorBox> {
    let redhat: Vec<_> = pages::catalog_series(db, "rhel9", None)?
        .iter()
        .flat_map(|series| &series.versions)
        .flat_map(|version| {
            version.cells.iter().zip(["amd64", "arm64"]).filter_map(|(cell, arch)| {
                cell.as_ref().map(|cell| {
                    json!({
                        "key": format!("{}-{arch}", version.version),
                        "version": version.version,
                        "arch": arch,
                        "size": cell.detail,
                        "state": cell_state(cell.state),
                    })
                })
            })
        })
        .collect();
    let versions: Vec<_> = pages::catalog_series(db, "windows", None)?
        .iter()
        .flat_map(|series| &series.versions)
        .filter_map(|version| {
            let cell = version.cells[0].as_ref()?;
            let languages: Vec<_> = media::SERVER_EVALUATION_LANGUAGES
                .iter()
                .filter(|(code, _)| media::server_evaluation(&version.version, code).is_some())
                .map(|(code, _)| code)
                .collect();
            Some(json!({
                "version": version.version,
                "state": cell_state(cell.state),
                "languages": languages,
            }))
        })
        .collect();
    let languages: Vec<_> = media::SERVER_EVALUATION_LANGUAGES
        .iter()
        .map(|(code, label)| json!({ "code": code, "label": label }))
        .collect();
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "redhat": redhat,
            "evaluation": { "versions": versions, "languages": languages },
            "hosts": media::download_hosts(),
        }),
    )?)
}

fn list(db: &Connection, account: &Account, root: &Path) -> Result<Reply, ErrorBox> {
    let can_edit = account.allows(Permission::ImagesEdit);
    let removing = imported_media::removing(db)?;
    let mut imported = Vec::new();
    for item in media_library::list(db, root)? {
        let deleting = removing.contains(&item.key);
        imported.push(imported_value(db, account, item, deleting)?);
    }
    let images = managed(db, can_edit)?;
    let preparations = preparations(db)?;
    let service = service(db)?;
    let active = images.iter().any(|image| {
        matches!(
            image["state"].as_str(),
            Some("pending" | "downloading" | "stalled" | "finalizing" | "cancelling" | "deleting")
        )
    }) || preparations
        .iter()
        .any(|preparation| preparation["state"] != "failed")
        || service["state"] == "preparing"
        || !removing.is_empty();
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "images": images,
            "media": imported,
            "preparations": preparations,
            "service": service,
            "active": active,
        }),
    )?)
}

fn imported_value(
    db: &Connection,
    account: &Account,
    item: Item,
    deleting: bool,
) -> Result<Value, ErrorBox> {
    let delete = if account.allows(Permission::ImagesEdit) && !deleting {
        let reason = retained(db, account, &item)?.map(|(_, message)| message);
        json!({ "allowed": reason.is_none(), "reason": reason })
    } else {
        Value::Null
    };
    let family = match &item.key {
        MediaKey::Proxmox { product, .. } => product.family(),
        MediaKey::Rhel(_) => "rhel",
        MediaKey::Sles(_) => "sles",
        _ => "windows",
    };
    Ok(json!({
        "key": item.key.to_string(),
        "family": family,
        "title": item.title,
        "version": item.version,
        "arch": item.arch,
        "editions": item.editions,
        "state": match () {
            _ if deleting => "deleting",
            _ if item.ready => "ready",
            _ => "missing",
        },
        "size_bytes": item.size,
        "delete": delete,
    }))
}

struct Row {
    id: i64,
    distro: String,
    version: String,
    arch: String,
    status: String,
    enabled: bool,
    deleting: bool,
    method: String,
    progress: i64,
    size: Option<i64>,
    downloaded_at: Option<String>,
    updated_at: Option<String>,
    failure: Option<String>,
}

fn managed(db: &Connection, can_edit: bool) -> Result<Vec<Value>, ErrorBox> {
    let rows = db
        .prepare(
            "SELECT id, distro, COALESCE(NULLIF(version_full,''),version), arch, status, enabled,
                    EXISTS(SELECT 1 FROM init_jobs WHERE job_type='image:delete:' || os_images.id
                           AND status IN ('pending','running')),
                    extract_method, progress_percent, size_bytes, downloaded_at, updated_at, error_msg
             FROM os_images
             ORDER BY status IN ('pending','downloading','finalizing','cancelling','failed','error') DESC,
                      distro, major DESC, version_full DESC, arch, id LIMIT 500",
        )?
        .query_map([], |row| {
            Ok(Row {
                id: row.get(0)?,
                distro: row.get(1)?,
                version: row.get(2)?,
                arch: row.get(3)?,
                status: row.get(4)?,
                enabled: row.get(5)?,
                deleting: row.get(6)?,
                method: row.get(7)?,
                progress: row.get(8)?,
                size: row.get(9)?,
                downloaded_at: row.get(10)?,
                updated_at: row.get(11)?,
                failure: row.get(12)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|row| system(db, can_edit, row))
        .collect()
}

fn system(db: &Connection, can_edit: bool, row: Row) -> Result<Value, ErrorBox> {
    let downloaded = row.status == "downloaded" && !row.deleting;
    let missing = downloaded && !images::downloaded_assets_ready(db, row.id)?;
    let stalled = !row.deleting && images::transfer_stalled(db, row.id)?;
    let state = match row.status.as_str() {
        _ if row.deleting => "deleting",
        _ if stalled => "stalled",
        "pending" if row.enabled => "pending",
        "downloading" => "downloading",
        "finalizing" => "finalizing",
        "cancelling" => "cancelling",
        "cancelled" => "cancelled",
        "downloaded" if missing => "missing",
        "downloaded" if row.enabled => "ready",
        "downloaded" | "pending" => "disabled",
        "failed" | "error" => "failed",
        _ => "unavailable",
    };
    let busy = matches!(
        state,
        "pending" | "downloading" | "finalizing" | "cancelling" | "deleting"
    );
    let actions = if can_edit && !busy {
        let rescue = row.distro == "debian"
            && row.enabled
            && downloaded
            && row.method == "direct"
            && images::is_last_rescue(db, row.id).unwrap_or(false);
        let protected = rescue.then_some(pages::RESCUE_IMAGE_HINT);
        // Un transfert muet n’accepte plus que d’être relancé, comme le décide le moteur.
        let locked = stalled.then_some(TRANSFERRING).or(protected);
        let delete = match locked {
            Some(reason) => Some(reason),
            None if !images::model_references(db, row.id)?.is_empty() => {
                Some("Suppression bloquée par un modèle d’installation.")
            }
            None => None,
        };
        let action = |reason: Option<&str>| json!({ "allowed": reason.is_none(), "reason": reason });
        json!({
            "enable": action(locked),
            "download": action(protected),
            "delete": action(delete),
        })
    } else {
        Value::Null
    };
    let iso_retained = (downloaded && matches!(row.distro.as_str(), "ubuntu" | "proxmox"))
        .then(|| images::retained_iso_available(db, row.id).unwrap_or(false));
    let date = |value: Option<String>| value.filter(|value| !value.trim().is_empty()).map(|value| utc(&value));
    Ok(json!({
        "id": row.id.to_string(),
        "distro": row.distro,
        "title": format!("{} {}", deployment_model::label(&row.distro), row.version),
        "version": row.version,
        "arch": row.arch,
        "state": state,
        "enabled": row.enabled,
        "can_cancel_download": can_edit && row.enabled && matches!(state, "pending" | "downloading" | "stalled"),
        "progress": matches!(state, "downloading" | "stalled").then(|| row.progress.clamp(0, 100)),
        "error": match state {
            "stalled" => Some(pages::stall_message()),
            "failed" => row.failure.filter(|text| !text.trim().is_empty()),
            _ => None,
        },
        "size_bytes": row.size.filter(|size| *size > 0),
        "downloaded_at": downloaded.then(|| date(row.downloaded_at)).flatten(),
        "updated_at": date(row.updated_at),
        "iso_retained": iso_retained,
        "actions": actions,
    }))
}

fn preparations(db: &Connection) -> Result<Vec<Value>, ErrorBox> {
    let jobs = db
        .prepare(
            "SELECT j.id, j.job_type, j.status, j.message, j.progress_percent,
                    COALESCE(json_extract(s.value, '$.kind')='sles',0)
             FROM init_jobs j LEFT JOIN settings s ON s.key='media_import_request_' || j.id AND json_valid(s.value)
             WHERE j.job_type IN (?1,?2) AND (j.status IN ('pending','running')
                OR (j.status='failed' AND j.id=(SELECT MAX(id) FROM init_jobs WHERE job_type=?1)))
             ORDER BY j.id DESC",
        )?
        .query_map([media::JOB, media::REDHAT_JOB], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, bool>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut preparations = Vec::new();
    for (id, kind, status, message, phase, sles) in jobs {
        let windows = media::WindowsJob::load(db, id)?;
        if status == "failed" && windows.is_none() && !sles {
            continue;
        }
        let title = match &windows {
            Some(windows) => windows.title(),
            None if kind == media::REDHAT_JOB => "Média Red Hat",
            None if sles => "Média SUSE Linux Enterprise Server",
            None => "Média d’installation",
        };
        let transfer = windows
            .as_ref()
            .filter(|windows| {
                status == "running" && windows.source.remote() && (15..=80).contains(&phase)
            })
            .and_then(|windows| windows.transfer);
        preparations.push(json!({
            "job": id.to_string(),
            "title": title,
            "source": windows.as_ref().map(|windows| windows.source.label()),
            // Qui gère les images peut suivre cette tâche sans lire les autres journaux.
            "followable": windows.is_some() || kind == media::REDHAT_JOB,
            "state": match status.as_str() {
                "running" => "running",
                "failed" => "failed",
                _ => "pending",
            },
            "message": message,
            "received_bytes": transfer.map(|transfer| transfer.received),
            "total_bytes": transfer.and_then(|transfer| transfer.total),
        }));
    }
    Ok(preparations)
}

/// L’image de découverte et de secours, dès qu’elle existe ou que le réseau PXE la réclame.
fn service(db: &Connection) -> Result<Value, ErrorBox> {
    let ready = crate::alpine::all_ready();
    if !ready
        && setting(db, "pxe_enabled")? != "on"
        && setting(db, crate::web::onboarding::DEFERRED_NETWORK)?.is_empty()
    {
        return Ok(Value::Null);
    }
    let job: Option<(i64, String)> = db
        .query_row(
            "SELECT id,status FROM init_jobs WHERE job_type=?1 ORDER BY id DESC LIMIT 1",
            [crate::alpine::JOB],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let state = match job.as_ref().map(|(_, status)| status.as_str()) {
        _ if ready => "ready",
        Some("running") => "preparing",
        Some("failed") => "failed",
        _ => "pending",
    };
    Ok(json!({
        "version": crate::alpine::version(),
        "state": state,
        "job": job.filter(|_| !ready).map(|(id, _)| id.to_string()),
    }))
}

fn usages(db: &Connection, account: &Account, id: i64) -> Result<Reply, ErrorBox> {
    let models = account.allows(Permission::PresetsRead) || account.allows(Permission::PresetsEdit);
    let devices = account.allows(Permission::DevicesRead);
    if !models && !devices {
        return Ok(error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Votre compte ne dispose pas du droit nécessaire.",
            None,
        ));
    }
    let known: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM os_images WHERE id=?1)",
        [id],
        |row| row.get(0),
    )?;
    if !known {
        return Ok(not_found());
    }
    let models = if models {
        json!(images::model_references(db, id)?
            .into_iter()
            .map(|model| json!({ "id": model.id.to_string(), "name": model.name }))
            .collect::<Vec<_>>())
    } else {
        Value::Null
    };
    let devices = if devices {
        json!(images::device_usages(db, id)?
            .into_iter()
            .map(|device| json!({
                "id": device.id.to_string(),
                "label": device.label,
                "reason": device.reason,
            }))
            .collect::<Vec<_>>())
    } else {
        Value::Null
    };
    Ok(json_reply(
        StatusCode::OK,
        json!({ "models": models, "devices": devices }),
    )?)
}

fn media_usages(
    db: &Connection,
    account: &Account,
    root: &Path,
    key: &MediaKey,
) -> Result<Reply, ErrorBox> {
    let models = account.allows(Permission::PresetsRead) || account.allows(Permission::PresetsEdit);
    let devices = account.allows(Permission::DevicesRead);
    if !models && !devices {
        return Ok(error(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Votre compte ne dispose pas du droit nécessaire.",
            None,
        ));
    }
    let Some(item) = media_library::find(db, root, key)? else {
        return Ok(not_found());
    };
    let models = if models {
        let mut query = db.prepare(
            "SELECT id,name,distro,COALESCE(version_full,'') FROM presets
             WHERE distro IN ('proxmox','proxmox-backup','rhel','sles','windows') ORDER BY name,id",
        )?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))
        })?;
        let mut models = Vec::new();
        for row in rows {
            let (id, name, family, version) = row?;
            let used = match key {
                MediaKey::Proxmox { product, .. } => {
                    family == product.family() && item.version.as_deref() == Some(&version)
                }
                MediaKey::Rhel(_) => family == "rhel" && item.version.as_deref() == Some(&version),
                MediaKey::Sles(_) => family == "sles" && item.version.as_deref() == Some(&version),
                _ => family == "windows" && MediaKey::of_edition(&version).as_ref() == Some(key),
            };
            if used {
                models.push(json!({ "id": id.to_string(), "name": name }));
            }
        }
        json!(models)
    } else {
        Value::Null
    };
    let devices = if devices {
        json!(key
            .users(db)?
            .into_iter()
            .map(|(id, label)| json!({
                "id": id.to_string(),
                "label": label,
                "reason": "Installation en cours ou prévue",
            }))
            .collect::<Vec<_>>())
    } else {
        Value::Null
    };
    Ok(json_reply(
        StatusCode::OK,
        json!({ "models": models, "devices": devices }),
    )?)
}

const FAMILIES: [(&str, &str); 11] = [
    ("debian", "Debian"),
    ("ubuntu", "Ubuntu Server"),
    ("proxmox", "Proxmox VE"),
    ("proxmox-backup", "Proxmox Backup Server"),
    ("centos", "CentOS Stream"),
    ("fedora", "Fedora Server"),
    ("almalinux", "AlmaLinux"),
    ("rocky", "Rocky Linux"),
    ("oracle", "Oracle Linux"),
    ("opensuse", "openSUSE Leap"),
    ("xcp-ng", "XCP-ng"),
];

fn catalog(db: &Connection, profile: Option<&str>) -> Result<Reply, ErrorBox> {
    let mut families = Vec::new();
    for (code, title) in FAMILIES {
        let series = pages::catalog_series(db, code, profile)?;
        families.push(json!({
            "code": code,
            "title": title,
            "series": series.iter().map(series_value).collect::<Vec<_>>(),
        }));
    }
    let refresh: Option<String> = db
        .query_row(
            "SELECT status FROM init_jobs
             WHERE job_type IN ('bootstrap:refresh_catalog','bootstrap:refresh_catalog_v2','bootstrap:auto_refresh_catalog_v2')
             ORDER BY status IN ('pending','running') DESC,id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let interval = setting(db, "catalog_auto_refresh_interval_hours")?
        .parse::<u32>()
        .ok()
        .filter(|hours| matches!(hours, 24 | 168 | 720))
        .unwrap_or(168);
    let source = proxmox::snapshot(db)?;
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "families": families,
            "sles_import": { "versions": [crate::catalog::suse::SLES], "arches": ["amd64", "arm64"] },
            "rhel_import": {
                "versions": media::RHEL_DVD_MAJORS,
                "arches": ["amd64", "arm64"],
            },
            "refresh": {
                "running": matches!(refresh.as_deref(), Some("pending" | "running")),
                "failed": refresh.as_deref() == Some("failed"),
            },
            "auto": {
                "enabled": setting(db, "catalog_auto_refresh_enabled")? == "on",
                "interval_hours": interval,
            },
            "proxmox_unavailable": source.unavailable,
            "pxe_ready": profile.is_some(),
        }),
    )?)
}

fn series_value(series: &CatalogSeries) -> Value {
    json!({
        "name": series.name,
        "channel": series.badge.map(|(_, label)| label),
        "versions": series.versions.iter().map(|version| json!({
            "version": version.version,
            "latest": version.latest,
            "archived": version.archived,
            "cells": version.cells.iter().map(|cell| cell.as_ref().map(|cell| json!({
                "value": cell.value,
                "state": cell_state(cell.state),
            }))).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

fn cell_state(state: CatalogState) -> &'static str {
    match state {
        CatalogState::Available => "available",
        CatalogState::Pending => "pending",
        CatalogState::Downloading => "downloading",
        CatalogState::Preparing => "preparing",
        CatalogState::Downloaded => "downloaded",
        CatalogState::OtherLanguages => "other_languages",
        CatalogState::Deleting => "deleting",
        CatalogState::Failed => "failed",
        CatalogState::Unsupported => "unsupported",
    }
}
