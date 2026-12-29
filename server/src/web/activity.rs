// SPDX-License-Identifier: AGPL-3.0-only

pub(super) mod progress;
pub(super) mod steps;

use super::{
    access::{Account, Permission},
    admin::escape,
    bytes, plain,
    setup::redirect,
    ui::{page, status_badge, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{connect, monitoring::Catalog};
use hyper::{Method, Response, StatusCode};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    fmt::Write,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

const PAGE_SIZE: i64 = 30;
const TYPES: &[(&str, &str)] = &[
    ("", "Tous les types"),
    ("install", "Installation"),
    ("discovery", "Inventaire"),
    ("wipe", "Effacement"),
    ("disktest", "Test disque"),
    ("job", "Tâche de l’appliance"),
];
const STATUSES: &[(&str, &str)] = &[
    ("", "Tous les états"),
    ("pending", "En attente"),
    ("running", "En cours"),
    ("success", "Réussie"),
    ("failed", "Échec"),
    ("cancelled", "Annulée"),
    ("skipped", "Ignorée"),
    ("needs_confirmation", "Confirmation requise"),
    ("aborted", "Interrompue"),
];

// Every operation once: the ones without a parent action are listed on their own.
const SOURCES: &str = "
 SELECT a.id,'action',a.type,a.status,a.machine_id,COALESCE(m.hostname,m.mac),a.created_by,
        COALESCE(a.ended_at,(SELECT MAX(e.created_at) FROM machine_events e WHERE e.action_id=a.id),a.created_at),
        (SELECT e.message FROM machine_events e WHERE e.action_id=a.id ORDER BY e.id DESC LIMIT 1)
 FROM actions a JOIN machines m ON m.id=a.machine_id
 UNION ALL
 SELECT id,'job',job_type,status,NULL,'Appliance',NULL,
        COALESCE(updated_at,ended_at,created_at),message FROM init_jobs
 UNION ALL
 SELECT i.id,'installation','install',CASE i.install_status WHEN 'in_progress' THEN 'running'
        ELSE COALESCE(i.install_status,'pending') END,i.machine_id,COALESCE(m.hostname,m.mac),NULL,
        COALESCE(i.ended_at,i.started_at,i.created_at),NULL
 FROM installations i JOIN machines m ON m.id=i.machine_id WHERE i.action_id IS NULL
 UNION ALL
 SELECT w.id,'wipe','wipe',w.wipe_status,w.machine_id,COALESCE(m.hostname,m.mac),NULL,
        COALESCE(w.ended_at,w.started_at,w.created_at),NULL
 FROM wipes w JOIN machines m ON m.id=w.machine_id WHERE w.action_id IS NULL
 UNION ALL
 SELECT d.id,'disktest','disktest',d.job_status,d.machine_id,COALESCE(m.hostname,m.mac),NULL,
        COALESCE(d.ended_at,d.started_at,d.created_at),NULL
 FROM disk_tests d JOIN machines m ON m.id=d.machine_id WHERE d.action_id IS NULL";

const SELECTED: &str = "
SELECT * FROM activity
WHERE (?1='' OR status=?1)
  AND (?2='' OR (?2='job' AND source='job') OR (?2='install' AND kind IN ('install','install_only','reinstall'))
       OR (?2='wipe' AND kind IN ('wipe','wipe_only')) OR kind=?2)
  AND (?3=0 OR machine_id=?3)
  AND (?4='' OR target LIKE ?4 ESCAPE '!' OR author LIKE ?4 ESCAPE '!' OR message LIKE ?4 ESCAPE '!')
ORDER BY updated_at DESC,source,id DESC LIMIT ?5 OFFSET ?6";

/// La table `activity` des opérations. `others` ajoute des sources à celles des pages HTML.
pub(super) fn sources(others: &str) -> String {
    format!(
        "WITH activity(id,source,kind,status,machine_id,target,author,updated_at,message) AS ({SOURCES}{others})"
    )
}

/// Vrai quand le suivi d’une action annulée a été clôturé sans connaître son résultat. La
/// configuration garde la marque des clôtures antérieures à l’événement.
pub(super) fn closed_sql(action: &str, machine: &str) -> String {
    let marker = crate::install::CLOSED;
    format!(
        "(EXISTS(SELECT 1 FROM machine_events WHERE action_id={action} AND checkpoint='{CLOSING_EVENT}')
          OR EXISTS(SELECT 1 FROM machines WHERE id={machine} AND
                    CASE WHEN json_valid(install_config_json)
                    THEN json_extract(install_config_json,'$.{marker}')={action} ELSE 0 END))"
    )
}

/// Le point de passage de l’événement qui note une clôture.
pub(super) const CLOSING_EVENT: &str = "tracking_closed";

/// Ce qu’une demande de clôture a fait.
pub(super) enum Closing {
    /// L’installation n’avait pas commencé : l’appareil retrouve son état précédent.
    Cancelled,
    /// Le suivi est fermé sans que le résultat soit connu.
    Closed,
    /// L’opération était déjà terminée.
    Finished,
}

/// Ferme le suivi d’une action et le note dans ses événements. Rend l’appareil ; `None` quand
/// l’action n’existe pas.
pub(super) fn close_tracking(tx: &Connection, id: i64) -> rusqlite::Result<Option<(i64, Closing)>> {
    let Some(machine) = tx
        .query_row("SELECT machine_id FROM actions WHERE id=?", [id], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    else {
        return Ok(None);
    };
    let closing = if crate::install::cancel_scheduled(tx, id)? {
        Closing::Cancelled
    } else if crate::install::force_complete(tx, id)? {
        crate::pxe::log_event(
            tx,
            machine,
            "action",
            &format!("Admin a clôturé le suivi de l’action #{id}. Aucun arrêt distant garanti."),
            Some(CLOSING_EVENT),
            Some(id),
        )?;
        Closing::Closed
    } else {
        Closing::Finished
    };
    Ok(Some((machine, closing)))
}

pub(super) enum View {
    List,
    Fragment,
    DeviceTasks(i64),
    DeviceProgress(i64),
    Task(i64),
    Checklist(i64),
    Legacy(i64, Operation, Option<i64>),
    Installation(i64),
    Wipe(i64),
    DiskTest(i64),
    ForceComplete(i64),
    CancelScheduled(i64),
    CancelInstallation(i64),
    Download(i64, Journal),
}

pub(super) enum Journal {
    Install,
    Ansible,
}

pub(super) enum Operation {
    Install,
    Wipe,
    DiskTest,
    Discovery,
}

impl Operation {
    fn from_segment(value: &str) -> Option<(i64, Self)> {
        let (kind, id) = value.split_once('-')?;
        let id = id.parse().ok().filter(|id| *id > 0)?;
        Some((
            id,
            match kind {
                "install" => Self::Install,
                "wipe" => Self::Wipe,
                "disktest" => Self::DiskTest,
                "discovery" => Self::Discovery,
                _ => return None,
            },
        ))
    }

    fn columns(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Install => (
                "installations",
                "install_status",
                "install_log",
                "Installation",
            ),
            Self::Wipe => ("wipes", "wipe_status", "log", "Effacement"),
            Self::DiskTest => ("disk_tests", "job_status", "log", "Test disque"),
            Self::Discovery => (
                "discoveries",
                "discovery_status",
                "last_phase",
                "Inventaire",
            ),
        }
    }
}

impl View {
    pub(super) fn for_route(path: &str) -> Option<Self> {
        if let Some(id) = path
            .strip_prefix("/api/machines/")
            .and_then(|rest| rest.strip_suffix("/task-progress"))
            .and_then(|id| id.parse().ok().filter(|id| *id > 0))
        {
            return Some(Self::DeviceProgress(id));
        }
        match path {
            "/activity" | "/installations" => return Some(Self::List),
            "/activity/list" => return Some(Self::Fragment),
            _ => {}
        }
        let (section, rest) = if let Some(rest) = path.strip_prefix("/admin/inventaire/") {
            ("admin/inventaire", rest)
        } else {
            path.strip_prefix('/')?.split_once('/')?
        };
        let (id, endpoint) = rest.split_once('/').unwrap_or((rest, ""));
        if section == "tasks" && endpoint.is_empty() {
            if let Some((legacy, kind)) = Operation::from_segment(id) {
                return Some(Self::Legacy(legacy, kind, None));
            }
        }
        let id = id.parse().ok().filter(|id| *id > 0)?;
        match (section, endpoint) {
            ("tasks", "") => Some(Self::Task(id)),
            ("tasks", "checklist") => Some(Self::Checklist(id)),
            ("admin/inventaire", "tasks") => Some(Self::DeviceTasks(id)),
            ("admin/inventaire", endpoint) => {
                let (legacy, kind) = Operation::from_segment(endpoint.strip_prefix("tasks/")?)?;
                Some(Self::Legacy(legacy, kind, Some(id)))
            }
            ("installations", "" | "log") => Some(Self::Installation(id)),
            ("wipes", "" | "log") => Some(Self::Wipe(id)),
            ("disktests", "" | "log" | "progress") => Some(Self::DiskTest(id)),
            ("actions", "force-complete") => Some(Self::ForceComplete(id)),
            ("actions", "cancel") => Some(Self::CancelScheduled(id)),
            ("installations", "cancel") => Some(Self::CancelInstallation(id)),
            ("actions", "log/install") => Some(Self::Download(id, Journal::Install)),
            ("actions", "log/ansible") => Some(Self::Download(id, Journal::Ansible)),
            _ => None,
        }
    }

    pub(super) fn allows(&self, method: &Method) -> bool {
        match self {
            Self::ForceComplete(_) | Self::CancelScheduled(_) | Self::CancelInstallation(_) => {
                *method == Method::POST
            }
            _ => matches!(*method, Method::GET | Method::HEAD),
        }
    }

    pub(super) fn serve(
        &self,
        db: &Connection,
        db_path: &Path,
        (path, query): (&str, &str),
        number: u32,
        catalog: &Catalog,
        account: &Account,
    ) -> Result<Reply, ErrorBox> {
        let allows = |permission| account.allows(permission);
        match self {
            Self::List | Self::Fragment => {
                let mut filter = Filter::parse(query);
                if path == "/installations" {
                    filter.kind = "install".to_owned();
                }
                list(db, &filter, number, matches!(self, Self::Fragment))
            }
            Self::DeviceTasks(id) => {
                if !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM machines WHERE id=?1)",
                    [id],
                    |row| row.get::<_, bool>(0),
                )? {
                    return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
                }
                let mut filter = Filter::parse(query);
                filter.machine = *id;
                list(db, &filter, number, true)
            }
            Self::Task(id) => task(db, *id, catalog, false, &allows),
            Self::DeviceProgress(id) => progress::fragment(db, *id),
            Self::Checklist(id) => task(db, *id, catalog, true, &allows),
            Self::Legacy(id, kind, bound) => legacy_task(db, *id, kind, *bound),
            Self::Installation(id) => operation(db, *id, &Operation::Install, path.ends_with("/log")),
            Self::Wipe(id) => operation(db, *id, &Operation::Wipe, path.ends_with("/log")),
            Self::DiskTest(id) => operation(db, *id, &Operation::DiskTest, path.ends_with("/log") || path.ends_with("/progress")),
            Self::ForceComplete(id) => close(db_path, *id, false),
            Self::CancelScheduled(id) => cancel(db_path, *id),
            Self::CancelInstallation(id) => close(db_path, *id, true),
            Self::Download(id, journal) => download(db, *id, journal),
        }
    }
}

