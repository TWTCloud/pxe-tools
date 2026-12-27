// SPDX-License-Identifier: LGPL-3.0-only

//! Ce que l’accueil de la nouvelle console montre en plus des listes d’appareils et d’activité :
//! le réseau, le service de traitement, l’étape suivante et les systèmes. Chaque partie est nulle
//! sans le droit qui l’ouvre.

#[cfg(test)]
mod tests;

use crate::{
    alpine, boot_networks, images, setting,
    web::{
        access::{Account, Permission},
        jobs::json_reply,
        overview::{self, Network, NextStep},
        worker_status, ErrorBox, Reply, ACTIVATE_PXE, DEFERRED_NETWORK,
    },
};
use hyper::StatusCode;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{net::Ipv4Addr, path::Path};

pub(in crate::web) fn serve(
    db: &Connection,
    account: &Account,
    bound: Option<Ipv4Addr>,
    bound_networks: Option<&[boot_networks::Network]>,
    http_root: &Path,
) -> Result<Reply, ErrorBox> {
    let db = &db.unchecked_transaction()?;
    let settings = account.allows(Permission::SettingsRead);
    let state = (settings || account.admin)
        .then(|| overview::network(db, bound, bound_networks))
        .transpose()?;
    let boot_images = account
        .allows(Permission::ImagesRead)
        .then(|| images::boot_summary(db, http_root))
        .transpose()?;
    let images_ready = boot_images.as_ref().is_some_and(|(ready, _)| *ready != 0);
    let setup = match &state {
        Some(state) => overview::next_step_of(db, account, state, images_ready)?.map(step),
        None => None,
    };
    let worker = account
        .allows(Permission::JobsRead)
        .then(|| worker_status::problem(db, crate::now()))
        .transpose()?
        .flatten();
    json_reply(
        StatusCode::OK,
        json!({
            "network": state.filter(|_| settings).map(|state| network(db, state)).transpose()?,
            "worker": worker,
            "setup": setup,
            "images": boot_images.map(|(_, images)| images.iter().map(image).collect::<Vec<_>>()),
        }),
    )
}

fn network(db: &Connection, network: Network) -> Result<Value, ErrorBox> {
    Ok(json!({
        "preparation": preparation(db)?,
        "active": network.active,
        "ready": network.ready,
        "tone": network.tone,
        "state": network.state,
        "summary": network.summary,
        "role": network.role,
        "role_details": network.role_details,
        "networks": network.links.into_iter().map(|link| json!({
            "interface": link.interface,
            "address": link.address,
            "subnet": link.subnet,
            "tone": link.tone,
            "status": link.status,
        })).collect::<Vec<_>>(),
    }))
}

/// Ce que le serveur finit seul après l’assistant : télécharger Alpine, puis activer le réseau.
/// Nul quand rien n’est en attente.
fn preparation(db: &Connection) -> Result<Value, ErrorBox> {
    if setting(db, DEFERRED_NETWORK)?.is_empty() {
        return Ok(Value::Null);
    }
    let download = alpine::latest(db)?.filter(|job| !job.removal);
    if let Some(job) = download.filter(|job| job.status != "success") {
        return Ok(json!({
            "step": "alpine",
            "failed": !job.active(),
            "progress": job.progress,
            "job": job.id,
        }));
    }
    let activation = db
        .query_row(
            "SELECT id, status FROM init_jobs WHERE job_type=?1 ORDER BY id DESC LIMIT 1",
            [ACTIVATE_PXE],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    Ok(json!({
        "step": "activation",
        "failed": activation.as_ref().is_some_and(|(_, status)| status == "failed"),
        "progress": null,
        "job": activation.map(|(id, _)| id),
    }))
}

/// L’adresse de la nouvelle console qui correspond à celle des pages HTML.
fn step(step: NextStep) -> Value {
    let page = match step.path.as_str() {
        "/settings/network" => "/reglages/demarrage-reseau".to_owned(),
        "/settings/images/add" => "/systemes/catalogue".to_owned(),
        "/admin/inventaire" => "/appareils".to_owned(),
        path => match path.strip_prefix("/jobs/") {
            Some(job) => format!("/activite/serveur/{job}"),
            None => "/".to_owned(),
        },
    };
    json!({"message": step.message, "action": step.action, "page": page})
}

fn image(image: &images::BootImage) -> Value {
    let (tone, status) = overview::image_state(image);
    json!({
        "family": image.distro,
        "name": overview::distro_name(&image.distro),
        "version": image.version,
        "arch": image.arch,
        "tone": tone,
        "status": status,
    })
}
