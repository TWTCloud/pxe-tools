// SPDX-License-Identifier: AGPL-3.0-only

//! L’image Alpine de découverte : son état, son téléchargement à l’avance et son retrait. Le retrait
//! est la seule action sur une image qui dépend du serveur PXE.

#[cfg(test)]
mod tests;

use super::{
    device_actions::{read, refused, Nothing},
    error, method_not_allowed,
};
use crate::{
    alpine, connect,
    web::{
        access::{Account, Permission},
        devices::Refusal,
        jobs::json_reply,
        ErrorBox, Reply,
    },
    worker::schedule::catalog_blocked,
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::Path};

/// Le nom à saisir pour confirmer le retrait.
const NAME: &str = "Alpine";
const ABSENT: &str = "Alpine n’est pas présente sur ce serveur.";
const REMOVING: &str = "Le retrait d’Alpine est en attente ou en cours. Attendez sa fin.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Removal {
    #[serde(default)]
    confirm: Value,
}

pub(in crate::web) enum Route {
    State,
    Download(Option<Nothing>),
    Remove(Option<Removal>),
}

impl Route {
    /// `None` : l’adresse n’est pas celle du système de service.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        match (path, method) {
            ("systems/service", &Method::GET | &Method::HEAD) => Ok(Some(Self::State)),
            ("systems/service", &Method::DELETE) => Ok(Some(Self::Remove(read(body)))),
            ("systems/service/prepare", &Method::POST) => Ok(Some(Self::Download(read(body)))),
            ("systems/service" | "systems/service/prepare", _) => Err(method_not_allowed()),
            _ => Ok(None),
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::State => Permission::ImagesRead,
            _ => Permission::ImagesEdit,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        root: &Path,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::State => state(db, account, root),
            Self::Download(Some(_)) => download(path),
            Self::Remove(Some(removal)) => remove(path, removal, root),
            Self::Download(None) | Self::Remove(None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
        }
    }
}

/// Ce qu’un retrait effacerait : les versions présentes, et le reste d’un retrait interrompu.
fn stored(root: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(alpine::versions(root))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| alpine::servable(name) || alpine::staged(name))
        .collect();
    names.sort_unstable();
    names
}

fn state(db: &Connection, account: &Account, root: &Path) -> Result<Reply, ErrorBox> {
    let ready = alpine::all_ready_at(root);
    let stored = stored(root);
    let job = alpine::latest(db)?;
    let active = job.as_ref().is_some_and(alpine::Job::active);
    let failed = job.as_ref().is_some_and(|job| job.status == "failed");
    let state = match &job {
        Some(job) if active && job.removal => "deleting",
        Some(job) if job.status == "running" => "preparing",
        Some(_) if active => "pending",
        _ if ready => "ready",
        _ if failed => "failed",
        _ => "absent",
    };
    let message = if state == "pending" && catalog_blocked(db, false)? {
        Some("Le téléchargement attend la fin des opérations en cours.".to_owned())
    } else {
        job.as_ref()
            .filter(|_| active || failed)
            .and_then(|job| job.message.clone())
    };
    let action = |reason: Option<&str>| {
        account
            .allows(Permission::ImagesEdit)
            .then(|| json!({ "allowed": reason.is_none(), "reason": reason }))
    };
    let downloading = match state {
        "ready" => Some("Alpine est déjà téléchargée et vérifiée."),
        "deleting" => Some(REMOVING),
        "pending" | "preparing" => Some("Le téléchargement d’Alpine est déjà en attente ou en cours."),
        _ => None,
    };
    let retained = match state {
        "deleting" => Some(REMOVING),
        _ if stored.is_empty() => Some(ABSENT),
        _ => alpine::retained(db)?,
    };
    let previous: Vec<_> = stored
        .iter()
        .filter(|name| alpine::servable(name) && *name != alpine::version())
        .collect();
    let task = job.as_ref().filter(|_| active || failed);
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "name": NAME,
            "version": alpine::version(),
            "previous_versions": previous,
            "stored": !stored.is_empty(),
            "state": state,
            "progress": job.as_ref().filter(|_| state == "preparing").map(|job| job.progress.clamp(0, 100)),
            "message": message,
            "job": task.map(|job| job.id.to_string()),
            "operation": task.map(|job| if job.removal { "remove" } else { "prepare" }),
            "size_bytes": alpine::size(&alpine::versions(root)),
            "actions": { "download": action(downloading), "delete": action(retained) },
        }),
    )?)
}

fn conflict(code: &str, message: &str) -> Reply {
    error(StatusCode::CONFLICT, code, message, None)
}

/// Une réponse de refus abandonne la transaction.
fn write(
    path: &Path,
    run: impl FnOnce(&Connection) -> Result<Reply, ErrorBox>,
) -> Result<Reply, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let reply = run(&tx)?;
    if reply.status().is_success() {
        tx.commit()?;
    }
    Ok(reply)
}

fn active(db: &Connection) -> rusqlite::Result<Option<alpine::Job>> {
    Ok(alpine::latest(db)?.filter(alpine::Job::active))
}

fn download(path: &Path) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        if active(db)?.is_some_and(|job| job.removal) {
            return Ok(conflict("image_deleting", REMOVING));
        }
        alpine::queue(db, true)?;
        // Sans tâche, l’image est déjà vérifiée.
        let job = active(db)?.map(|job| job.id.to_string());
        Ok(json_reply(StatusCode::ACCEPTED, json!({ "job": job }))?)
    })
}

fn remove(path: &Path, removal: &Removal, root: &Path) -> Result<Reply, ErrorBox> {
    if removal.confirm != NAME {
        return Ok(refused(&Refusal::unconfirmed("Saisissez Alpine pour confirmer le retrait.")));
    }
    write(path, |db| {
        if !active(db)?.is_some_and(|job| job.removal) {
            if stored(root).is_empty() {
                return Ok(conflict("image_absent", ABSENT));
            }
            if let Some(reason) = alpine::retained(db)? {
                return Ok(conflict("image_in_use", reason));
            }
        }
        let job = alpine::queue_removal(db)?;
        Ok(json_reply(StatusCode::ACCEPTED, json!({ "job": job.to_string() }))?)
    })
}
