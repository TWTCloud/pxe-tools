// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    admin::{escape, DEVICE_STATES},
    bytes,
    devices::{Draft, Refusal},
    plain,
    setup::redirect,
    ErrorBox, Reply,
};
use crate::{connect, pxe::array_values};
use hyper::{Method, Response, StatusCode};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior};
use serde_json::Value;
use std::{fmt::Write, path::Path};

pub(super) fn form(db: &Connection, id: i64, output: &mut String, draft: &Draft) -> Result<(), ErrorBox> {
    let (notes, boot, local, status, inventory): (Option<String>, String, String, String, Option<String>) = db.query_row(
        "SELECT notes,boot_mode,local_boot_source,status,inventory_json FROM machines WHERE id=?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    )?;
    write!(output, "<h2>Notes</h2><form method=\"post\" action=\"/admin/inventaire/{id}\"><input type=\"hidden\" name=\"_method\" value=\"PUT\"><label>Notes <textarea name=\"notes\"{}>", draft.attributes("notes", ""))?;
    escape(output, draft.value("notes", notes.as_deref().unwrap_or_default()));
    output.push_str("</textarea></label>");
    draft.problem(output, "notes");
    output.push_str("<button>Enregistrer les notes</button></form>");
    write!(output, "<h2>Démarrage</h2><form method=\"post\" action=\"/admin/inventaire/{id}\"><input type=\"hidden\" name=\"_method\" value=\"PUT\"><label>Protocole <select name=\"boot_mode\"{}>", draft.attributes("boot_mode", ""))?;
    let boot_choice = draft.value("boot_mode", &boot);
    option(output, "http", "HTTP", boot_choice)?;
    option(output, "tftp", "TFTP", boot_choice)?;
    output.push_str("</select></label>");
    draft.problem(output, "boot_mode");
    write!(output, "<label>Démarrage local <select name=\"local_boot_source\"{}>", draft.attributes("local_boot_source", ""))?;
    let local_choice = draft.value("local_boot_source", &local);
    option(output, "none", "Désactivé", local_choice)?;
    option(output, "manual", "Activé manuellement", local_choice)?;
    if local == "pxe" {
        option(output, "pxe", "Activé après installation PXE", local_choice)?;
    }
    output.push_str("</select></label>");
    if let Some(hint) = inventory.as_deref().and_then(boot_hint) {
        output.push_str("<small>");
        escape(output, &hint);
        output.push_str("</small>");
    }
    draft.problem(output, "local_boot_source");
    output.push_str("<button>Enregistrer le démarrage</button></form>");
    let open = if draft.attributes("status", "").is_empty() { "" } else { " open" };
    write!(output, "<details id=\"settings\"{open}><summary>Corriger le suivi</summary><p>Cette action clôture le suivi des opérations actives. Elle ne garantit aucun arrêt à distance.</p><form method=\"post\" action=\"/admin/inventaire/{id}/status\"><label>État <select name=\"status\"{}>", draft.attributes("status", ""))?;
    let status_choice = draft.value("status", &status);
    for &(value, label) in DEVICE_STATES {
        option(output, value, label, status_choice)?;
    }
    output.push_str("</select></label>");
    draft.problem(output, "status");
    output.push_str("<button>Corriger le suivi</button></form></details>");
    Ok(())
}

// Ce que l’inventaire a aperçu sur les disques : une aide à la décision, jamais une activation.
pub(super) fn boot_hint(inventory: &str) -> Option<String> {
    let inventory: Value = serde_json::from_str(inventory).ok()?;
    let probe = &inventory["boot_probe"];
    let found: Vec<_> = array_values(&probe["candidates"])
        .filter_map(|candidate| {
            let kind = match candidate["kind"].as_str()? {
                "linux-os" => "système Linux",
                "windows-os" => "Windows",
                "efi-loader" => "chargeur EFI",
                "grub-config" => "configuration GRUB",
                other => other,
            };
            Some(format!("{} ({kind})", candidate["device"].as_str()?))
        })
        .take(8)
        .collect();
    Some(if !found.is_empty() {
        format!("Repéré au dernier inventaire : {}.", found.join(", "))
    } else if probe["available"] == true {
        "Rien repéré au dernier inventaire ; cela ne garantit pas qu’aucun système n’est installé.".into()
    } else {
        "Les partitions n’ont pas été examinées au dernier inventaire.".into()
    })
}

fn option(output: &mut String, value: &str, label: &str, current: &str) -> std::fmt::Result {
    let selected = if current == value { " selected" } else { "" };
    write!(
        output,
        "<option value=\"{value}\"{selected}>{label}</option>"
    )
}

// Des colonnes plutôt qu’une fonction : la liste JSON les lit pour tout le parc en une requête.
pub(super) const PRESENCE: &str =
    "rescue_mode=1 AS rescue,COALESCE(julianday(awaiting_action_until)>julianday('now'),0) AS awaiting,
           CASE WHEN COALESCE(awaiting_action_until,'')='' THEN
             status='discovered' AND COALESCE(inventory_json,'') NOT IN ('','0')
             AND COALESCE(julianday(last_seen_at)<=julianday('now','-1 hour'),0)
           ELSE COALESCE(julianday(awaiting_action_until)<=julianday('now'),0)
             AND status NOT IN ('inventorying','installing','wiping','testing','failed') END AS offline";

pub(super) const NOT_DISCOVERING: &str = "Cet appareil n’attend pas en découverte : démarrez-le par le réseau.";

pub(super) enum Presence {
    Rescue,
    Waiting,
    Offline,
}

impl Presence {
    pub(super) fn read(row: &Row<'_>, status: &str) -> rusqlite::Result<Option<Self>> {
        Ok(if row.get("rescue")? {
            Some(Self::Rescue)
        } else if row.get("awaiting")? && !matches!(status, "installing" | "wiping" | "testing") {
            Some(Self::Waiting)
        } else if row.get("offline")? {
            Some(Self::Offline)
        } else {
            None
        })
    }
}

/// L’appareil attend dans le petit système de découverte, et interroge donc le serveur.
pub(super) fn discovering(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row(
        &format!("SELECT status,{PRESENCE} FROM machines WHERE id=?1"),
        [id],
        |row| {
            let status: String = row.get("status")?;
            Ok(matches!(Presence::read(row, &status)?, Some(Presence::Waiting)))
        },
    )
}

pub(super) fn badge(db: &Connection, id: i64, status: &str) -> Result<Reply, ErrorBox> {
    let presence = db.query_row(
        &format!("SELECT {PRESENCE} FROM machines WHERE id=?1"),
        [id],
        |row| Presence::read(row, status),
    )?;
    let (style, label) = match presence {
        Some(Presence::Rescue) => ("state-rescue", "Mode rescue"),
        Some(Presence::Waiting) => ("state-ready", "En attente après inventaire"),
        Some(Presence::Offline) => ("state-offline", "Hors ligne"),
        None => match status {
            "provisioned" | "installed" => ("state-online", "En ligne"),
            "installing" => ("state-running", "Installation en cours"),
            "wiping" => ("state-running", "Effacement en cours"),
            "testing" => ("state-running", "Tests en cours"),
            "inventorying" => ("state-running", "Inventaire en cours…"),
            "failed" => ("state-offline", "En échec"),
            _ => ("state-ready", "En attente"),
        },
    };
    Ok(Response::builder()
        .header("Content-Type","text/html; charset=utf-8")
        .header("Cache-Control","no-store")
        .body(bytes(format!("<span class=\"status-dot {style}\" aria-hidden=\"true\"></span>\n<strong>{label}</strong>\n")))?)
}

#[derive(Default)]
pub(super) struct Changes {
    pub(super) notes: Option<String>,
    pub(super) boot: Option<String>,
    pub(super) local: Option<String>,
    pub(super) status: Option<String>,
    pub(super) method: Option<String>,
}

impl Changes {
    fn parse(form: &[u8]) -> Option<Self> {
        let mut changes = Self::default();
        for (field, value) in form_urlencoded::parse(form) {
            let target = match field.as_ref() {
                "notes" => &mut changes.notes,
                "boot_mode" => &mut changes.boot,
                "local_boot_source" => &mut changes.local,
                "status" => &mut changes.status,
                "_method" => &mut changes.method,
                // Changing these fields requires the installation form.
                "hostname" | "domain" => continue,
                _ => return None,
            };
            if target.replace(value.into_owned()).is_some() {
                return None;
            }
        }
        Some(changes)
    }
}

// A refusal names the field to correct; the caller shows the device page again.
pub(super) fn update(
    path: &Path,
    id: i64,
    method: &Method,
    form: &[u8],
    force_status: bool,
) -> Result<Result<Reply, Refusal>, ErrorBox> {
    let unreadable = || Refusal::invalid("", "Le formulaire n’a pas pu être lu. Rechargez la fiche puis réessayez.");
    let Some(mut changes) = Changes::parse(form) else {
        return Ok(Err(unreadable()));
    };
    if !force_status && method != Method::PUT && changes.method.as_deref() != Some("PUT") {
        return Ok(Ok(plain(
            StatusCode::METHOD_NOT_ALLOWED,
            "Méthode non autorisée\n",
        )));
    }
    if force_status {
        changes.status = changes.status.map(|status| status.trim().to_owned());
    }
    if force_status && (changes.notes.is_some() || changes.local.is_some() || changes.boot.is_some()) {
        return Ok(Err(unreadable()));
    }
    if let Err(refusal) = apply(path, id, changes, force_status)? {
        return Ok(if refusal.status == StatusCode::NOT_FOUND {
            Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"))
        } else {
            Err(refusal)
        });
    }
    let anchor = if force_status { "#settings" } else { "" };
    Ok(Ok(redirect(
        StatusCode::SEE_OTHER,
        format!("/admin/inventaire/{id}{anchor}"),
    )))
}

pub(super) const UNKNOWN_STATUS: &str = "Choisissez un état de la liste.";

/// `force_status` : une correction est demandée, même vers l’état déjà en place.
pub(super) fn apply(
    path: &Path,
    id: i64,
    changes: Changes,
    force_status: bool,
) -> Result<Result<(), Refusal>, ErrorBox> {
    let requested_status = changes.status.as_deref();
    if (force_status && requested_status.is_none())
        || requested_status
            .is_some_and(|status| !DEVICE_STATES.iter().any(|(value, _)| *value == status))
    {
        return Ok(Err(Refusal::invalid("status", UNKNOWN_STATUS)));
    }
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: Option<(String, String)> = tx
        .query_row(
            "SELECT status,local_boot_source FROM machines WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((status, local)) = current else {
        return Ok(Err(Refusal::missing()));
    };
    let mut render = false;
    if changes.local.as_deref().is_some_and(|source| {
        !(matches!(source, "none" | "manual") || source == "pxe" && local == "pxe")
    }) {
        return Ok(Err(Refusal::invalid(
            "local_boot_source",
            "Ce choix de démarrage local n’est plus proposé. Choisissez Désactivé ou Activé manuellement.",
        )));
    }
    if let Some(source) = changes.local.as_deref().filter(|source| *source != local) {
        let message = match source {
            "manual" => "Démarrage local : activé manuellement par administrateur",
            "none" => "Démarrage local : désactivé",
            _ => unreachable!("validated local boot source"),
        };
        tx.execute(
            "UPDATE machines SET local_boot_source=?1 WHERE id=?2",
            params![source, id],
        )?;
        event(&tx, id, "action", message)?;
        render = true;
    }
    if let Some(target) = requested_status.filter(|requested| *requested != status || force_status)
    {
        correct_status(&tx, id, &status, target)?;
        render = true;
    }
    if let Some(notes) = changes.notes {
        tx.execute(
            "UPDATE machines SET notes=NULLIF(?1,'') WHERE id=?2",
            params![notes, id],
        )?;
    }
    if let Some(boot) = changes.boot {
        let boot = if boot == "tftp" { "tftp" } else { "http" };
        tx.execute(
            "UPDATE machines SET boot_mode=?1 WHERE id=?2",
            params![boot, id],
        )?;
    }
    if render {
        tx.execute(
            "INSERT INTO init_jobs(job_type,status,message)
             SELECT 'bootstrap:render_templates','pending','Régénération des menus PXE par appareil'
             WHERE NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type='bootstrap:render_templates' AND status='pending')",
            [],
        )?;
    }
    tx.commit()?;
    Ok(Ok(()))
}

