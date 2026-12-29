// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    connect, iso_share, json_reply, refused, store, unavailable, Bytes, ErrorBox, Reply, StatusCode,
};
use iso_share::{IMAGE_KEY, IMPORT, REMOVE, REMOVE_KEY};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub(in crate::web::settings) fn serve(
    db: &Connection,
    path: &Path,
    remove: bool,
    form: Option<Bytes>,
) -> Result<Reply, ErrorBox> {
    match (remove, form) {
        (false, None) => json_reply(StatusCode::OK, state(db, Path::new(super::EXPORT))?),
        (true, None) => refused(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            None,
            "Méthode non autorisée.",
        ),
        (true, Some(body)) => delete(path, &body),
        (false, Some(body)) => import(path, &body, unavailable()),
    }
}

fn job(status: String, log: Option<String>) -> Value {
    let error = if status == "failed" {
        log.as_deref().and_then(|log| {
            log.lines()
                .rev()
                .find_map(|line| line.strip_prefix("ERREUR : "))
        })
    } else {
        None
    };
    json!({"status": status, "error": error})
}

fn state(db: &Connection, export: &Path) -> Result<Value, ErrorBox> {
    let share = super::state(db, unavailable())?;
    let published = if share["enabled"] == true && share["job"]["status"] != "failed" {
        filenames(&export.join("template/iso"))?
    } else {
        Vec::new()
    };
    let mut statement = db.prepare(
        "SELECT j.id, i.value->>'name', i.value->>'sha256', j.status, j.progress_percent, j.log,
                removal.id, removal.status, removal.log
         FROM init_jobs j JOIN settings i ON i.key=?3 || j.id
         LEFT JOIN init_jobs removal ON removal.id=(
           SELECT MAX(d.id) FROM init_jobs d JOIN settings r ON r.key=?4 || d.id
           WHERE d.job_type=?2 AND r.value=CAST(j.id AS TEXT)
         )
         WHERE j.job_type=?1 ORDER BY j.id DESC",
    )?;
    let images = statement
        .query_map(params![IMPORT, REMOVE, IMAGE_KEY, REMOVE_KEY], |row| {
            let id: i64 = row.get(0)?;
            let name: String = row.get(1)?;
            let mut image = job(row.get(3)?, row.get(5)?);
            image["id"] = json!(id.to_string());
            image["filename"] = json!(format!("iso-{id}-{name}"));
            image["sha256"] = json!(row.get::<_, String>(2)?);
            image["progress"] = json!(row.get::<_, u8>(4)?);
            if let Some(id) = row.get::<_, Option<i64>>(6)? {
                let mut removal = job(row.get(7)?, row.get(8)?);
                removal["id"] = json!(id.to_string());
                image["removal"] = removal;
            } else {
                image["removal"] = Value::Null;
            }
            Ok(image)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"share": share, "images": images, "published": published}))
}

fn filenames(path: &Path) -> std::io::Result<Vec<String>> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            if let Some(name) = entry
                .file_name()
                .to_str()
                .filter(|name| name.ends_with(".iso"))
            {
                names.push(name.to_owned());
            }
        }
    }
    names.sort_unstable();
    Ok(names)
}

fn valid_name(name: &str) -> bool {
    name.strip_suffix(".iso").is_some_and(|stem| {
        !stem.is_empty()
            && name.len() <= 100
            && !name.contains("..")
            && stem.as_bytes()[0].is_ascii_alphanumeric()
            && stem
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'+'))
    })
}

fn address(url: &str) -> Option<http::Uri> {
    if url.len() > 4096 || url.contains(['#', '\\']) || !url.starts_with("https://") {
        return None;
    }
    let url = url.parse::<http::Uri>().ok()?;
    let valid = url.authority().is_some_and(|host| {
        let plain_host = !host.host().is_empty()
            && host
                .host()
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'));
        plain_host
            && !host.as_str().contains('@')
            && (host.as_str() == host.host() || host.port_u16() == Some(443))
    });
    valid.then_some(url)
}

fn invalid(field: Option<&str>, message: &str) -> Result<Reply, ErrorBox> {
    refused(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request",
        field,
        message,
    )
}

