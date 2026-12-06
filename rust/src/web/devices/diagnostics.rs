// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    connect, device_operations, escape, page, plain, redirect, setting, Device, ErrorBox, Reply,
};
use crate::pxe::{log_event, set_machine_status};
use crate::web::ui::ConsoleSection;
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
    path::Path,
};

pub(super) enum Route {
    Start,
    Cancel,
    After,
}

pub(super) const TEST_MODES: &[(&str, &str)] = &[
    ("smart_short", "Test SMART court"),
    ("smart_long", "Test SMART long"),
    ("badblocks_quick_ro", "Lecture de la surface"),
    ("badblocks_long_ro", "Lecture approfondie de la surface"),
    ("badblocks_fixed_rw", "Écriture avec motif fixe"),
    ("badblocks_quick_rw", "Écriture avec motif aléatoire"),
    ("badblocks_long_rw", "Écriture avec plusieurs motifs"),
];

pub(in crate::web) fn mode_label(mode: &str) -> &str {
    TEST_MODES
        .iter()
        .find(|(key, _)| *key == mode)
        .map_or(mode, |(_, label)| *label)
}

pub(super) fn form(device: &Device, id: i64, destructive: bool) -> Result<Reply, ErrorBox> {
    let mut disks = device
        .disks()
        .filter(|(_, _, proof)| proof["kind"] == "serial")
        .peekable();
    let title = "Diagnostic des disques";
    if disks.peek().is_none() {
        return Ok(page(
            ConsoleSection::Devices,
            title,
            "<p>Aucun disque avec un numéro de série unique. Relancez l’inventaire.</p>",
        ));
    }
    let mut html = format!(
        r#"<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/disktest"><fieldset class="form-stack"><legend>Disques vérifiés</legend><p>Choisissez le test à exécuter sur chaque disque.</p>"#
    );
    for (path, serial, _) in disks {
        html.push_str("<label>");
        escape(&mut html, &format!("{path} · {serial}"));
        html.push_str(r#" <select name="mode:"#);
        escape(&mut html, &format!("{path}:{serial}"));
        html.push_str(r#""><option value="">Aucun test</option>"#);
        for (value, label) in TEST_MODES
            .iter()
            .filter(|(mode, _)| destructive || !mode.ends_with("_rw"))
        {
            write!(html, r#"<option value="{value}">{label}</option>"#)?;
        }
        html.push_str("</select></label>");
    }
    html.push_str(r#"</fieldset><label>Exécution <select name="parallel"><option value="">Séquentielle</option><option value="1">En parallèle</option></select></label>
<label>Action après le test <select name="post_action"><option value="">Automatique</option><option value="reboot">Redémarrer</option>
<option value="poweroff">Arrêter</option><option value="wait">Attendre</option></select></label>"#);
    if destructive {
        html.push_str(r#"<label>Les tests en écriture effacent les disques choisis. Saisissez DETRUIRE pour les confirmer. <input name="confirm" autocomplete="off"></label>"#);
    }
    html.push_str(
        r#"<div class="form-actions"><button>Programmer les tests</button></div></form>"#,
    );
    Ok(page(ConsoleSection::Devices, title, &html))
}

pub(super) fn writes(data: &[u8]) -> bool {
    form_urlencoded::parse(data)
        .any(|(key, value)| (key == "mode" || key.starts_with("mode:")) && value.ends_with("_rw"))
}

pub(super) fn submit(
    route: &Route,
    path: &Path,
    id: i64,
    form: &[u8],
    username: &str,
) -> Result<Reply, ErrorBox> {
    let mut fields = BTreeMap::new();
    let mut selections = BTreeMap::new();
    for (key, value) in form_urlencoded::parse(form) {
        if matches!(route, Route::Start) && key.starts_with("mode:") {
            if selections.insert(key.into_owned(), value).is_some() {
                return Ok(bad("Sélection de disques invalide\n"));
            }
        } else if !matches!(
            key.as_ref(),
            "disk" | "mode" | "confirm" | "post_action" | "parallel"
        ) || fields.insert(key, value).is_some()
        {
            return Ok(bad("Formulaire de diagnostic invalide
"));
        }
    }
    let field = |name| {
        fields
            .get(name)
            .map(|value| value.as_ref())
            .unwrap_or_default()
    };
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(plain(
            StatusCode::NOT_FOUND,
            "Appareil introuvable
",
        ));
    };
    let after = field("post_action");
    let task = match route {
        Route::Start => {
            let selected: Vec<_> = if selections.is_empty() {
                vec![(field("disk"), field("mode"))]
            } else {
                if fields.contains_key("disk") || fields.contains_key("mode") {
                    return Ok(bad(
                        "Le diagnostic doit utiliser un seul format de sélection\n",
                    ));
                }
                selections
                    .iter()
                    .filter(|(_, value)| !value.is_empty())
                    .map(|(key, value)| (&key[5..], value.as_ref()))
                    .collect()
            };
            let writing = selected.iter().any(|(_, mode)| mode.ends_with("_rw"));
            if selected.is_empty()
                || selected
                    .iter()
                    .any(|(_, mode)| !TEST_MODES.iter().any(|(option, _)| option == mode))
                || !matches!(after, "" | "wait" | "reboot" | "poweroff")
                || !matches!(field("parallel"), "" | "1")
                || writing && field("confirm") != "DETRUIRE"
            {
                return Ok(bad("Vérifiez le mode et la confirmation du test
"));
            }
            if setting(&tx, "pxe_enabled")? != "on"
                || device.rescue
                || device_operations::running(&device.status)
                || device_operations::busy(&tx, id, false)?
            {
                return Ok(busy());
            }
            let mut specs = Vec::new();
            let mut paths = HashSet::new();
            for (disk, mode) in selected {
                let Some((report, proof)) = device.serial_target(disk) else {
                    return Ok(busy());
                };
                if !paths.insert(report) {
                    return Ok(bad("Un disque ne peut être sélectionné qu’une fois\n"));
                }
                specs.push(json!({"disk":report,"mode":mode,"identity":proof}));
            }
            let in_session: bool = tx.query_row(
                "SELECT COALESCE(julianday(awaiting_action_until)>julianday('now','+60 seconds'),0)
                 FROM machines WHERE id=?1",
                [id],
                |row| row.get(0),
            )?;
            let after = match after {
                "" if in_session => "wait",
                "" if !writing && matches!(device.status.as_str(), "installed" | "provisioned") => {
                    "reboot"
                }
                "" => "poweroff",
                "wait" if !in_session => {
                    return Ok(bad(
                        "L’appareil doit être en attente pour reprendre la session
",
                    ))
                }
                value => value,
            };
            let token = crate::random_hex::<32>()?;
            tx.execute(
                "INSERT INTO actions(machine_id,type,status,token,created_by)
                        VALUES(?1,'disktest','pending',?2,?3)",
                params![id, token, username],
            )?;
            let action = tx.last_insert_rowid();
            let parallel = field("parallel") == "1" && specs.len() > 1;
            tx.execute("INSERT INTO disk_tests(machine_id,jobs_json,job_status,post_action,action_id,started_at,in_session,parallel)
                        VALUES(?1,?2,'pending',?3,?4,CURRENT_TIMESTAMP,?5,?6)",
                       params![id,serde_json::to_string(&specs)?,after,action,in_session,parallel])?;
            set_machine_status(&tx, id, &device.status, "testing")?;
            if !in_session {
                tx.execute("INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending','Redémarrage pour diagnostic')",
                           [format!("action:reboot:{action}")])?;
            }
            log_event(
                &tx,
                id,
                "action",
                "Diagnostic des disques demandé",
                None,
                Some(action),
            )?;
            format!("/tasks/{action}")
        }
        Route::Cancel | Route::After => {
            let test = tx
                .query_row(
                    "SELECT id,in_session,action_id FROM disk_tests WHERE machine_id=?1
                      AND job_status IN ('pending','running') ORDER BY id DESC LIMIT 1",
                    [id],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)? == 1,
                            row.get::<_, Option<i64>>(2)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((test, in_session, action)) = test {
                if matches!(route, Route::After) {
                    if !matches!(after, "wait" | "reboot" | "poweroff")
                        || after == "wait" && !in_session
                    {
                        return Ok(bad("Action de fin invalide
"));
                    }
                    tx.execute(
                        "UPDATE disk_tests SET post_action=?2 WHERE id=?1",
                        params![test, after],
                    )?;
                } else {
                    cancel(&tx, id, test, in_session, action, &device)?;
                }
            }
            format!("/admin/inventaire/{id}")
        }
    };
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, task))
}

fn cancel(
    db: &Connection,
    id: i64,
    test: i64,
    in_session: bool,
    action: Option<i64>,
    device: &Device,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE disk_tests SET job_status='aborted',ended_at=CURRENT_TIMESTAMP WHERE id=?1",
        [test],
    )?;
    if let Some(action) = action {
        db.execute("UPDATE actions SET status='cancelled',ended_at=CURRENT_TIMESTAMP WHERE id=?1 AND machine_id=?2",
                   params![action,id])?;
        db.execute("UPDATE init_jobs SET status='failed',ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP
                   WHERE job_type=?1 AND status='pending'",[format!("action:reboot:{action}")])?;
    }
    if let Some((pending, _)) = crate::pxe::disk_test::deferred_installation(db, id)? {
        crate::install::cancel_pending(db, pending)?;
    }
    set_machine_status(db, id, &device.status, "discovered")?;
    db.execute(
        "UPDATE machines SET next_action=NULL, awaiting_action_until=CASE WHEN ?2
              THEN datetime('now',?3 || ' minutes') END WHERE id=?1",
        params![id, in_session, crate::discovery::wait_minutes(db)?],
    )?;
    log_event(
        db,
        id,
        "action",
        "Suivi du test annulé. L’agent recevra l’arrêt au prochain contact.",
        None,
        action,
    )
}

fn bad(message: &'static str) -> Reply {
    plain(StatusCode::UNPROCESSABLE_ENTITY, message)
}
fn busy() -> Reply {
    plain(
        StatusCode::CONFLICT,
        "Appareil occupé ou disque indisponible. Vérifiez l’inventaire.\n",
    )
}