fn legacy_task(
    db: &Connection,
    id: i64,
    kind: &Operation,
    bound: Option<i64>,
) -> Result<Reply, ErrorBox> {
    let (table, _, _, _) = kind.columns();
    let row = db
        .query_row(
            &format!("SELECT machine_id,action_id FROM {table} WHERE id=?1"),
            [id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
        )
        .optional()?;
    match row {
        Some((machine, _)) if bound == Some(machine) => operation(db, id, kind, false),
        Some((_, Some(action))) if bound.is_none() => Ok(redirect(
            StatusCode::MOVED_PERMANENTLY,
            format!("/tasks/{action}"),
        )),
        _ => Ok(plain(StatusCode::NOT_FOUND, "Tâche introuvable\n")),
    }
}

fn close(path: &Path, id: i64, installation: bool) -> Result<Reply, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = if installation {
        let Some((action, state, machine)) = tx
            .query_row(
                "SELECT action_id,COALESCE(install_status,''),machine_id FROM installations WHERE id=?",
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(plain(StatusCode::NOT_FOUND, "Installation introuvable\n"));
        };
        if state == "in_progress" {
            if let Some(action) = action {
                close_tracking(&tx, action)?;
            } else {
                tx.execute(
                    "UPDATE installations SET install_status='aborted',ended_at=CURRENT_TIMESTAMP WHERE id=?",
                    [id],
                )?;
                crate::pxe::log_event(
                    &tx,
                    machine,
                    "action",
                    &format!("Admin a clôturé le suivi de l’installation #{id}. Aucun arrêt distant garanti."),
                    Some(CLOSING_EVENT),
                    None,
                )?;
            }
        }
        format!("/installations/{id}")
    } else {
        let Some((machine, _)) = close_tracking(&tx, id)? else {
            return Ok(plain(StatusCode::NOT_FOUND, "Tâche introuvable\n"));
        };
        format!("/admin/inventaire/{machine}")
    };
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, target))
}

