// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    connect, device_operations, escape, page, plain, redirect, setting, Device, Draft, ErrorBox,
    Refusal, Reply,
};
use crate::pxe::{array_values, log_event, set_machine_status};
use crate::web::ui::{copy_word, ConsoleSection};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
    path::Path,
};

pub(in crate::web) const NO_DISK: &str =
    "Aucun disque identifiable. Sans numéro de série ni WWID, un disque n’est accepté que s’il est le seul de la machine. Relancez l’inventaire.";

pub(in crate::web) const NO_TEST: &str = "Aucun test n’est prévu ou en cours.";

pub(super) enum Route {
    Start,
    Cancel,
    After,
    Repair,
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

pub(super) fn form(
    device: &Device,
    id: i64,
    destructive: bool,
    draft: &Draft,
) -> Result<Reply, ErrorBox> {
    let mut disks = device.disks().peekable();
    let title = "Diagnostic des disques";
    if disks.peek().is_none() {
        return Ok(page(
            ConsoleSection::Devices,
            title,
            &format!(
                r#"<p>{NO_DISK}</p><p><a href="/admin/inventaire/{id}">Retour à l’appareil</a></p>"#
            ),
        ));
    }
    let mut html = String::new();
    draft.notice(&mut html);
    write!(
        html,
        r#"<form class="panel panel--form form-stack disktest-form" method="post" action="/admin/inventaire/{id}/disktest"><fieldset class="form-stack"><legend>Disques vérifiés</legend><p>Choisissez le test à exécuter sur chaque disque.</p>"#
    )?;
    for (path, serial, _) in disks {
        html.push_str("<label>");
        escape(&mut html, &device.disk_label(&path, &serial));
        html.push_str(r#" <select name="mode:"#);
        let target = format!("{path}:{serial}");
        escape(&mut html, &target);
        html.push_str(r#""><option value="">Aucun test</option>"#);
        let mut modes = String::new();
        for (group, erases) in [("Sans effacement", false), ("Efface le disque", true)] {
            if erases && !destructive {
                continue;
            }
            write!(modes, r#"<optgroup label="{group}">"#)?;
            for (value, label) in TEST_MODES
                .iter()
                .filter(|(mode, _)| mode.ends_with("_rw") == erases)
            {
                write!(modes, r#"<option value="{value}">{label}</option>"#)?;
            }
            modes.push_str("</optgroup>");
        }
        draft.select(&mut modes, &format!("mode:{target}"));
        html.push_str(&modes);
        html.push_str("</select></label>");
    }
    let mut parallel = String::from(
        r#"<option value="">Séquentielle</option><option value="1">En parallèle</option>"#,
    );
    draft.select(&mut parallel, "parallel");
    let mut after = String::from(
        r#"<option value="">Automatique</option><option value="reboot">Redémarrer</option>
<option value="poweroff">Arrêter</option><option value="wait">Attendre</option>"#,
    );
    draft.select(&mut after, "post_action");
    write!(
        html,
        r#"</fieldset><label>Exécution <select name="parallel">{parallel}</select></label>
<div class="field"><label for="disktest-after">Action après le test</label><select id="disktest-after" name="post_action"{}>{after}</select>"#,
        draft.attributes("post_action", "")
    )?;
    draft.problem(&mut html, "post_action");
    html.push_str("</div>");
    if destructive {
        write!(
            html,
            r#"<div class="field disktest-erase"><label for="disktest-confirm">Les tests en écriture effacent les disques choisis. Saisissez {} pour les confirmer.</label><input id="disktest-confirm" name="confirm" autocomplete="off" spellcheck="false"{}>"#,
            copy_word("DETRUIRE"),
            draft.attributes("confirm", "")
        )?;
        draft.problem(&mut html, "confirm");
        html.push_str("</div>");
    }
    // The stylesheet shows the confirmation and its button once a writing test is selected.
    html.push_str(r#"<div class="form-actions"><button class="disktest-safe">Programmer les tests</button>"#);
    if destructive {
        html.push_str(r#"<button class="button--danger disktest-erase">Effacer et tester les disques</button>"#);
    }
    write!(
        html,
        r#"<a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#
    )?;
    let mut reply = page(ConsoleSection::Devices, title, &html);
    *reply.status_mut() = draft.status();
    Ok(reply)
}

pub(super) fn writes(data: &[u8]) -> bool {
    form_urlencoded::parse(data)
        .any(|(key, value)| (key == "mode" || key.starts_with("mode:")) && value.ends_with("_rw"))
}

pub(in crate::web) fn refusal(
    db: &Connection,
    id: i64,
    device: &Device,
) -> rusqlite::Result<Option<&'static str>> {
    Ok(if setting(db, "pxe_enabled")? != "on" {
        Some("Le serveur PXE est désactivé. Activez-le avant de programmer un diagnostic.")
    } else if device.rescue {
        Some("L’appareil est en mode récupération. Quittez ce mode avant de programmer un diagnostic.")
    } else if device_operations::running(&device.status)
        || device_operations::busy(db, id, false)?
    {
        Some("Une opération est déjà programmée ou en cours sur cet appareil. Attendez qu’elle se termine.")
    } else {
        None
    })
}

// Le test prévu ou en cours : son numéro, si l’agent attendait déjà une consigne, et l’action qui le suit.
pub(in crate::web) fn active(
    db: &Connection,
    id: i64,
) -> rusqlite::Result<Option<(i64, bool, Option<i64>)>> {
    db.query_row(
        "SELECT id,in_session,action_id FROM disk_tests WHERE machine_id=?1
          AND job_status IN ('pending','running') ORDER BY id DESC LIMIT 1",
        [id],
        |row| Ok((row.get(0)?, row.get::<_, i64>(1)? == 1, row.get(2)?)),
    )
    .optional()
}

pub(super) fn submit(
    route: &Route,
    path: &Path,
    id: i64,
    form: &[u8],
    username: &str,
    destructive: bool,
) -> Result<Reply, ErrorBox> {
    if matches!(route, Route::Repair) {
        return repair(path, id, form);
    }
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
    let missing = || plain(StatusCode::NOT_FOUND, "Appareil introuvable\n");
    let after = field("post_action");
    if matches!(route, Route::Start) {
        if Device::get(&db, id)?.is_none() {
            return Ok(missing());
        }
        let selected: Vec<_> = if selections.is_empty() {
            Some((field("disk"), field("mode")))
                .filter(|choice| *choice != ("", ""))
                .into_iter()
                .collect()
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
        let request = Request {
            selected,
            parallel: match field("parallel") {
                "" => Some(false),
                "1" => Some(true),
                _ => None,
            },
            after: Some(after).filter(|after| !after.is_empty()),
            confirmed: field("confirm") == "DETRUIRE",
        };
        return match start(&mut db, id, &request, username)? {
            Ok(action) => Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}"))),
            Err(refusal) => match Device::get(&db, id)? {
                Some(device) => self::form(&device, id, destructive, &Draft::new(form, refusal)),
                None => Ok(missing()),
            },
        };
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(missing());
    };
    if matches!(route, Route::Cancel) {
        cancel(&tx, id, &device)?;
    } else if let Some((test, in_session, _)) = active(&tx, id)? {
        if !matches!(after, "wait" | "reboot" | "poweroff") || after == "wait" && !in_session {
            return Ok(bad("Action de fin invalide\n"));
        }
        tx.execute(
            "UPDATE disk_tests SET post_action=?2 WHERE id=?1",
            params![test, after],
        )?;
    }
    tx.commit()?;
    Ok(redirect(
        StatusCode::SEE_OTHER,
        format!("/admin/inventaire/{id}"),
    ))
}

// « Réparer… » ouvre le formulaire avec l’écriture de toute la surface déjà choisie pour ce disque :
// rien n’est programmé avant la confirmation saisie.
fn repair(path: &Path, id: i64, body: &[u8]) -> Result<Reply, ErrorBox> {
    let db = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let Some(device) = Device::get(&db, id)? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    };
    let fields: Vec<_> = form_urlencoded::parse(body).collect();
    let [(key, wanted)] = fields.as_slice() else {
        return Ok(bad("Formulaire de diagnostic invalide\n"));
    };
    let found = device.disks().find(|(_, serial, _)| key == "serial" && serial == wanted);
    let Some((disk, serial, _)) = found else {
        return Ok(bad("Ce disque ne figure plus à l’inventaire\n"));
    };
    let rotating = array_values(&device.inventory["disks"]).any(|report| {
        report["rota"] == true
            && report["name"]
                .as_str()
                .is_some_and(|name| disk.strip_prefix("/dev/") == Some(name.strip_prefix("/dev/").unwrap_or(name)))
    });
    // Le motif fixe sur un disque à plateaux, le motif aléatoire sur une mémoire flash.
    let mode = if rotating { "badblocks_fixed_rw" } else { "badblocks_quick_rw" };
    let draft = Draft::prefill([(format!("mode:{disk}:{serial}"), mode.to_owned())]);
    form(&device, id, true, &draft)
}

pub(in crate::web) struct Request<'a> {
    /// Chaque disque, `chemin:identité`, avec son test.
    pub(in crate::web) selected: Vec<(&'a str, &'a str)>,
    /// `None` : le formulaire porte une valeur inconnue.
    pub(in crate::web) parallel: Option<bool>,
    /// `None` : choisie selon l’état de l’appareil.
    pub(in crate::web) after: Option<&'a str>,
    pub(in crate::web) confirmed: bool,
}

/// Programme les tests et rend le numéro de l’action.
pub(in crate::web) fn start(
    db: &mut Connection,
    id: i64,
    request: &Request<'_>,
    username: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::missing()));
    };
    let selected = &request.selected;
    let writing = selected.iter().any(|(_, mode)| mode.ends_with("_rw"));
    if selected.is_empty() {
        return Ok(Err(Refusal::invalid(
            "",
            "Choisissez un test pour au moins un disque.",
        )));
    }
    let known = |mode| TEST_MODES.iter().any(|(option, _)| *option == mode);
    let Some(parallel) = request
        .parallel
        .filter(|_| selected.iter().all(|(_, mode)| known(*mode)))
    else {
        return Ok(Err(Refusal::invalid("", "Choisissez un test de la liste.")));
    };
    if !matches!(request.after, None | Some("wait" | "reboot" | "poweroff")) {
        return Ok(Err(Refusal::invalid(
            "post_action",
            "Choisissez une action de la liste.",
        )));
    }
    if writing && !request.confirmed {
        return Ok(Err(Refusal::unconfirmed(
            "Saisissez DETRUIRE en majuscules pour confirmer l’effacement des disques choisis.",
        )));
    }
    if let Some(conflict) = refusal(&tx, id, &device)? {
        return Ok(Err(Refusal::conflict("", conflict)));
    }
    let mut specs = Vec::new();
    let mut paths = HashSet::new();
    for (disk, mode) in selected {
        let Some((report, proof)) = device.target(disk) else {
            return Ok(Err(Refusal::disk_changed(
                "Un disque sélectionné a changé. Vérifiez les disques et choisissez à nouveau les tests.",
            )));
        };
        if !paths.insert(report) {
            return Ok(Err(Refusal::invalid(
                "",
                "Un disque ne peut être sélectionné qu’une fois.",
            )));
        }
        specs.push(json!({"disk":report,"mode":mode,"identity":proof}));
    }
    let in_session: bool = tx.query_row(
        "SELECT COALESCE(julianday(awaiting_action_until)>julianday('now','+60 seconds'),0)
         FROM machines WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    let after = match request.after {
        None if in_session => "wait",
        None if !writing && matches!(device.status.as_str(), "installed" | "provisioned") => {
            "reboot"
        }
        None => "poweroff",
        Some("wait") if !in_session => {
            return Ok(Err(Refusal::invalid(
                "post_action",
                "« Attendre » n’est possible que si l’appareil attend déjà une instruction. Choisissez une autre action.",
            )))
        }
        Some(after) => after,
    };
    let token = crate::random_hex::<32>()?;
    tx.execute(
        "INSERT INTO actions(machine_id,type,status,token,created_by)
                VALUES(?1,'disktest','pending',?2,?3)",
        params![id, token, username],
    )?;
    let action = tx.last_insert_rowid();
    let parallel = parallel && specs.len() > 1;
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
    tx.commit()?;
    Ok(Ok(action))
}

/// Rend faux quand aucun test n’est prévu ni en cours.
pub(in crate::web) fn cancel(
    db: &Connection,
    id: i64,
    device: &Device,
) -> rusqlite::Result<bool> {
    let Some((test, in_session, action)) = active(db, id)? else {
        return Ok(false);
    };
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
    )?;
    Ok(true)
}

fn bad(message: &'static str) -> Reply {
    plain(StatusCode::UNPROCESSABLE_ENTITY, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, html, DatabaseFile};
    use serde_json::Value;

    fn page_for(destructive: bool) -> String {
        let db = database();
        db.execute_batch(
            r#"INSERT INTO machines(id,mac,hostname,status,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered',
              '{"disks":[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#,
        )
        .unwrap();
        let device = Device::get(&db, 7).unwrap().unwrap();
        html(form(&device, 7, destructive, &Draft::default()).unwrap())
    }

    #[test]
    fn tests_that_erase_are_grouped_apart_from_the_safe_ones() {
        let page = page_for(true);
        let safe = page.find(r#"<optgroup label="Sans effacement">"#).unwrap();
        let erase = page.find(r#"<optgroup label="Efface le disque">"#).unwrap();
        for (mode, _) in TEST_MODES {
            let option = page.find(&format!(r#"<option value="{mode}""#)).unwrap();
            assert!(option > safe, "{mode}");
            assert_eq!(option > erase, mode.ends_with("_rw"), "{mode}");
        }
        assert!(page.contains(r#"<button class="button--danger disktest-erase">"#));
        assert!(page.contains(r#"<div class="field disktest-erase">"#));
        assert!(page.contains(r#"href="/admin/inventaire/7">Annuler</a>"#));
    }

    #[test]
    fn repairing_a_disk_opens_the_form_with_a_surface_write_and_schedules_nothing() {
        let file = DatabaseFile::new(
            r#"INSERT INTO machines(id,mac,status,inventory_json) VALUES(7,'02:00:00:00:00:07','discovered',
                 '{"disks":[{"name":"sda","serial":"DEMO-01","rota":true,"identity":{"kind":"serial","value":"DEMO-01","status":"valid"}},
                            {"name":"sdb","serial":"DEMO-02","rota":false,"identity":{"kind":"serial","value":"DEMO-02","status":"valid"}}]}');"#,
        );
        for (serial, mode) in [("DEMO-01", "badblocks_fixed_rw"), ("DEMO-02", "badblocks_quick_rw")] {
            let body = format!("serial={serial}");

            let reply = submit(&Route::Repair, &file.0, 7, body.as_bytes(), "operator", true).unwrap();

            assert_eq!(reply.status(), StatusCode::OK);
            let page = html(reply);
            let selected = format!(r#"<option value="{mode}" selected>"#);
            assert_eq!(page.matches(" selected>").count(), 1, "{serial}");
            assert!(page.contains(&selected), "{serial}");
        }
        let tests: i64 = file
            .open()
            .query_row("SELECT COUNT(*) FROM disk_tests", [], |row| row.get(0))
            .unwrap();
        assert_eq!(tests, 0);
    }

    #[test]
    fn an_account_that_cannot_erase_only_sees_the_safe_tests() {
        let page = page_for(false);
        assert!(page.contains("Sans effacement") && !page.contains("Efface le disque"));
        assert!(!page.contains("_rw") && !page.contains("disktest-erase"));
    }

    // The screen, the engine and the worker script each know the modes: run every
    // offered test up to its end so that none of them can drift from the others.
    #[test]
    fn every_offered_test_runs_to_its_end() {
        const SCRIPT: &str = include_str!("../../../../docker/worker/templates/disktest.sh.j2");
        const MAC: &str = "02:00:00:00:00:07";
        for (mode, _) in TEST_MODES {
            assert!(SCRIPT.contains(&format!("{mode})")), "{mode}");
            let file = DatabaseFile::new(
                r#"INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_enabled','on');
                   INSERT INTO machines(id,mac,hostname,status,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered',
                     '{"disks":[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#,
            );
            let form = format!("mode%3A%2Fdev%2Fsda%3ADEMO-01={mode}&confirm=DETRUIRE");
            let reply =
                submit(&Route::Start, &file.0, 7, form.as_bytes(), "operator", true).unwrap();
            assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{mode}");

            let mut db = file.open();
            let job = agent(&mut db, "/api/disktest-job", &format!("mac={MAC}"), "", "");
            let token = job["boot_token"].as_str().unwrap();
            let target = format!("test_id={}&mac={MAC}", job["test_id"]);
            let report = json!({"disk":job["jobs"][0]["disk"],"mode":mode,"verdict":"passed",
                                "evidence":clean_proof(mode)});
            agent(
                &mut db,
                "/api/disktest-result",
                &target,
                token,
                &report.to_string(),
            );
            let end = agent(&mut db, "/api/disktest-end", &target, token, "");
            assert_eq!(end["machine_status"], "tested", "{mode}");
        }
    }

    fn agent(db: &mut Connection, route: &str, query: &str, token: &str, body: &str) -> Value {
        let mut reader = body.as_bytes();
        let mut request = crate::PxeRequest {
            uri: format!("{route}?{query}"),
            method: tiny_http::Method::Post,
            headers: vec![("Authorization".into(), format!("Bearer {token}"))],
            body: &mut reader,
            network: None,
        };
        let peer = "192.0.2.42".parse().unwrap();
        let reply =
            crate::pxe::disk_test::serve(db, Some(peer), route, query, &mut request).unwrap();
        let status = reply.status_code().0;
        let answer = String::from_utf8(reply.into_reader().into_inner()).unwrap();
        assert_eq!(status, 200, "{route} {body} -> {answer}");
        serde_json::from_str(&answer).unwrap()
    }

    // What disktest.sh reports after a clean run.
    fn clean_proof(mode: &str) -> Value {
        let (passes, patterns): (u64, &[&str]) = match mode {
            "smart_short" | "smart_long" => {
                return json!({"schema":1,"tool":"smartctl","type":mode.trim_start_matches("smart_"),
                              "status":"completed","start_exit_code":0,"new_entry":true,"passed":true})
            }
            "badblocks_quick_ro" => (1, &[]),
            "badblocks_long_ro" => (4, &[]),
            "badblocks_fixed_rw" => (1, &["0xaa"]),
            "badblocks_quick_rw" => (1, &["random"]),
            "badblocks_long_rw" => (1, &["0xaa", "0x55"]),
            other => panic!("no proof written for {other}"),
        };
        json!({"schema":1,"tool":"badblocks","status":"completed","exit_code":0,"pass_completed":true,
               "passes_completed":passes,"patterns":patterns,"write_phases":patterns.len(),
               "verify_phases":patterns.len(),"errors":0,"bad_blocks":0,"stalls":null})
    }
}
