// SPDX-License-Identifier: LGPL-3.0-only

//! Le stockage des ISO pour la nouvelle console : dossier retenu, sélecteur et demande d’un
//! sous-dossier. Les droits, les contrôles de chemin et les refus sont ceux de la page HTML.

#[cfg(test)]
mod tests;

use super::{device_actions::read, error, method_not_allowed};
use crate::{
    iso_storage,
    web::{access::Permission, images as pages, jobs::json_reply, ErrorBox, Reply},
};
use hyper::{Method, StatusCode};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Directory {
    directory: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Folder {
    parent: String,
    name: String,
}

pub(in crate::web) enum Route {
    Show,
    Save(Option<Directory>),
    Folders,
    Create(Option<Folder>),
}

impl Route {
    /// `None` : l’adresse n’est pas celle du stockage.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        Ok(Some(match path {
            "storage" if readable => Self::Show,
            "storage" if *method == Method::PUT => Self::Save(read(body)),
            "storage/folders" if readable => Self::Folders,
            "storage/folders" if *method == Method::POST => Self::Create(read(body)),
            "storage" | "storage/folders" => return Err(method_not_allowed()),
            _ => return Ok(None),
        }))
    }

    /// Choisir où le serveur écrit est réservé aux administrateurs, lecture comprise.
    pub(in crate::web) fn permission(&self) -> Permission {
        Permission::Admin
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        query: &str,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::Show => show(db),
            Self::Folders => folders(db, query),
            Self::Save(Some(body)) => save(path, body),
            Self::Create(Some(body)) => create(db, path, body),
            Self::Save(None) | Self::Create(None) => Ok(unreadable()),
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

fn show(db: &Connection) -> Result<Reply, ErrorBox> {
    let configured = iso_storage::configured(db)?;
    let isos = (!configured.is_empty()).then(|| Path::new(&configured).join("pxe-netboot-iso"));
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "directory": configured,
            "http_root": iso_storage::http_root(),
            "default_inbox": iso_storage::inbox(""),
            "inbox": iso_storage::inbox(&configured),
            "isos": isos,
        }),
    )?)
}

fn folders(db: &Connection, query: &str) -> Result<Reply, ErrorBox> {
    let Some(requested) = pages::folder_path(query) else {
        return Ok(unreadable());
    };
    Ok(
        match iso_storage::browse(&iso_storage::configured(db)?, &requested) {
            Ok(browser) => json_reply(StatusCode::OK, browser)?,
            Err(_) => error(
                StatusCode::NOT_FOUND,
                "folder_unavailable",
                "Ce dossier est inaccessible.",
                None,
            ),
        },
    )
}

fn save(path: &Path, body: &Directory) -> Result<Reply, ErrorBox> {
    Ok(match pages::choose_storage(path, &body.directory)? {
        Ok(()) => json_reply(StatusCode::OK, json!({}))?,
        Err((status, message)) => error(status, "storage_refused", message, Some("directory")),
    })
}

fn create(db: &Connection, path: &Path, body: &Folder) -> Result<Reply, ErrorBox> {
    let request = iso_storage::DirectoryRequest {
        parent: body.parent.clone(),
        name: body.name.clone(),
    };
    Ok(match pages::request_folder(db, path, &request)? {
        Ok((job, destination)) => json_reply(
            StatusCode::ACCEPTED,
            json!({ "job": job.to_string(), "path": destination }),
        )?,
        Err(message) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "folder_refused",
            message,
            (message == pages::INVALID_FOLDER).then_some("name"),
        ),
    })
}