fn cancel(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(machine) = tx
        .query_row("SELECT machine_id FROM actions WHERE id=?", [id], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    else {
        return Ok(plain(StatusCode::NOT_FOUND, "Tâche introuvable\n"));
    };
    if !crate::install::cancel_scheduled(&tx, id)? {
        let mut reply = page(
            ConsoleSection::Activity,
            "Annulation impossible",
            &format!(
                r#"<section class="panel"><p class="profile-feedback profile-feedback--error" role="alert">Cette installation a déjà commencé ou n’est plus en attente. Rien n’a été annulé.</p><p><a href="/tasks/{id}">Voir le suivi</a></p></section>"#
            ),
        );
        *reply.status_mut() = StatusCode::CONFLICT;
        return Ok(reply);
    }
    tx.commit()?;
    Ok(redirect(
        StatusCode::SEE_OTHER,
        format!("/admin/inventaire/{machine}#suivi"),
    ))
}

fn download(db: &Connection, id: i64, journal: &Journal) -> Result<Reply, ErrorBox> {
    let Some(hostname) = db
        .query_row(
            "SELECT COALESCE(m.hostname,'') FROM actions a JOIN machines m ON m.id=a.machine_id WHERE a.id=?",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(plain(StatusCode::NOT_FOUND, "Tâche introuvable\n"));
    };
    let (column, label) = match journal {
        Journal::Install => ("install_log", "installation"),
        Journal::Ansible => ("ansible_log", "post-installation"),
    };
    let mut stmt = db.prepare(&format!(
        "SELECT id,{column},COUNT(*) OVER () FROM installations WHERE action_id=? ORDER BY id"
    ))?;
    let mut rows = stmt.query([id])?;
    let mut log = String::new();
    while let Some(row) = rows.next()? {
        let Some(chunk) = row
            .get::<_, Option<String>>(1)?
            .filter(|value| !matches!(value.as_str(), "" | "0"))
        else {
            continue;
        };
        if row.get::<_, i64>(2)? > 1 {
            write!(log, "\n=== Installation #{} ===\n", row.get::<_, i64>(0)?)?;
        }
        log.push_str(&chunk);
    }
    if log.is_empty() {
        return Ok(plain(
            StatusCode::NOT_FOUND,
            "Aucun journal reçu pour cette action\n",
        ));
    }
    let hostname: String = hostname
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || "._-".contains(*character))
        .collect();
    let host = if hostname.is_empty() {
        "appareil"
    } else {
        &hostname
    };
    Ok(Response::builder()
        .header("Content-Type", "text/plain; charset=utf-8")
        .header(
            "Content-Disposition",
            format!("attachment; filename=\"{host}-action{id}-{label}.log\""),
        )
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .header("Content-Length", log.len())
        .body(bytes(log))?)
}

