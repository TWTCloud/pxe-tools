// SPDX-License-Identifier: AGPL-3.0-only

//! The NFS share of the retained ISOs, read and written as JSON: its screen comes later.

use super::super::{jobs::json_reply, onboarding::store, ErrorBox, Reply};
use crate::{
    connect,
    setting,
    worker::bootstrap::iso_share::{self, Client},
};
use hyper::{body::Bytes, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{env, path::Path};

mod imports;
pub(super) use imports::serve as images;

#[cfg(test)]
mod tests;

/// The path of the storage to declare on the hypervisor, as `iso-share.py` exports it.
const EXPORT: &str = "/var/lib/pxe-tools-share";
/// Only the NFS port is opened. Without this option, Proxmox VE looks for the share through
/// services that stay closed.
const MOUNT_OPTIONS: &str = "vers=4.2";
const MAX_CLIENTS: usize = 32;

/// Why this server cannot share its ISOs.
fn unavailable() -> Option<&'static str> {
    if env::var("PXE_SERVICE_MANAGER").as_deref() != Ok("systemd") {
        Some("Pour utiliser le partage NFS, installez TWT Deploy par paquet.")
    } else if ["/usr/sbin/exportfs", "/sbin/exportfs"].iter().any(|path| Path::new(path).is_file()) {
        None
    } else if env::var("PXE_PACKAGE_MANAGER").as_deref() == Ok("dnf") {
        Some("Le serveur NFS du système est absent. Installez le paquet nfs-utils.")
    } else {
        Some("Le serveur NFS du système est absent. Installez le paquet nfs-kernel-server.")
    }
}

pub(super) fn serve(db: &Connection, path: &Path, form: Option<Bytes>) -> Result<Reply, ErrorBox> {
    match form {
        None => Ok(json_reply(StatusCode::OK, state(db, unavailable())?)?),
        Some(form) => save(path, &form, unavailable()),
    }
}

fn state(db: &Connection, unavailable: Option<&str>) -> Result<Value, ErrorBox> {
    let job = db
        .query_row(
            "SELECT id,status,COALESCE(log,'') FROM init_jobs WHERE job_type=?1 ORDER BY id DESC LIMIT 1",
            [iso_share::JOB],
            |row| {
                let (id, status, log): (i64, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
                let error = (status == "failed")
                    .then(|| log.lines().rev().find_map(|line| line.strip_prefix("ERREUR : ")));
                Ok(json!({ "id": id.to_string(), "status": status, "error": error.flatten() }))
            },
        )
        .optional()?;
    Ok(json!({
        "enabled": iso_share::enabled(db)?,
        "clients": iso_share::clients(db)?,
        "unavailable": unavailable,
        "export": EXPORT,
        "mount_options": MOUNT_OPTIONS,
        "keep_debian_iso": setting(db, "keep_iso")? == "on",
        "job": job,
    }))
}

fn refused(status: StatusCode, code: &str, field: Option<&str>, message: &str) -> Result<Reply, ErrorBox> {
    json_reply(status, json!({ "error": code, "message": message, "field": field }))
}

fn save(path: &Path, form: &[u8], unavailable: Option<&str>) -> Result<Reply, ErrorBox> {
    let invalid = |field, message: &str| {
        refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", field, message)
    };
    let mut enabled = None;
    let mut keep_debian_iso = None;
    let mut clients = Vec::new();
    for (key, value) in form_urlencoded::parse(form) {
        match (key.as_ref(), value.trim()) {
            ("enabled", value @ ("on" | "off")) if enabled.is_none() => enabled = Some(value == "on"),
            ("keep_debian_iso", value @ ("on" | "off")) if keep_debian_iso.is_none() => {
                keep_debian_iso = Some(value.to_owned());
            }
            ("clients", "") => {}
            ("clients", value) => match value.parse::<Client>() {
                Ok(client) if clients.contains(&client) => {}
                Ok(client) => clients.push(client),
                Err(message) => return invalid(Some("clients"), &format!("{value} : {message}")),
            },
            _ => return invalid(None, "La demande contient un champ inconnu ou une valeur inattendue."),
        }
    }
    let Some(enabled) = enabled else {
        return invalid(Some("enabled"), "Indiquez si le partage est actif.");
    };
    if clients.len() > MAX_CLIENTS {
        return invalid(Some("clients"), "Indiquez au plus 32 adresses ou sous-réseaux.");
    }
    if enabled && clients.is_empty() {
        return invalid(
            Some("clients"),
            "Indiquez au moins une adresse ou un sous-réseau autorisé avant d’activer le partage.",
        );
    }
    if let Some(reason) = unavailable.filter(|_| enabled) {
        return refused(StatusCode::CONFLICT, "nfs_unavailable", None, reason);
    }
    let clients: Vec<_> = clients.iter().map(Client::to_string).collect();
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Without a change while off, there is nothing to stop.
    let apply = enabled || iso_share::enabled(&tx)? || state(&tx, unavailable)?["job"]["status"] == "failed";
    store(&tx, iso_share::ENABLED, if enabled { "on" } else { "off" })?;
    store(&tx, iso_share::CLIENTS, &serde_json::to_string(&clients)?)?;
    if let Some(value) = keep_debian_iso {
        store(&tx, "keep_iso", &value)?;
    }
    if apply {
        iso_share::queue(&tx, "Application du partage NFS des images")?;
    }
    let state = state(&tx, unavailable)?;
    tx.commit()?;
    json_reply(if apply { StatusCode::ACCEPTED } else { StatusCode::OK }, state)
}