fn correct_status(db: &Connection, id: i64, current: &str, target: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE init_jobs SET status='failed',message='Clôture administrative : demande en attente annulée.'
         WHERE status='pending' AND (job_type IN ('machine:reboot:'||?1,'machine:shutdown:'||?1,'machine:ansible_redeploy:'||?1)
         OR EXISTS(SELECT 1 FROM actions a WHERE a.machine_id=?1 AND a.status IN ('pending','running')
            AND init_jobs.job_type IN ('action:reboot:'||a.id,'action:ansible_retry:'||a.id,'action:render_postboot:'||a.id)))",
        [id],
    )?;
    let closed = db.execute(
        "UPDATE actions SET status='cancelled',ended_at=CURRENT_TIMESTAMP WHERE machine_id=?1 AND status IN ('pending','running')",
        [id],
    )?;
    for (table, column, states) in [
        ("wipes", "wipe_status", "'pending','running'"),
        (
            "installations",
            "install_status",
            "'pending','running','installing','in_progress'",
        ),
        (
            "discoveries",
            "discovery_status",
            "'pending','running','in_progress'",
        ),
        ("disk_tests", "job_status", "'pending','running'"),
    ] {
        db.execute(&format!("UPDATE {table} SET {column}='aborted',ended_at=CURRENT_TIMESTAMP WHERE machine_id=?1 AND {column} IN ({states})"),[id])?;
    }
    db.execute(
        "UPDATE installations SET ansible_status='aborted' WHERE machine_id=?1 AND ansible_status IN ('pending','running','in_progress')",
        [id],
    )?;
    db.execute(
        "UPDATE machines SET status=?1,next_action=NULL,awaiting_action_until=NULL,
             install_config_json=CASE WHEN json_valid(install_config_json)
                 THEN json_remove(install_config_json,'$.'||?3) ELSE install_config_json END WHERE id=?2",
        params![target, id, crate::install::CLOSED],
    )?;
    if matches!(target,"installing"|"wiping"|"wiped") && db.execute(
        "UPDATE machines SET local_boot_source='none' WHERE id=?1 AND local_boot_source<>'none'",[id],
    )? > 0 {
        event(db,id,"info","Démarrage local désactivé au début de l’opération")?;
    }
    if target != current {
        event(db, id, "info", &format!("Status: {current} → {target}"))?;
    }
    event(db,id,"action",&format!("Correction administrative du suivi : {current} → {target}. {closed} action(s) clôturée(s). Aucun arrêt distant garanti."))
}