fn import(path: &Path, body: &[u8], unavailable: Option<&str>) -> Result<Reply, ErrorBox> {
    let (mut name, mut url, mut sha256) = (None, None, None);
    for (key, value) in form_urlencoded::parse(body) {
        let field = match key.as_ref() {
            "name" => &mut name,
            "url" => &mut url,
            "sha256" => &mut sha256,
            _ => return invalid(None, "La demande contient un champ inconnu."),
        };
        if field.replace(value).is_some() {
            return invalid(None, "Un champ est répété dans la demande.");
        }
    }
    let Some((url, uri)) = url
        .as_deref()
        .map(str::trim)
        .and_then(|url| address(url).map(|uri| (url, uri)))
    else {
        return invalid(
            Some("url"),
            "Indiquez une adresse HTTPS publique sans identifiants.",
        );
    };
    let filename = uri.path().rsplit('/').next().unwrap_or_default();
    let default_name = percent_encoding::percent_decode_str(filename)
        .decode_utf8()
        .ok();
    let name = name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            default_name
                .as_deref()
                .filter(|name| valid_name(name))
                .unwrap_or("image.iso")
        });
    if !valid_name(name) {
        return invalid(
            Some("name"),
            "Indiquez un nom de fichier .iso sans espace, par exemple alpine-virt.iso.",
        );
    }
    let Some(sha256) = sha256
        .as_deref()
        .map(str::trim)
        .filter(|sha| sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_hexdigit()))
    else {
        return invalid(
            Some("sha256"),
            "Indiquez les 64 caractères de l’empreinte SHA-256 de l’ISO.",
        );
    };
    if let Some(reason) = unavailable {
        return refused(StatusCode::CONFLICT, "nfs_unavailable", None, reason);
    }
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let sha256 = sha256.to_ascii_lowercase();
    let duplicate: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM init_jobs j JOIN settings i ON i.key=?2 || j.id
         WHERE j.job_type=?1 AND j.status IN ('pending','running','success') AND i.value->>'sha256'=?3)",
        params![IMPORT, IMAGE_KEY, sha256], |row| row.get(0),
    )?;
    if duplicate {
        return refused(
            StatusCode::CONFLICT,
            "duplicate_iso",
            Some("sha256"),
            "Cette image est déjà présente ou en cours de téléchargement.",
        );
    }
    let id: i64 = tx.query_row(
        "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending','Téléchargement de l’ISO') RETURNING id",
        [IMPORT], |row| row.get(0),
    )?;
    store(
        &tx,
        &format!("{IMAGE_KEY}{id}"),
        &json!({"name": name, "url": url, "sha256": sha256}).to_string(),
    )?;
    tx.commit()?;
    json_reply(StatusCode::ACCEPTED, json!({"id": id.to_string()}))
}

fn delete(path: &Path, body: &[u8]) -> Result<Reply, ErrorBox> {
    let fields = form_urlencoded::parse(body).collect::<Vec<_>>();
    let [(key, value)] = fields.as_slice() else {
        return invalid(Some("id"), "Indiquez une image à retirer.");
    };
    let Some(id) = value
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && key == "id")
    else {
        return invalid(Some("id"), "Identifiant d’image invalide.");
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let status: Option<String> = tx.query_row(
        "SELECT j.status FROM init_jobs j JOIN settings i ON i.key=?2 || j.id WHERE j.job_type=?1 AND j.id=?3",
        params![IMPORT, IMAGE_KEY, id], |row| row.get(0),
    ).optional()?;
    match status.as_deref() {
        None => {
            return refused(
                StatusCode::NOT_FOUND,
                "iso_not_found",
                None,
                "Image introuvable.",
            )
        }
        Some("running") => {
            return refused(
                StatusCode::CONFLICT,
                "iso_busy",
                None,
                "Le téléchargement de cette image est en cours.",
            )
        }
        Some("pending") => {
            tx.execute("UPDATE init_jobs SET status='skipped',ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1", [id])?;
        }
        Some(_) => {}
    }
    let existing: Option<i64> = tx
        .query_row(
            "SELECT j.id FROM init_jobs j JOIN settings r ON r.key=?2 || j.id
         WHERE j.job_type=?1 AND j.status IN ('pending','running') AND r.value=?3 LIMIT 1",
            params![REMOVE, REMOVE_KEY, id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let job = if let Some(job) = existing {
        job
    } else {
        let job: i64 = tx.query_row(
            "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending','Retrait de l’ISO') RETURNING id",
            [REMOVE], |row| row.get(0),
        )?;
        store(&tx, &format!("{REMOVE_KEY}{job}"), &id.to_string())?;
        job
    };
    tx.commit()?;
    json_reply(StatusCode::ACCEPTED, json!({"id": job.to_string()}))
}

#[cfg(test)]
mod tests;