#[derive(Default)]
struct Filter {
    search: String,
    status: String,
    kind: String,
    machine: i64,
    signature: String,
}

impl Filter {
    fn parse(query: &str) -> Self {
        let mut filter = Self::default();
        for (name, value) in form_urlencoded::parse(query.as_bytes()) {
            match name.as_ref() {
                "q" => filter.search = value.trim().chars().take(120).collect(),
                "status" if STATUSES.iter().any(|(key, _)| *key == value) => {
                    filter.status = value.into_owned()
                }
                "type" if TYPES.iter().any(|(key, _)| *key == value) => {
                    filter.kind = value.into_owned()
                }
                "appareil" | "machine" => filter.machine = value.parse::<i64>().unwrap_or_default().max(0),
                "sig" if value.len() == 16 => filter.signature = value.into_owned(),
                _ => {}
            }
        }
        filter
    }

    fn link(&self, number: u32) -> String {
        let machine = self.machine.to_string();
        let number = number.to_string();
        form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("q", self.search.as_str()),
                ("status", &self.status),
                ("type", &self.kind),
                ("appareil", &machine),
                ("page", &number),
            ])
            .finish()
    }
}

fn label<'a>(values: &[(&str, &'a str)], key: &'a str) -> &'a str {
    values
        .iter()
        .find(|(value, _)| *value == key)
        .map_or(key, |(_, label)| *label)
}

pub(super) fn status_label(state: &str) -> &str {
    label(STATUSES, state)
}

fn entry_route(source: &str) -> &'static str {
    match source {
        "action" => "/tasks",
        "job" => "/jobs",
        "installation" => "/installations",
        "wipe" => "/wipes",
        _ => "/disktests",
    }
}

pub(super) fn entry_title<'a>(source: &str, kind: &'a str) -> &'a str {
    match (source, kind) {
        ("job", _) => super::jobs::title(kind),
        (_, "install_only" | "reinstall") => "Installation",
        (_, "wipe" | "wipe_only") => "Effacement des disques",
        (_, "disktest") => "Test des disques",
        _ => label(TYPES, kind),
    }
}

