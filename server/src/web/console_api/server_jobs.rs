// SPDX-License-Identifier: LGPL-3.0-only

//! Les tâches du serveur pour la nouvelle console. La liste, le journal et la relance suivent les
//! règles des pages HTML.

#[cfg(test)]
mod tests;

use super::{
    activity::utc,
    device_actions::{read, refused, Nothing},
    devices::{device_id, iso},
    error, method_not_allowed, not_found,
};
use crate::{
    connect, media,
    web::{
        access::{Account, Permission},
        devices::Refusal,
        jobs::{self, json_reply},
        worker_status, ErrorBox, Reply,
    },
    worker::bootstrap::APPLY_NETWORK,
};
use hyper::{Method, StatusCode};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;

const FILTERS: &[&str] = &[
    "running",
    "failed",
    "success",
    "pending",
    "needs_confirmation",
];

pub(in crate::web) enum Route {
    List,
    Detail(i64),
    Retry(i64, Option<Nothing>),
}

impl Route {
    /// `None` : l’adresse n’est pas celle d’une tâche.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let job = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let (expected, route) = match segments[..] {
            ["jobs"] => (Method::GET, Self::List),
            ["jobs", id] => (Method::GET, Self::Detail(job(id)?)),
            ["jobs", id, "retry"] => (Method::POST, Self::Retry(job(id)?, read(body))),
            _ => return Ok(None),
        };
        if *method == expected || (expected == Method::GET && readable) {
            Ok(Some(route))
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn is_media_import(&self, db: &Connection) -> rusqlite::Result<bool> {
        match self {
            Self::Detail(id) => jobs::is_media_import(db, *id),
            _ => Ok(false),
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::List => Permission::JobsRead,
            // Le détail montre le journal.
            Self::Detail(_) => Permission::Logs,
            Self::Retry(..) => Permission::Admin,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        query: &str,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::List => list(db, query),
            Self::Detail(id) => detail(db, account, *id),
            Self::Retry(id, Some(_)) => retry(path, *id),
            Self::Retry(_, None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
        }
    }
}

fn list(db: &Connection, query: &str) -> Result<Reply, ErrorBox> {
    let mut filter = "";
    let mut page: u32 = 1;
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        match name.as_ref() {
            "filter" => {
                filter = FILTERS
                    .iter()
                    .copied()
                    .find(|known| *known == value)
                    .unwrap_or_default()
            }
            "page" => page = value.parse().unwrap_or(1).max(1),
            _ => {}
        }
    }
    let size = jobs::PAGE_SIZE as usize;
    let rows = db
        .prepare(jobs::LIST)?
        .query_map(
            params![
                filter,
                u64::from(jobs::PAGE_SIZE) + 1,
                u64::from(page - 1) * u64::from(jobs::PAGE_SIZE)
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = rows.len() > size;
    let items = rows
        .into_iter()
        .take(size)
        .map(|(id, kind, status, message, updated, progress)| -> rusqlite::Result<Value> {
            Ok(json!({
                "id": id.to_string(),
                "title": jobs::name(db, id, &kind)?,
                "status": status,
                "message": message.filter(|message| !message.trim().is_empty()),
                "progress": progress.clamp(0, 100),
                "updated_at": updated.as_deref().map(utc),
            }))
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    json_reply(
        StatusCode::OK,
        json!({
            "items": items,
            "page": page,
            "has_more": has_more,
            "worker": worker_status::problem(db, crate::now())?,
        }),
    )
}

fn detail(db: &Connection, account: &Account, id: i64) -> Result<Reply, ErrorBox> {
    let (started, ended, updated) = (iso("started_at"), iso("ended_at"), iso("updated_at"));
    let Some((kind, status, progress, message, started, ended, updated, log)) = db
        .query_row(
            &format!(
                "SELECT job_type,status,progress_percent,message,{started},{ended},{updated},
                        COALESCE(substr(log,-65536),'') FROM init_jobs WHERE id=?1"
            ),
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(not_found());
    };
    // Un conflit Git se tranche sur la fiche du modèle, avec le droit de le modifier.
    let preset = kind
        .strip_prefix("preset:push_github:")
        .and_then(|preset| preset.parse::<i64>().ok())
        .filter(|_| status == "needs_confirmation" && account.allows(Permission::PresetsEdit))
        .map(|preset| preset.to_string());
    let network = (kind == APPLY_NETWORK).then(|| {
        let (title, detail, failure) = jobs::network_phase(&status, &log);
        json!({"title": title, "detail": detail, "failure": failure})
    });
    json_reply(
        StatusCode::OK,
        json!({
            "id": id.to_string(),
            "title": jobs::name(db, id, &kind)?,
            "status": status,
            "message": message.filter(|message| !message.trim().is_empty()),
            "progress": progress.clamp(0, 100),
            "started_at": started,
            "ended_at": ended,
            "updated_at": updated,
            "log": log,
            "network": network,
            "retryable": account.admin && jobs::retryable(db, id, &kind, &status)?,
            "redhat_token": kind == media::REDHAT_JOB
                && status == "failed"
                && account.allows(Permission::ImagesEdit),
            "preset": preset,
        }),
    )
}

fn retry(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    let db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let Some((kind, status)) = db
        .query_row(
            "SELECT job_type,status FROM init_jobs WHERE id=?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(not_found());
    };
    if !jobs::retryable(&db, id, &kind, &status)? {
        return Ok(refused(&Refusal::conflict(
            "",
            "Cette tâche ne peut pas être relancée.",
        )));
    }
    if !jobs::requeue(&db, id)? {
        return Ok(refused(&Refusal::conflict(
            "",
            "Une tâche identique est déjà en attente ou en cours.",
        )));
    }
    json_reply(StatusCode::OK, json!({"status": "pending"}))
}