fn event(db: &Connection, id: i64, level: &str, message: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO machine_events(machine_id,level,message) VALUES(?1,?2,?3)",
        params![id, level, message],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, html, DatabaseFile};

    #[test]
    fn the_correction_form_names_the_states_like_the_rest_of_the_console() {
        let db = database();
        db.execute_batch("INSERT INTO machines(id,mac,status) VALUES(7,'02:00:00:00:00:07','tested');")
            .unwrap();
        let mut html = String::new();
        form(&db, 7, &mut html, &Draft::default()).unwrap();
        for (value, label) in DEVICE_STATES {
            let selected = if *value == "tested" { " selected" } else { "" };
            let option = format!("<option value=\"{value}\"{selected}>{label}</option>");
            assert!(html.contains(&option), "{option}");
        }
    }

    fn send(path: &str, body: &str) -> (StatusCode, String, Connection) {
        let file = DatabaseFile::new(
            "INSERT INTO users(username,password_hash,is_admin) VALUES('admin','unused',1);
             INSERT INTO machines(id,mac,hostname,status,boot_mode,local_boot_source,notes)
               VALUES(7,'02:00:00:00:00:07','srv-demo','installed','http','manual','Baie 2');",
        );
        let db = file.open();
        let admin = crate::web::access::account(&db, "admin", false).unwrap().unwrap();
        let reply = super::super::devices::route(path)
            .unwrap()
            .serve(&db, &file.0, &Method::POST, Some(body.as_bytes()), &admin, None)
            .unwrap();
        let status = reply.status();
        (status, html(reply), file.open())
    }

    fn select<'a>(page: &'a str, name: &str) -> &'a str {
        let start = page.find(&format!(r#"<select name="{name}""#)).expect("select");
        page[start..].split("</select>").next().unwrap()
    }

    #[test]
    fn the_local_boot_choice_shows_what_the_inventory_saw() {
        for (probe, expected) in [
            (
                r#"{"available":true,"candidates":[{"device":"/dev/sda2","kind":"linux-os"}]}"#,
                "Repéré au dernier inventaire : /dev/sda2 (système Linux).",
            ),
            (r#"{"available":true,"candidates":[]}"#, "Rien repéré au dernier inventaire"),
            (r#"{"available":false}"#, "Les partitions n’ont pas été examinées"),
        ] {
            let found = boot_hint(&format!(r#"{{"boot_probe":{probe}}}"#)).unwrap();

            assert!(found.starts_with(expected), "{found}");
        }
    }

    #[test]
    fn a_refused_boot_choice_comes_back_on_the_device_page() {
        let (status, page, db) = send(
            "/admin/inventaire/7",
            "_method=PUT&boot_mode=tftp&local_boot_source=pxe",
        );

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains("Rien n’a été enregistré. Corrigez le champ signalé ci-dessous."));
        assert!(page.contains("Ce choix de démarrage local n’est plus proposé"));
        assert!(select(&page, "local_boot_source").contains(r#"aria-invalid="true""#));
        assert!(select(&page, "boot_mode").contains(r#"<option value="tftp" selected>"#));
        assert!(page.contains(">Baie 2</textarea>"));
        let saved: String = db.query_row("SELECT boot_mode FROM machines WHERE id=7", [], |row| row.get(0)).unwrap();
        assert_eq!(saved, "http");
    }

    #[test]
    fn a_refused_state_correction_opens_its_section_again() {
        let (status, page, _) = send("/admin/inventaire/7/status", "status=inconnu");

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains(r#"<details id="settings" open>"#));
        assert!(select(&page, "status").contains(r#"aria-invalid="true""#));
        assert!(page.contains("Choisissez un état de la liste."));
    }
}