pub(super) fn recent(db: &Connection, html: &mut String, can_logs: bool) -> Result<(), ErrorBox> {
    let mut stmt = db.prepare(&format!("{}{SELECTED}", sources("")))?;
    let mut rows = stmt.query(params!["", "", 0, "", 5, 0])?;
    let Some(first) = rows.next()? else {
        html.push_str(
            r#"<p class="overview-empty">Les dernières opérations apparaîtront ici.</p>"#,
        );
        return Ok(());
    };
    html.push_str(r#"<table class="overview-table overview-activity-table" aria-labelledby="overview-activity"><thead><tr><th scope="col">Opération</th><th scope="col" class="overview-extra">Cible</th><th scope="col">État</th><th scope="col" class="overview-date">Activité (UTC)</th></tr></thead><tbody>"#);
    let mut row = Some(first);
    while let Some(item) = row {
        let id: i64 = item.get(0)?;
        let source: String = item.get(1)?;
        let kind: String = item.get(2)?;
        let status: String = item.get(3)?;
        let target: String = item.get(5)?;
        let updated: Option<String> = item.get(7)?;
        html.push_str(r#"<tr><th scope="row">"#);
        if can_logs || source == "action" {
            write!(
                html,
                r#"<a class="operation-name" href="{}/{id}">"#,
                entry_route(&source)
            )?;
            escape(html, entry_title(&source, &kind));
            html.push_str("</a>");
        } else {
            escape(html, entry_title(&source, &kind));
        }
        html.push_str(r#"<span class="record-meta overview-mobile-target">"#);
        escape(html, &target);
        html.push_str(r#"</span></th><td class="overview-extra">"#);
        escape(html, &target);
        html.push_str("</td><td>");
        status_badge(html, &status, status_label(&status));
        html.push_str(r#"</td><td class="overview-date">"#);
        escape(
            html,
            updated
                .as_deref()
                .filter(|date| !date.is_empty())
                .unwrap_or("—"),
        );
        html.push_str("</td></tr>");
        row = rows.next()?;
    }
    html.push_str("</tbody></table>");
    Ok(())
}

fn list(db: &Connection, filter: &Filter, number: u32, fragment: bool) -> Result<Reply, ErrorBox> {
    let term = if filter.search.is_empty() {
        String::new()
    } else {
        format!(
            "%{}%",
            filter
                .search
                .replace('!', "!!")
                .replace('%', "!%")
                .replace('_', "!_")
        )
    };
    let mut stmt = db.prepare(&format!("{}{SELECTED}", sources("")))?;
    let mut rows = stmt.query(params![
        filter.status,
        filter.kind,
        filter.machine,
        term,
        PAGE_SIZE + 1,
        i64::from(number - 1) * PAGE_SIZE
    ])?;
    let mut output = String::from(
        r#"<header class="section-heading"><h2>Historique des opérations</h2><span class="record-meta">Dates en UTC</span></header><ul class="activity-list">"#,
    );
    let mut found = false;
    for _ in 0..PAGE_SIZE {
        let Some(row) = rows.next()? else { break };
        found = true;
        let id: i64 = row.get(0)?;
        let source: String = row.get(1)?;
        let kind: String = row.get(2)?;
        let state: String = row.get(3)?;
        let target: String = row.get(5)?;
        let author: Option<String> = row.get(6)?;
        let updated: Option<String> = row.get(7)?;
        let message: Option<String> = row.get(8)?;
        let route = entry_route(&source);
        let title = entry_title(&source, &kind);
        write!(
            output,
            r#"<li class="activity-row"><div><a class="operation-name" href="{route}/{id}">"#
        )?;
        escape(&mut output, title);
        write!(
            output,
            r#" <span class="operation-id">#{id}</span></a><span class="record-meta">"#
        )?;
        escape(&mut output, &target);
        if let Some(author) = author.filter(|value| !value.is_empty()) {
            output.push_str(" · ");
            escape(&mut output, &author);
        }
        output.push_str("</span></div><div>");
        status_badge(&mut output, &state, status_label(&state));
        if let Some(message) = message.filter(|value| !value.is_empty()) {
            output.push_str(r#"<p class="activity-message">"#);
            escape(&mut output, &message);
            output.push_str("</p>");
        }
        output.push_str(r#"</div><div class="activity-date"><span class="record-meta">"#);
        escape(&mut output, updated.as_deref().unwrap_or("—"));
        write!(
            output,
            r#"</span><a href="{route}/{id}" class="operation-link" aria-label="Voir le suivi · "#
        )?;
        escape(&mut output, title);
        write!(
            output,
            r#" #{id}">Voir le suivi {}</a></div></li>"#,
            super::ui::icon("M5 12h14m-6-6 6 6-6 6")
        )?;
    }
    if !found {
        output.push_str(r#"<li class="table-empty"><strong>Aucune opération à afficher</strong>Les opérations PXE et les tâches du serveur apparaîtront ici.</li>"#);
    }
    output.push_str("</ul>");
    let has_next = rows.next()?.is_some() && number < u32::MAX;
    if number > 1 || has_next {
        output
            .push_str(r#"<nav class="form-actions pagination" aria-label="Pages de l’activité">"#);
        for (allowed, target, caption, relationship) in [
            (number > 1, number.saturating_sub(1), "Précédente", "prev"),
            (has_next, number.saturating_add(1), "Suivante", "next"),
        ] {
            if allowed {
                write!(
                    output,
                    r#"<a class="button button--quiet" rel="{relationship}" href="/activity?"#
                )?;
                escape(&mut output, &filter.link(target));
                write!(output, r#"">{caption}</a>"#)?;
            }
        }
        output.push_str("</nav>");
    }
    let mut hash = DefaultHasher::new();
    output.hash(&mut hash);
    let signature = format!("{:016x}", hash.finish());
    let section =
        format!("<section id=\"activity-list\" data-sig=\"{signature}\">{output}</section>");
    if fragment {
        if filter.signature == signature {
            return Ok(plain(StatusCode::NO_CONTENT, ""));
        }
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(bytes(section))?);
    }
    let mut form = String::from(
        r#"<nav class="page-links" aria-label="Vues de suivi"><a href="/installations">Installations</a></nav>
<form class="panel filter-form" method="get" action="/activity" aria-label="Filtrer l’activité">
<div class="field"><label for="activity-search">Rechercher</label><input id="activity-search" name="q" type="search" maxlength="120" value=""#,
    );
    escape(&mut form, &filter.search);
    form.push_str("\"></div>");
    for (name, title, values, selection) in [
        ("type", "Type", TYPES, &filter.kind),
        ("status", "État", STATUSES, &filter.status),
    ] {
        write!(
            form,
            r#"<div class="field"><label for="activity-{name}">{title}</label><select id="activity-{name}" name="{name}">"#
        )?;
        for (value, caption) in values {
            let selected = if selection == value { " selected" } else { "" };
            write!(
                form,
                "<option value=\"{value}\"{selected}>{caption}</option>"
            )?;
        }
        form.push_str("</select></div>");
    }
    let utc: String = db.query_row("SELECT strftime('%H:%M:%S', 'now')", [], |row| row.get(0))?;
    write!(
        form,
        r#"<input type="hidden" name="appareil" value="{}"><div class="form-actions"><button>Filtrer</button><a class="button button--quiet" href="/activity">Effacer les filtres</a></div></form><p class="record-meta activity-refresh" role="status" data-activity-refresh>Dernière actualisation à {utc} UTC</p>{section}"#,
        filter.machine
    )?;
    Ok(page(ConsoleSection::Activity, "Activité", &form))
}

/// Le système est installé, mais sa configuration a échoué.
pub(super) fn ansible_failed(db: &Connection, action: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM installations WHERE action_id=?1 AND install_status='success' AND ansible_status='failed')",
        [action],
        |row| row.get(0),
    )
}

/// Les journaux d’installation et de post-installation reçus pour une action.
pub(super) fn journals(db: &Connection, action: i64) -> rusqlite::Result<(bool, bool)> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM installations WHERE action_id=?1 AND install_log NOT IN ('','0')),
                EXISTS(SELECT 1 FROM installations WHERE action_id=?1 AND ansible_log NOT IN ('','0'))",
        [action],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

fn task(
    db: &Connection,
    id: i64,
    catalog: &Catalog,
    fragment: bool,
    allows: &dyn Fn(Permission) -> bool,
) -> Result<Reply, ErrorBox> {
    let Some((machine, target, kind, state, ended)) = db.query_row(
        "SELECT m.id,COALESCE(NULLIF(m.hostname,''),m.mac),a.type,a.status,a.ended_at FROM actions a JOIN machines m ON m.id=a.machine_id WHERE a.id=?",
        [id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?)),
    ).optional()? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Tâche introuvable\n"));
    };
    let terminal = matches!(state.as_str(), "success" | "failed" | "cancelled");
    let terminal_attribute = if terminal { " data-live-terminal" } else { "" };
    let mut output = format!(r#"<section id="checklist" class="panel" data-live-fragment="/tasks/{id}/checklist"{terminal_attribute}><p><strong>"#);
    escape(&mut output, entry_title("action", &kind));
    write!(output, r#"</strong> · <a href="/admin/inventaire/{machine}">"#)?;
    escape(&mut output, &target);
    output.push_str("</a> ");
    status_badge(&mut output, &state, status_label(&state));
    output.push_str("</p>");
    let steps = catalog.get(&kind).map_or(&[][..], Vec::as_slice);
    let progress = steps::Progress::read(db, id, steps, &state)?;
    let ansible_failed = state == "failed" && ansible_failed(db, id)?;
    progress.summary(&mut output, &kind, ended.as_deref(), ansible_failed);
    if state == "failed" {
        steps::retry(&mut output, machine, &kind, ansible_failed, allows)?;
    }
    progress.render(&mut output)?;
    progress::unfinished(db, &mut output, "action", id)?;
    let (install, ansible) = journals(db, id)?;
    for (available, kind, title) in [
        (install, "install", "Journal d’installation"),
        (ansible, "ansible", "Journal de post-installation"),
    ] {
        if available {
            write!(
                output,
                "<p><a href=\"/actions/{id}/log/{kind}\" download>{title}</a></p>"
            )?;
        }
    }
    if crate::install::scheduled(db, machine)? == Some(id) {
        write!(output, r#"<form method="post" action="/actions/{id}/cancel"><p>L’installation n’a pas commencé. Si vous l’annulez, l’appareil ne sera pas réinstallé au prochain démarrage PXE.</p><p><button class="button--quiet">Annuler l’installation programmée</button></p></form>"#)?;
    } else if !terminal {
        write!(output, "<details><summary>Clôturer le suivi</summary><form method=\"post\" action=\"/actions/{id}/force-complete\"><p>Vérifiez que l’opération est terminée sur l’appareil avant de clôturer son suivi.</p><button>Confirmer la clôture</button></form></details>")?;
    }
    output.push_str("<h2>Événements</h2><ul>");
    let mut statement = db.prepare("SELECT created_at,message FROM machine_events WHERE action_id=? ORDER BY id DESC LIMIT 100")?;
    let mut rows = statement.query([id])?;
    while let Some(row) = rows.next()? {
        output.push_str("<li><time>");
        escape(&mut output, &row.get::<_, String>(0)?);
        output.push_str("</time> ");
        escape(&mut output, &row.get::<_, String>(1)?);
        output.push_str("</li>");
    }
    output.push_str("</ul></section>");
    if fragment {
        return Ok(Response::builder()
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(bytes(output))?);
    }
    output.push_str("<a href=\"/activity\">Activité</a>");
    Ok(page(ConsoleSection::Activity, "Suivi de la tâche", &output))
}

fn operation(db: &Connection, id: i64, kind: &Operation, fragment: bool) -> Result<Reply, ErrorBox> {
    let (table, state, log, title) = kind.columns();
    // The route controls the three identifiers, and only the row ID is user input.
    let Some((target, state, log)) = db
        .query_row(
            &format!(
                "SELECT COALESCE(m.hostname,m.mac),COALESCE(o.{state},'pending'),
                         COALESCE(substr(o.{log},-65536),'')
                  FROM {table} o JOIN machines m ON m.id=o.machine_id WHERE o.id=?"
            ),
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(plain(StatusCode::NOT_FOUND, "Opération introuvable\n"));
    };
    let terminal = if matches!(state.as_str(), "pending" | "running" | "in_progress") { "" } else { " data-live-terminal" };
    let mut output = format!(r#"<section class="panel" data-live-fragment="/{table}/{id}/log"{terminal}><p>"#);
    escape(&mut output, &target);
    output.push_str(" · ");
    escape(
        &mut output,
        label(
            STATUSES,
            if state == "in_progress" {
                "running"
            } else {
                &state
            },
        ),
    );
    output.push_str("</p>");
    if matches!(kind, Operation::DiskTest) {
        disk_progress(db, id, &mut output)?;
    }
    match table {
        "installations" => progress::unfinished(db, &mut output, "install", id)?,
        "wipes" => progress::unfinished(db, &mut output, "wipe", id)?,
        _ => {}
    }
    output.push_str(r#"<pre data-live-log tabindex="0" aria-label="Journal de l’opération">"#);
    escape(&mut output, &log);
    output.push_str("</pre>");
    if table == "installations" && state == "in_progress" {
        write!(output, "<details><summary>Clôturer le suivi</summary><form method=\"post\" action=\"/installations/{id}/cancel\"><p>Cette commande clôture le suivi dans TWT Deploy. L’installation peut continuer sur l’appareil.</p><button>Confirmer la clôture</button></form></details>")?;
    }
    output.push_str("</section>");
    if fragment {
        return Ok(Response::builder().header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store").body(bytes(output))?);
    }
    output.push_str("<a href=\"/activity\">Activité</a>");
    Ok(page(ConsoleSection::Activity, title, &output))
}

/// Où en est le test d’un disque, d’après le dernier signal de l’appareil.
pub(super) struct DiskMeasure {
    pub(super) disk: String,
    pub(super) mode: String,
    pub(super) percent: Option<u64>,
    pub(super) pass: Option<u64>,
    pub(super) bad_blocks: Option<u64>,
    pub(super) eta_seconds: Option<u64>,
}

pub(super) fn disk_measures(db: &Connection, id: i64) -> Result<Vec<DiskMeasure>, ErrorBox> {
    let (jobs, progress): (String, Option<String>) = db.query_row(
        "SELECT jobs_json,progress_json FROM disk_tests WHERE id=?1", [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let jobs: serde_json::Value = serde_json::from_str(&jobs).unwrap_or_default();
    let progress: serde_json::Value = progress.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
    Ok(crate::pxe::array_values(&jobs)
        .into_iter()
        .filter_map(|job| {
            let disk = job["disk"].as_str()?;
            let measure = &progress[disk];
            let percent = measure["pct"].as_u64().map(|percent| percent.min(100));
            // Sans pourcentage, le reste du signal n’a rien à montrer.
            let value = |name: &str| percent.and(measure[name].as_u64());
            Some(DiskMeasure {
                disk: disk.to_owned(),
                mode: super::devices::diagnostic_mode_label(job["mode"].as_str().unwrap_or_default()).to_owned(),
                percent,
                pass: value("pass").filter(|number| *number > 0),
                bad_blocks: value("bad"),
                eta_seconds: value("eta_s"),
            })
        })
        .collect())
}

fn disk_progress(db: &Connection, id: i64, html: &mut String) -> Result<(), ErrorBox> {
    html.push_str(r#"<h2>Progression par disque</h2><ul class="overview-list">"#);
    for measure in disk_measures(db, id)? {
        html.push_str("<li><div><strong>");
        escape(html, &measure.disk);
        html.push_str("</strong><p class=\"record-meta\">");
        escape(html, &measure.mode);
        html.push_str("</p></div>");
        if let Some(percent) = measure.percent {
            write!(html, r#"<div><progress aria-label="Progression du test" value="{percent}" max="100"></progress> {percent} %"#)?;
            if let Some(pass) = measure.pass {
                write!(html, " · Passe {pass}")?;
            }
            if let Some(bad) = measure.bad_blocks {
                write!(html, " · {bad} bloc(s) défectueux")?;
            }
            if let Some(eta) = measure.eta_seconds {
                write!(html, "<small class=\"record-meta\">Temps restant estimé {} min {} s</small>", eta / 60, eta % 60)?;
            }
            html.push_str("</div>");
        } else {
            html.push_str("<span class=\"record-meta\">Progression indisponible</span>");
        }
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, html, DatabaseFile};

    fn task_page(kind: &str, status: &str) -> String {
        let db = database();
        db.execute_batch(&format!(
            "INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','configured');
             INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'{kind}','{status}','jeton');"
        ))
        .unwrap();
        html(task(&db, 3, &Catalog::default(), false, &|_| true).unwrap())
    }

    #[test]
    fn a_waiting_installation_is_cancelled_and_a_running_one_is_closed() {
        let waiting = task_page("install_only", "pending");
        assert!(waiting.contains(r#"action="/actions/3/cancel""#));
        assert!(!waiting.contains("Clôturer le suivi"));

        let running = task_page("install_only", "running");
        assert!(!running.contains(r#"action="/actions/3/cancel""#));
        assert!(running.contains("Clôturer le suivi"));
    }

    #[test]
    fn a_finished_operation_names_the_step_whose_end_never_came() {
        let db = database();
        db.execute_batch(
            "INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','configured');
             INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'install_only','running','jeton');
             INSERT INTO installations(id,machine_id,action_id,install_status) VALUES(5,7,3,'in_progress');
             INSERT INTO task_phases(task_type,task_id,phase_key,status) VALUES
               ('install',5,'disk-guard','success'),('install',5,'late-command','running');",
        )
        .unwrap();
        let pages = || {
            [
                html(task(&db, 3, &Catalog::default(), false, &|_| true).unwrap()),
                html(operation(&db, 5, &Operation::Install, false).unwrap()),
            ]
        };
        for page in pages() {
            assert!(!page.contains("Fin non reçue"), "{page}");
        }

        db.execute_batch(
            "UPDATE installations SET install_status='success'; UPDATE actions SET status='success';",
        )
        .unwrap();
        for page in pages() {
            assert_eq!(page.matches("Fin non reçue").count(), 1, "{page}");
            assert!(page.contains("Configuration finale · Fin non reçue"), "{page}");
        }
    }

    #[test]
    fn other_waiting_operations_keep_the_closing_form() {
        let page = task_page("wipe_only", "pending");
        assert!(page.contains("Clôturer le suivi"));
        assert!(!page.contains("/cancel"));
    }

    const SCHEDULED: &str = "INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','configured');
         INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'install_only','pending','jeton');";

    fn states(file: &DatabaseFile) -> (String, String) {
        file.open()
            .query_row(
                "SELECT m.status,a.status FROM machines m JOIN actions a ON a.machine_id=m.id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn the_cancel_route_accepts_only_posts() {
        let route = View::for_route("/actions/3/cancel").unwrap();
        assert!(matches!(route, View::CancelScheduled(3)));
        assert!(route.allows(&Method::POST));
        assert!(!route.allows(&Method::GET));
    }

    #[test]
    fn cancelling_returns_to_the_device_then_explains_a_repeated_request() {
        let file = DatabaseFile::new(SCHEDULED);

        let reply = cancel(&file.0, 3).unwrap();
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
        assert_eq!(reply.headers()["location"], "/admin/inventaire/7#suivi");
        assert_eq!(states(&file), ("discovered".into(), "cancelled".into()));

        let reply = cancel(&file.0, 3).unwrap();
        assert_eq!(reply.status(), StatusCode::CONFLICT);
        assert!(html(reply).contains("Rien n’a été annulé"));
        assert_eq!(cancel(&file.0, 99).unwrap().status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn cloture_journalisee_des_deux_routes() {
        const RUNNING: &str = "INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','installing');
             INSERT INTO actions(id,machine_id,type,status,token) VALUES(3,7,'install_only','running','jeton');
             INSERT INTO installations(id,machine_id,action_id,install_status) VALUES(5,7,3,'in_progress');";
        for (id, installation) in [(3, false), (5, true)] {
            let file = DatabaseFile::new(RUNNING);
            close(&file.0, id, installation).unwrap();
            let logged: i64 = file
                .open()
                .query_row(
                    "SELECT COUNT(*) FROM machine_events WHERE action_id=3 AND checkpoint=?1",
                    [CLOSING_EVENT],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(logged, 1, "route de l’installation : {installation}");
        }
    }

    #[test]
    fn closing_a_waiting_installation_also_releases_the_device() {
        let file = DatabaseFile::new(SCHEDULED);
        close(&file.0, 3, false).unwrap();
        assert_eq!(states(&file), ("discovered".into(), "cancelled".into()));
    }
}
