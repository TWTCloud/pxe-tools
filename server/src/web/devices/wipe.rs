// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    connect, device_operations, escape, page, redirect, setting, Device, ErrorBox, Refusal, Reply,
    DISK_CHANGED,
};
use crate::pxe::{log_event, set_machine_status};
use crate::web::ui::{copy_word, ConsoleSection};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt::Write,
    path::Path,
};

pub(in crate::web) const NO_DISK: &str =
    "Aucun disque avec un numéro de série vérifié. Relancez la découverte pour mettre à jour l’inventaire.";

#[derive(Default)]
struct Selection<'a> {
    targets: Vec<Cow<'a, str>>,
    modes: HashMap<String, Cow<'a, str>>,
    after: Option<Cow<'a, str>>,
}

impl Selection<'_> {
    fn after(&self) -> &str {
        self.after.as_deref().unwrap_or("poweroff")
    }
}

fn parse(data: &[u8]) -> Option<(Selection<'_>, bool)> {
    let mut selection = Selection::default();
    let mut confirmed = None;
    for (key, value) in form_urlencoded::parse(data) {
        match key.as_ref() {
            "targets[]" if selection.targets.len() < 64 => selection.targets.push(value),
            "post_action" if selection.after.is_none() => selection.after = Some(value),
            "confirm" if confirmed.is_none() => confirmed = Some(value == "EFFACER"),
            field if field.starts_with("mode[") && field.ends_with(']') => {
                if selection
                    .modes
                    .insert(field[5..field.len() - 1].to_owned(), value)
                    .is_some()
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some((selection, confirmed == Some(true)))
}

pub(super) fn form(device: &Device, id: i64) -> Result<Reply, ErrorBox> {
    render(device, id, &Selection::default(), None)
}

pub(super) fn missing() -> Reply {
    let mut response = page(
        ConsoleSection::Devices,
        "Appareil introuvable",
        r#"<section class="panel panel--form form-stack">
<p class="profile-feedback profile-feedback--error" role="alert">Cette fiche n’est plus disponible dans l’inventaire.</p>
<div class="form-actions"><a class="button button--quiet" href="/admin/inventaire">Revenir à l’inventaire</a></div>
</section>"#,
    );
    *response.status_mut() = StatusCode::NOT_FOUND;
    response
}

fn render(
    device: &Device,
    id: i64,
    selection: &Selection<'_>,
    problem: Option<(StatusCode, &str)>,
) -> Result<Reply, ErrorBox> {
    let mut html = format!(
        r#"<nav class="page-links"><a href="/admin/inventaire/{id}">Retour à la fiche</a></nav>
<section class="panel panel--form form-stack">"#
    );
    if let Some((_, message)) = problem {
        html.push_str(r#"<p id="wipe-error" class="profile-feedback profile-feedback--error wipe-feedback" role="alert" tabindex="-1" autofocus>"#);
        escape(&mut html, message);
        html.push_str("</p>");
    }
    let mut disks = device.serial_disks().peekable();
    if disks.peek().is_some() {
        html.push_str("<p>L’effacement détruit les données des disques sélectionnés.</p>");
        let described = if problem.is_some() {
            r#" aria-describedby="wipe-error""#
        } else {
            ""
        };
        write!(
            html,
            r#"<form class="form-stack" method="post" action="/admin/inventaire/{id}/wipe-disks"{described}>
<fieldset class="form-stack"><legend>Disques à effacer</legend>"#
        )?;
        for (index, (path, serial)) in disks.enumerate() {
            let target = format!("{path}:{serial}");
            html.push_str(r#"<div class="panel-grid"><label class="check-label"><input type="checkbox" name="targets[]" value=""#);
            escape(&mut html, &target);
            let checked = if selection
                .targets
                .iter()
                .any(|value| value == target.as_str())
            {
                " checked"
            } else {
                ""
            };
            write!(html, r#""{checked}><span>"#)?;
            escape(&mut html, &path);
            html.push_str(" · ");
            escape(&mut html, &serial);
            write!(
                html,
                r#"</span></label><div class="field"><label for="wipe-mode-{index}">Mode d’effacement</label>
<select id="wipe-mode-{index}" aria-describedby="wipe-mode-help-{index}" name="mode["#
            )?;
            escape(&mut html, &path);
            let full = if selection
                .modes
                .get(&path)
                .is_some_and(|mode| mode == "full")
            {
                " selected"
            } else {
                ""
            };
            write!(
                html,
                r#"]"><option value="partial">Partiel</option><option value="full"{full}>Complet</option></select>
<small id="wipe-mode-help-{index}">Le mode partiel écrase le début et la fin du disque. Le mode complet écrase tout le disque et prend plus de temps.</small></div></div>"#
            )?;
        }
        let reboot = if selection.after() == "reboot" {
            " selected"
        } else {
            ""
        };
        write!(
            html,
            r#"</fieldset>
<div class="field"><label for="wipe-after">Après l’effacement</label><select id="wipe-after" name="post_action">
<option value="poweroff">Arrêter</option><option value="reboot"{reboot}>Redémarrer</option></select></div>
<div class="field"><label for="wipe-confirm">Saisissez {} pour confirmer</label>
<input id="wipe-confirm" name="confirm" autocomplete="off" spellcheck="false" required></div>
<div class="form-actions"><button type="submit" class="button--danger">Programmer l’effacement</button></div></form>"#,
            copy_word("EFFACER")
        )?;
    } else {
        write!(html, "<p>{NO_DISK}</p>")?;
    }
    html.push_str("</section>");
    let mut response = page(ConsoleSection::Devices, "Effacer les disques", &html);
    if let Some((status, _)) = problem {
        *response.status_mut() = status;
    }
    Ok(response)
}

pub(in crate::web) fn refusal(
    db: &Connection,
    id: i64,
    device: &Device,
) -> rusqlite::Result<Option<&'static str>> {
    Ok(if setting(db, "pxe_enabled")? != "on" {
        Some("Le serveur PXE est désactivé. Activez-le avant de programmer un effacement.")
    } else if device.rescue {
        Some("L’appareil est en mode secours. Quittez ce mode avant de programmer un effacement.")
    } else if device_operations::running(&device.status) || device_operations::busy(db, id, false)?
    {
        Some("Une opération est déjà en cours pour cet appareil. Attendez qu’elle se termine.")
    } else {
        None
    })
}

pub(super) fn submit(path: &Path, id: i64, data: &[u8], username: &str) -> Result<Reply, ErrorBox> {
    let request = parse(data);
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let readable = request.is_some();
    let (mut selection, confirmed) = request.unwrap_or_default();
    let outcome = if readable {
        // Le formulaire range les modes par chemin ; un numéro de série peut contenir « : ».
        let mode = |target: &str| {
            let (path, _) = target.split_once(':')?;
            selection.modes.get(path).map(Cow::as_ref)
        };
        let targets: Vec<_> = selection
            .targets
            .iter()
            .map(|target| (target.as_ref(), mode(target).unwrap_or_default()))
            .collect();
        start(&mut db, id, &targets, confirmed, selection.after(), username)?
    } else {
        Err(Refusal::invalid(
            "",
            "Le formulaire n’a pas pu être lu. Sélectionnez à nouveau les disques.",
        ))
    };
    let refusal = match outcome {
        Ok(action) => return Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}"))),
        Err(refusal) => refusal,
    };
    let Some(device) = Device::get(&db, id)? else {
        return Ok(missing());
    };
    if refusal.code == DISK_CHANGED {
        selection.targets.clear();
        selection.modes.clear();
    }
    render(&device, id, &selection, Some((refusal.status, &refusal.message)))
}

/// Programme l’effacement de chaque disque, `chemin:numéro de série`, selon son mode, et rend le
/// numéro de l’action.
pub(in crate::web) fn start(
    db: &mut Connection,
    id: i64,
    targets: &[(&str, &str)],
    confirmed: bool,
    after: &str,
    username: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let problem = if targets.is_empty() {
        Some(Refusal::invalid(
            "targets",
            "Sélectionnez au moins un disque à effacer.",
        ))
    } else if !confirmed {
        Some(Refusal::unconfirmed(
            "Saisissez EFFACER en majuscules pour confirmer.",
        ))
    } else if !matches!(after, "poweroff" | "reboot") {
        Some(Refusal::invalid(
            "post_action",
            "Choisissez ce que l’appareil doit faire après l’effacement.",
        ))
    } else {
        None
    };
    if let Some(problem) = problem {
        return Ok(Err(problem));
    }

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    if let Some(conflict) = refusal(&tx, id, &device)? {
        return Ok(Err(Refusal::conflict("", conflict)));
    }
    let mut chosen = Vec::new();
    let mut used = HashSet::new();
    for (selected, mode) in targets {
        let Some((name, proof)) = device
            .serial_target(selected)
            .filter(|(name, _)| used.insert(*name))
        else {
            return Ok(Err(Refusal::disk_changed(
                "Un disque sélectionné a changé ou figure plusieurs fois. Vérifiez les numéros de série et sélectionnez à nouveau les disques.",
            )));
        };
        if !matches!(*mode, "partial" | "full") {
            return Ok(Err(Refusal::invalid(
                "targets",
                "Choisissez un mode d’effacement pour chaque disque sélectionné.",
            )));
        }
        chosen.push(json!({"name":name,"mode":mode,"identity":proof}));
    }
    let token = crate::random_hex::<32>()?;
    tx.execute("INSERT INTO actions(machine_id,type,status,token,created_by) VALUES(?1,'wipe_only','pending',?2,?3)",
               params![id,token,username])?;
    let action = tx.last_insert_rowid();
    track(&tx, id, action, &chosen, after, None)?;
    set_machine_status(&tx, id, &device.status, "wiping")?;
    let queued = tx.execute(
        "UPDATE machines SET next_action='reboot' WHERE id=?1
                          AND julianday(awaiting_action_until)>julianday('now')",
        [id],
    )?;
    if queued == 0 {
        tx.execute("INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending','Redémarrage pour effacement')",
                   [format!("action:reboot:{action}")])?;
    }
    log_event(&tx, id, "action", "Effacement demandé", None, Some(action))?;
    tx.commit()?;
    Ok(Ok(action))
}

pub(super) fn track(
    db: &Connection,
    id: i64,
    action: i64,
    disks: &[Value],
    after: &str,
    chain: Option<&Value>,
) -> rusqlite::Result<()> {
    let mut kinds = disks
        .iter()
        .map(|disk| disk["mode"].as_str().unwrap_or_default());
    let first = kinds.next().unwrap_or_default();
    let aggregate = if kinds.any(|mode| mode != first) {
        "mixed"
    } else {
        first
    };
    db.execute("INSERT INTO wipes(machine_id,disks_json,wipe_mode,wipe_status,post_action,action_id,started_at,chain_install_config_json)
                VALUES(?1,?2,?3,'pending',?4,?5,CURRENT_TIMESTAMP,?6)",
               params![id,json!(disks).to_string(),aggregate,after,action,chain.map(Value::to_string)])?;
    Ok(())
}
