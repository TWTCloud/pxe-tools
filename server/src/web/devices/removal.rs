// SPDX-License-Identifier: LGPL-3.0-only

use super::{page, plain, redirect, ErrorBox, Reply};
use crate::pxe::{card_macs, owners_of_mac};
use crate::web::ui::ConsoleSection;
use crate::{connect, menu_store::Menus};
use hyper::{Method, StatusCode};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) fn requested(method: &Method, form: &[u8]) -> bool {
    *method == Method::DELETE
        || form_urlencoded::parse(form).any(|(name, value)| name == "_method" && value == "DELETE")
}

pub(super) fn remove(
    path: &Path,
    id: i64,
    method: &Method,
    form: &[u8],
) -> Result<Reply, ErrorBox> {
    if *method != Method::DELETE {
        let fields = form_urlencoded::parse(form).collect::<Vec<_>>();
        if fields.len() != 2
            || !fields
                .iter()
                .any(|(name, value)| name == "_method" && value == "DELETE")
            || !fields
                .iter()
                .any(|(name, value)| name == "confirm" && value == "SUPPRIMER")
        {
            return Ok(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Confirmez la suppression\n",
            ));
        }
    }
    Ok(match remove_selected(path, &[id], Menus::lock_configured) {
        Some(_) => redirect(StatusCode::SEE_OTHER, "/admin/inventaire"),
        None => conflict(),
    })
}

pub(super) fn bulk(path: &Path, form: &[u8]) -> Result<Reply, ErrorBox> {
    let mut ids = Vec::new();
    let mut confirmed = false;
    let invalid = || {
        plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Sélection et confirmation requises\n",
        )
    };
    for (key, value) in form_urlencoded::parse(form) {
        match key.as_ref() {
            "machine_ids" | "machine_ids[]" => {
                let Ok(id) = value.parse::<i64>() else {
                    return Ok(invalid());
                };
                if id <= 0 {
                    return Ok(invalid());
                }
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            "confirm" if !confirmed && value == "SUPPRIMER" => confirmed = true,
            _ => return Ok(invalid()),
        }
    }
    if !confirmed || ids.is_empty() || ids.len() > 100 {
        return Ok(invalid());
    }
    Ok(match remove_selected(path, &ids, Menus::lock_configured) {
        Some(result) => page(
            ConsoleSection::Devices,
            "Suppression par lots",
            &format!(
                r#"<p>{} appareil(s) supprimé(s), dont {} en cours d’opération. {} appareil(s) déjà absent(s).</p><a href="/admin/inventaire">Revenir à l’inventaire</a>"#,
                result.deleted,
                result.active,
                ids.len() - result.deleted,
            ),
        ),
        None => conflict(),
    })
}

pub(in crate::web) struct Removal {
    pub(in crate::web) deleted: usize,
    pub(in crate::web) active: usize,
}

pub(super) fn in_progress(status: &str) -> bool {
    matches!(status, "wiping" | "installing" | "inventorying" | "testing")
}

fn conflict() -> Reply {
    plain(
        StatusCode::CONFLICT,
        "Suppression des appareils interrompue\n",
    )
}

/// Rend `None`, après en avoir écrit la cause dans le journal, si la suppression échoue.
/// `lock` : les vrais dossiers de menus appartiennent à root, les tests n’en ont pas.
pub(in crate::web) fn remove_selected(
    path: &Path,
    ids: &[i64],
    lock: fn() -> io::Result<Vec<Menus>>,
) -> Option<Removal> {
    try_remove(path, ids, lock)
        .inspect_err(|error| eprintln!("Rust PXE device removal: {error}"))
        .ok()
}

fn try_remove(
    path: &Path,
    ids: &[i64],
    lock: fn() -> io::Result<Vec<Menus>>,
) -> Result<Removal, ErrorBox> {
    let menus = lock()?;
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut targets = Vec::new();
    let mut result = Removal {
        deleted: 0,
        active: 0,
    };
    for id in ids {
        let device = tx
            .query_row("SELECT mac,status FROM machines WHERE id=?1", [id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .optional()?;
        let Some((mac, status)) = device else {
            continue;
        };
        for card in menu_macs(&tx, *id, &mac)? {
            for menu in &menus {
                targets.push(menu.path_for(&card)?);
            }
        }
        if tx.execute(
            "DELETE FROM machines WHERE id=?1 AND mac=?2",
            params![id, mac],
        )? != 1
        {
            return Err("Appareil modifié pendant la suppression".into());
        }
        result.deleted += 1;
        if in_progress(&status) {
            result.active += 1;
        }
    }
    commit_with_menus(&targets, || {
        tx.commit()?;
        Ok(())
    })?;
    Ok(result)
}

// La MAC de la fiche et les cartes relevées que seul cet appareil porte : le menu d’une carte
// partagée avec un autre reste en place.
fn menu_macs(db: &Connection, id: i64, mac: &str) -> rusqlite::Result<Vec<String>> {
    let inventory = db.query_row(
        "SELECT inventory_json FROM machines WHERE id=?1",
        [id],
        |row| row.get::<_, Option<String>>(0),
    )?;
    let mut macs = vec![mac.to_owned()];
    for card in card_macs(inventory.as_deref()) {
        if !macs.contains(&card) && owners_of_mac(db, &card)? == [id] {
            macs.push(card);
        }
    }
    Ok(macs)
}

fn stage(target: &Path) -> Result<Option<PathBuf>, ErrorBox> {
    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if !meta.is_file() && !meta.is_symlink() {
                return Err("Type de fichier de menu inattendu".into());
            }
            let temporary =
                target.with_extension(format!("pending-delete-{}", crate::random_hex::<16>()?));
            if temporary.symlink_metadata().is_ok() {
                return Err("Nom temporaire du menu déjà présent".into());
            }
            fs::rename(target, &temporary)?;
            Ok(Some(temporary))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn commit_with_menus(
    targets: &[PathBuf],
    commit: impl FnOnce() -> Result<(), ErrorBox>,
) -> Result<(), ErrorBox> {
    let mut saved = Vec::new();
    let mut result = (|| {
        for target in targets {
            if let Some(temporary) = stage(target)? {
                saved.push((target, temporary));
            }
        }
        commit()
    })();
    for (target, temporary) in saved {
        if result.is_ok() {
            if let Err(error) = fs::remove_file(&temporary) {
                eprintln!(
                    "Rust PXE retained a detached menu at {}: {error}",
                    temporary.display()
                );
            }
        } else if target.symlink_metadata().is_ok() || fs::rename(&temporary, target).is_err() {
            eprintln!(
                "Restauration manuelle nécessaire depuis {}",
                temporary.display()
            );
            result = Err("Échec de la restauration d’un menu PXE".into());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_cards_of_the_removed_device_lose_their_menu() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            r#"INSERT INTO machines(id,mac,inventory_json) VALUES
               (1,'02:00:00:00:00:01','{"interfaces":[{"mac":"02:00:00:00:00:01"},
                 {"mac":"02:00:00:00:00:02"},{"mac":"02:00:00:00:00:03"},{"mac":"02:00:00:00:00:04"}]}'),
               (2,'02:00:00:00:00:03','{"interfaces":[{"mac":"02:00:00:00:00:04"}]}');"#,
        )
        .unwrap();

        assert_eq!(
            menu_macs(&db, 1, "02:00:00:00:00:01").unwrap(),
            ["02:00:00:00:00:01", "02:00:00:00:00:02"]
        );
    }
}
