// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    access::{Account, Permission},
    admin::escape,
    bytes, plain,
    setup::redirect,
    ui::{page, status_badge, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{connect, media, worker::bootstrap::{iso_share, APPLY_NETWORK}};
use hyper::{Method, Response, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row};
use serde::Serialize;
use serde_json::json;
use std::{fmt::Write, path::Path};

pub(super) const PAGE_SIZE: u32 = 50;
const FILTERS: &[(&str, &str)] = &[
    ("", "Toutes"),
    ("running", "En cours"),
    ("failed", "En échec"),
    ("success", "Réussies"),
    ("pending", "En attente"),
    ("needs_confirmation", "Confirmation requise"),
];
const STATUS: &str =
    "SELECT id,job_type,status,progress_percent,message,started_at,ended_at,updated_at FROM init_jobs";
/// Les tâches d’un état, ou toutes : celles qui attendent ou tournent d’abord.
pub(super) const LIST: &str =
    "SELECT id,job_type,status,message,COALESCE(updated_at,ended_at,created_at),progress_percent
     FROM init_jobs WHERE (?1='' OR status=?1)
     ORDER BY status IN ('pending','running') DESC,id DESC LIMIT ?2 OFFSET ?3";

pub(super) enum View {
    List,
    ListPoll,
    Detail(i64),
    Poll(i64),
    Status(i64),
    Latest(String),
    Retry(i64),
}

/// L’import d’un média Windows ou Red Hat : qui gère les images peut le suivre sans lire les autres journaux.
pub(super) fn is_media_import(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    let kind: Option<String> = db.query_row(
        "SELECT job_type FROM init_jobs WHERE id=?1", [id], |row| row.get(0),
    ).optional()?;
    Ok(match kind.as_deref() {
        Some(media::REDHAT_JOB) => true,
        Some(media::JOB) => media::WindowsJob::load(db, id)?.is_some(),
        _ => false,
    })
}

impl View {
    pub(super) fn for_route(path: &str, query: &str) -> Option<Self> {
        if path == "/jobs" {
            return Some(Self::List);
        }
        if path == "/jobs/list-poll" {
            return Some(Self::ListPoll);
        }
        if path == "/api/init-job-status" {
            let kind = form_urlencoded::parse(query.as_bytes())
                .find(|(name, _)| name == "job_type")
                .map(|(_, value)| value.trim().to_owned())
                .unwrap_or_default();
            return Some(Self::Latest(kind));
        }
        if let Some(id) = path.strip_prefix("/api/init-retry-job/") {
            return Some(Self::Retry(id.parse().unwrap_or(0)));
        }
        let rest = path.strip_prefix("/jobs/")?;
        let (id, view) = rest.split_once('/').unwrap_or((rest, ""));
        let id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
        match view {
            "" => Some(Self::Detail(id)),
            "poll" => Some(Self::Poll(id)),
            "status" => Some(Self::Status(id)),
            _ => None,
        }
    }

    pub(super) fn allows(&self, method: &Method) -> bool {
        match self {
            Self::Retry(_) => *method == Method::POST,
            _ => matches!(*method, Method::GET | Method::HEAD),
        }
    }

    pub(super) fn is_media_import(&self, db: &Connection) -> rusqlite::Result<bool> {
        match self {
            Self::Detail(id) | Self::Poll(id) | Self::Status(id) => is_media_import(db, *id),
            _ => Ok(false),
        }
    }

    pub(super) fn serve(
        &self,
        db: &Connection,
        db_path: &Path,
        number: u32,
        query: &str,
        account: &Account,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::List => list(db, number, filter(query), account, ListContent::Page(None)),
            Self::ListPoll => {
                let selected = form_urlencoded::parse(query.as_bytes())
                    .find(|(name, _)| name == "selected")
                    .and_then(|(_, id)| id.parse::<i64>().ok()).filter(|id| *id > 0);
                list(db, number, filter(query), account, ListContent::Fragment(selected))
            }
            Self::Detail(id) | Self::Poll(id) => {
                let Some((job, log)) = load_detail(db, *id)? else {
                    return Ok(plain(StatusCode::NOT_FOUND, "Tâche introuvable\n"));
                };
                if matches!(self, Self::Poll(_)) {
                    return fragment(&job, &log, account);
                }
                if job.windows.is_some() {
                    let from_images = form_urlencoded::parse(query.as_bytes())
                        .any(|(key, value)| key == "from" && value == "images");
                    return windows_task_page(&job, &log, account, number, filter(query), from_images);
                }
                if account.allows(Permission::JobsRead) {
                    return list(db, number, filter(query), account, ListContent::Page(Some((job, log))));
                }
                standalone(&job, &log, account)
            }
            Self::Status(id) => {
                let job = db
                    .query_row(&format!("{STATUS} WHERE id=?1"), [id], Job::read)
                    .optional()?;
                status(job, StatusCode::NOT_FOUND)
            }
            Self::Latest(kind) if kind.is_empty() || kind.len() > 128 => json_reply(
                StatusCode::BAD_REQUEST,
                json!({"error":"job_type requis (1-128 chars)"}),
            ),
            Self::Latest(kind) => {
                let job = db
                    .query_row(
                        &format!("{STATUS} WHERE job_type=?1 ORDER BY id DESC LIMIT 1"),
                        [kind],
                        Job::read,
                    )
                    .optional()?;
                status(job, StatusCode::OK)
            }
            Self::Retry(id) => retry(db_path, *id),
        }
    }
}

#[derive(Serialize)]
struct Job {
    id: i64,
    job_type: String,
    status: String,
    progress_percent: i64,
    message: Option<String>,
    started_at: Option<String>,
    ended_at: Option<String>,
    updated_at: Option<String>,
    #[serde(skip)]
    windows: Option<media::WindowsJob>,
}

impl Job {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            job_type: row.get(1)?,
            status: row.get(2)?,
            progress_percent: row.get(3)?,
            message: row.get(4)?,
            started_at: row.get(5)?,
            ended_at: row.get(6)?,
            updated_at: row.get(7)?,
            windows: None,
        })
    }
}

fn status(job: Option<Job>, absent: StatusCode) -> Result<Reply, ErrorBox> {
    let Some(job) = job else {
        return json_reply(absent, json!({"found":false}));
    };
    #[derive(Serialize)]
    struct Found {
        found: bool,
        #[serde(flatten)]
        job: Job,
    }
    json_reply(StatusCode::OK, Found { found: true, job })
}

fn retry(db_path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    if id <= 0 {
        return json_reply(StatusCode::BAD_REQUEST, json!({"error":"id invalide"}));
    }
    let db = connect(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    requeue(&db, id)?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{id}")))
}

/// Remet en attente une tâche en échec. Une préparation de RHEL redemande son jeton, et une tâche
/// réseau passe par les réglages. Un serveur distant se relance par une nouvelle tâche.
pub(super) fn requeue(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "UPDATE init_jobs SET status='pending', created_at=CURRENT_TIMESTAMP, started_at=NULL, ended_at=NULL,
           updated_at=NULL, progress_percent=0, message=NULL,
           log=CASE WHEN job_type LIKE 'image:delete:%' THEN log ELSE '' END
         WHERE id=?1 AND status='failed' AND job_type NOT IN (?2,?3,?4,?5,?6) AND job_type NOT GLOB 'remote:*'
           AND NOT EXISTS (
             SELECT 1 FROM init_jobs AS active
             WHERE active.job_type=init_jobs.job_type AND active.status IN ('pending','running')
           )",
        rusqlite::params![
            id,
            media::REDHAT_JOB,
            APPLY_NETWORK,
            crate::iso_storage::CREATE_JOB,
            iso_share::IMPORT,
            iso_share::REMOVE,
        ],
    )? != 0)
}

/// Le nom d’une tâche dans une liste. Un média Windows porte le sien.
pub(super) fn name(db: &Connection, id: i64, kind: &str) -> rusqlite::Result<String> {
    let windows = if kind == media::JOB {
        media::WindowsJob::load(db, id)?
    } else {
        None
    };
    Ok(match &windows {
        Some(windows) => windows.title().to_string(),
        None => title(kind).to_string(),
    })
}

/// La relance proposée : une préparation de média se reprend depuis son écran.
pub(super) fn retryable(db: &Connection, id: i64, kind: &str, status: &str) -> rusqlite::Result<bool> {
    let windows = kind == media::JOB && media::WindowsJob::load(db, id)?.is_some();
    Ok(status == "failed"
        && !windows
        && !kind.starts_with("remote:")
        && ![media::REDHAT_JOB, APPLY_NETWORK, crate::iso_storage::CREATE_JOB, iso_share::IMPORT, iso_share::REMOVE].contains(&kind))
}

/// Ce que dit l’application du réseau PXE dans cet état, avec l’échec relevé dans son journal.
pub(super) fn network_phase<'a>(
    status: &str,
    log: &'a str,
) -> (&'static str, &'static str, Option<&'a str>) {
    let (_, title, detail) = NETWORK_PHASES
        .iter()
        .find(|(state, _, _)| *state == status)
        .unwrap_or(&NETWORK_PHASES[3]);
    let failure = (status == "failed")
        .then(|| {
            log.lines()
                .rev()
                .find_map(|line| line.strip_prefix("Échec de l’application du réseau PXE · "))
        })
        .flatten();
    (title, detail, failure)
}

pub(super) fn json_reply(code: StatusCode, value: impl Serialize) -> Result<Reply, ErrorBox> {
    Ok(Response::builder()
        .status(code)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(bytes(serde_json::to_vec(&value)?))?)
}

pub(super) fn title(kind: &str) -> &str {
    match kind {
        crate::web::ACTIVATE_PXE => "Activation du réseau PXE après préparation d’Alpine",
        APPLY_NETWORK => "Application du réseau PXE",
        "bootstrap:install_pxe_bins" => "Préparation du démarrage par le réseau",
        "bootstrap:generate_mok" => "Mise en place du démarrage sécurisé",
        "bootstrap:download_images" => "Téléchargement des systèmes d’exploitation",
        crate::alpine::JOB => "Préparation du système de service Alpine",
        crate::alpine::REMOVE => "Retrait du système de service Alpine",
        "bootstrap:build_grub" => "Préparation du chargeur de démarrage",
        "bootstrap:render_templates" => "Création des menus de démarrage",
        "bootstrap:regen_mok" => "Renouvellement du démarrage sécurisé",
        "bootstrap:rebuild_grub" => "Reconstruction du chargeur de démarrage",
        "bootstrap:restart_dnsmasq" => "Activation du réseau",
        "bootstrap:refresh_catalog"
        | "bootstrap:refresh_catalog_v2"
        | "bootstrap:auto_refresh_catalog_v2" => "Mise à jour de la liste des systèmes",
        "bootstrap:cleanup_per_mac_files" => "Nettoyage des fichiers temporaires",
        "system:factory_reset_wipe" => "Remise à zéro du serveur",
        "system:nginx_reload" => "Mise à jour de l’interface",
        media::JOB => "Préparation d’un média",
        crate::iso_storage::CREATE_JOB => "Création d’un dossier ISO",
        iso_share::JOB => "Application du partage NFS",
        iso_share::IMPORT => "Téléchargement d’une ISO pour le partage NFS",
        iso_share::REMOVE => "Retrait d’une ISO du partage NFS",
        media::REDHAT_JOB => "Téléchargement et préparation de RHEL",
        kind if kind.starts_with("image:delete:") && kind.contains('/') => "Retrait d’un média",
        kind if kind.starts_with("image:delete:") => "Suppression d’une image",
        kind if kind.starts_with("preset:push_github:") => "Publication du modèle dans Git",
        kind if kind.starts_with("preset:delete_github:") => "Suppression du modèle sur GitHub",
        kind if kind.starts_with("preset:pull_github") => "Récupération des modèles depuis GitHub",
        kind if kind.starts_with("action:render_postboot:") => "Préparation du premier démarrage",
        kind if kind.starts_with("machine:ansible_redeploy:")
            || kind.starts_with("action:ansible_retry:") =>
        {
            "Exécution d’Ansible"
        }
        kind if kind.starts_with("machine:reboot:") || kind.starts_with("action:reboot:") => {
            "Redémarrage à distance"
        }
        kind if kind.starts_with("remote:verify:") => "Vérification d’un serveur distant",
        kind if kind.starts_with("remote:provision:") => "Exécution d’Ansible sur un serveur distant",
        kind if kind.starts_with("machine:shutdown:") => "Arrêt à distance",
        _ => "Tâche de l’appliance",
    }
}

const NETWORK_PHASES: &[(&str, &str, &str)] = &[
    ("pending", "Réglages enregistrés", "L’application du réseau PXE est en attente."),
    ("running", "Application du réseau PXE en cours", "Le serveur prépare puis vérifie la configuration réseau."),
    ("success", "Réglages réseau appliqués", "Le serveur a terminé l’application de la configuration PXE."),
    ("failed", "Échec de l’application du réseau PXE", "Les réglages sont enregistrés. Consultez le journal pour connaître l’étape en échec."),
];

pub(super) fn network_feedback(db: &Connection, html: &mut String) -> Result<(), ErrorBox> {
    let Some(job) = db
        .query_row(&format!("{STATUS} WHERE job_type=?1 ORDER BY id DESC LIMIT 1"), [APPLY_NETWORK], Job::read)
        .optional()? else {
        return Ok(());
    };
    let state = NETWORK_PHASES.iter().find(|(state, _, _)| *state == job.status)
        .map_or("failed", |(state, _, _)| state);
    let active = matches!(state, "pending" | "running");
    let id = job.id;
    write!(
        html,
        r#"<section class="panel network-feedback" data-network-job="/jobs/{id}/status" data-network-state="{state}">
<div role="status" aria-live="polite" aria-atomic="true">"#
    )?;
    for (phase, title, detail) in NETWORK_PHASES {
        let hidden = if *phase == state { "" } else { " hidden" };
        write!(html, r#"<div data-network-phase="{phase}"{hidden}><h2>{title}</h2><p>{detail}</p></div>"#)?;
    }
    let hidden = if active { "" } else { " hidden" };
    write!(html, r#"</div><progress data-network-progress aria-label="Application du réseau PXE"{hidden}></progress>
<p class="muted" data-network-reconnect hidden>Suivi momentanément indisponible. Nouvelle tentative en cours.</p>
<a class="button button--quiet" href="/jobs/{id}">Voir la tâche et le journal</a></section>"#)?;
    Ok(())
}

pub(super) fn task_links(
    html: &mut String,
    db: &Connection,
    ids: &[i64],
    url: &str,
    can_logs: bool,
) -> Result<(), ErrorBox> {
    let mut query = db.prepare("SELECT job_type,status FROM init_jobs WHERE id=?1")?;
    let mut rows = String::new();
    let mut active = false;
    for id in ids.iter().copied().filter(|id| *id > 0).take(16) {
        let Some((kind, state)) = query
            .query_row([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .optional()? else { continue };
        active |= matches!(state.as_str(), "pending" | "running");
        rows.push_str("<li>");
        if can_logs {
            write!(rows, r#"<a class="settings-task-row" href="/jobs/{id}">"#)?;
        } else {
            rows.push_str(r#"<div class="settings-task-row">"#);
        }
        rows.push_str(r#"<span class="settings-task-name">"#);
        escape(&mut rows, title(&kind));
        rows.push_str("</span>");
        status_badge(&mut rows, &state, super::activity::status_label(&state));
        rows.push_str(if can_logs { "</a>" } else { "</div>" });
        rows.push_str("</li>");
    }
    let terminal = if active { "" } else { " data-live-terminal" };
    write!(
        html,
        r#"<section class="settings-tasks" data-live-fragment="{url}"{terminal} aria-labelledby="settings-task-heading">
<h3 id="settings-task-heading">Suivi de la dernière opération</h3>"#,
    )?;
    if rows.is_empty() {
        html.push_str(r#"<p class="muted">Aucune opération récente.</p>"#);
    } else {
        write!(html, r#"<ul role="list">{rows}</ul>"#)?;
    }
    html.push_str("</section>");
    Ok(())
}

fn filter(query: &str) -> &'static str {
    let value = form_urlencoded::parse(query.as_bytes())
        .find_map(|(name, value)| (name == "status").then_some(value));
    FILTERS
        .iter()
        .find(|(state, _)| Some(*state) == value.as_deref())
        .map_or("", |(state, _)| *state)
}

fn list_query(number: u32, filter: &str) -> String {
    match (number, filter) {
        (1, "") => String::new(),
        (1, _) => format!("?status={filter}"),
        (_, "") => format!("?page={number}"),
        _ => format!("?page={number}&amp;status={filter}"),
    }
}

enum ListContent {
    Page(Option<(Job, String)>),
    Fragment(Option<i64>),
}

fn list(
    db: &Connection,
    number: u32,
    filter: &str,
    account: &Account,
    content: ListContent,
) -> Result<Reply, ErrorBox> {
    let mut statement = db.prepare(LIST)?;
    let mut rows = statement.query(rusqlite::params![
        filter,
        u64::from(PAGE_SIZE) + 1,
        u64::from(number - 1) * u64::from(PAGE_SIZE),
    ])?;
    let (fragment, opened, mut selected) = match content {
        ListContent::Page(opened) => {
            let selected = opened.as_ref().map(|(job, _)| job.id);
            (false, opened, selected)
        }
        ListContent::Fragment(selected) => (true, None, selected),
    };
    let explicit = opened.is_some();
    let query = list_query(number, filter);
    let mut list = String::new();
    let mut group = None;
    for _ in 0..PAGE_SIZE {
        let Some(row) = rows.next()? else { break };
        let id: i64 = row.get(0)?;
        let kind: String = row.get(1)?;
        let state: String = row.get(2)?;
        let message: Option<String> = row.get(3)?;
        let date: Option<String> = row.get(4)?;
        let windows = if kind == media::JOB { media::WindowsJob::load(db, id)? } else { None };
        let has_detail = account.allows(Permission::Logs)
            || (account.allows(Permission::ImagesEdit) && (kind == media::REDHAT_JOB || windows.is_some()));
        let active = matches!(state.as_str(), "pending" | "running");
        if filter.is_empty() && group != Some(active) {
            let label = if active { "En cours et en attente" } else { "Historique" };
            write!(list, r#"<li class="job-group-heading">{label}</li>"#)?;
            group = Some(active);
        }
        write!(list, r#"<li data-job-row="{id}">"#)?;
        if has_detail {
            let current = if *selected.get_or_insert(id) == id {
                r#" aria-current="true""#
            } else {
                ""
            };
            write!(
                list,
                r#"<a class="job-item" href="/jobs/{id}{query}"{current}>"#
            )?;
        } else {
            list.push_str(r#"<div class="job-item">"#);
        }
        list.push_str(r#"<span class="job-item-title"><strong>"#);
        let label = match &windows {
            Some(windows) => windows.title(),
            None => title(&kind),
        };
        escape(&mut list, label);
        write!(list, r#"</strong> <span class="operation-id">#{id}</span>"#)?;
        if let Some(message) = message.filter(|text| !text.trim().is_empty()) {
            list.push_str(r#"<span class="record-meta">"#);
            escape(&mut list, &message);
            list.push_str("</span>");
        }
        list.push_str(r#"</span><span class="job-item-state">"#);
        status_badge(&mut list, &state, super::activity::status_label(&state));
        if let Some(date) = date.filter(|date| !date.is_empty()) {
            list.push_str(r#"<span class="job-date">"#);
            escape(&mut list, &date);
            list.push_str("</span>");
        }
        list.push_str(if has_detail {
            "</span></a></li>"
        } else {
            "</span></div></li>"
        });
    }
    let has_next = rows.next()?.is_some() && number < u32::MAX;
    let poll_query = match (query.is_empty(), selected) {
        (true, Some(id)) => format!("?selected={id}"),
        (false, Some(id)) => format!("{query}&amp;selected={id}"),
        _ => query.clone(),
    };
    let mut html = format!(
        r#"<section class="job-list" data-job-list="/jobs/list-poll{poll_query}" aria-labelledby="job-list-title"><header class="job-list-heading"><h2 id="job-list-title">Activité des tâches</h2><p class="record-meta">Dates en UTC</p></header><nav class="job-filters" aria-label="Filtrer les tâches">"#,
    );
    for &(state, label) in FILTERS {
        let current = if state == filter {
            r#" aria-current="true""#
        } else {
            ""
        };
        write!(
            html,
            r#"<a href="/jobs{}"{current}>{label}</a>"#,
            list_query(1, state)
        )?;
    }
    html.push_str("</nav>");
    super::worker_status::alert(db, crate::now(), &mut html)?;
    if list.is_empty() {
        let text = if filter.is_empty() {
            "Aucune tâche enregistrée."
        } else {
            "Aucune tâche dans cet état."
        };
        write!(html, r#"<p class="job-empty">{text}</p>"#)?;
    } else {
        write!(html, r#"<ul class="job-index" role="list">{list}</ul>"#)?;
    }
    if number > 1 || has_next {
        html.push_str(r#"<nav class="job-pagination" aria-label="Pages des tâches">"#);
        if number > 1 {
            write!(
                html,
                r#"<a rel="prev" href="/jobs{}">Précédente</a>"#,
                list_query(number - 1, filter)
            )?;
        }
        if has_next {
            write!(
                html,
                r#"<a rel="next" href="/jobs{}">Suivante</a>"#,
                list_query(number + 1, filter)
            )?;
        }
        html.push_str("</nav>");
    }
    html.push_str("</section>");
    if fragment {
        return job_fragment(html);
    }
    let detail = match (opened, selected) {
        (Some(job), _) => Some(job),
        (None, Some(id)) => load_detail(db, id)?,
        _ => None,
    };
    let split = if detail.is_some() { " jobs-board--split" } else { "" };
    let open = if explicit { " data-job-open" } else { "" };
    html = format!(r#"<div class="jobs-workspace"{open}><div class="panel jobs-board{split}">{html}"#);
    if let Some((job, log)) = detail {
        write!(
            html,
            r#"<section class="job-detail-pane" aria-label="Détail de la tâche"><a class="job-list-back" href="/jobs{query}">Retour à la liste</a>"#
        )?;
        // The list and its alert are hidden next to an open task on a narrow screen.
        super::worker_status::alert(db, crate::now(), &mut html)?;
        task_detail(&mut html, &job, &log, account)?;
        detail_links(&mut html, &job, &query, account)?;
        html.push_str("</section>");
    }
    html.push_str("</div></div>");
    Ok(page(ConsoleSection::Jobs, "Tâches", &html))
}

fn load_detail(db: &Connection, id: i64) -> rusqlite::Result<Option<(Job, String)>> {
    let mut detail = db.query_row(
        "SELECT id,job_type,status,progress_percent,message,started_at,ended_at,updated_at,
            COALESCE(substr(log,-65536),'') FROM init_jobs WHERE id=?1",
        [id],
        |row| Ok((Job::read(row)?, row.get(8)?)),
    )
    .optional()?;
    if let Some((job, _)) = detail.as_mut().filter(|(job, _)| job.job_type == media::JOB) {
        job.windows = media::WindowsJob::load(db, id)?;
    }
    Ok(detail)
}

fn task_detail(html: &mut String, job: &Job, log: &str, account: &Account) -> std::fmt::Result {
    let id = job.id;
    let redhat = job.job_type == media::REDHAT_JOB;
    let network = job.job_type == APPLY_NETWORK;
    let active = matches!(job.status.as_str(), "pending" | "running");
    let terminal = if active { "" } else { " data-live-terminal" };
    write!(
        html,
        r#"<section class="panel job-summary" data-live-fragment="/jobs/{id}/poll"{terminal}><header class="job-detail-heading"><h2>"#
    )?;
    escape(
        html,
        if let Some(windows) = &job.windows {
            windows.title()
        } else if redhat {
            "DVD RHEL"
        } else {
            title(&job.job_type)
        },
    );
    write!(html, r#"</h2><p class="operation-id">Tâche #{id}</p><div>"#)?;
    status_badge(
        html,
        &job.status,
        super::activity::status_label(&job.status),
    );
    html.push_str("</div></header>");
    html.push_str(r#"<dl class="job-facts">"#);
    for (label, value) in [
        ("Début (UTC)", &job.started_at),
        ("Fin (UTC)", &job.ended_at),
        ("Dernière activité (UTC)", &job.updated_at),
    ] {
        if let Some(value) = value {
            write!(html, "<div><dt>{label}</dt><dd>")?;
            escape(html, value);
            html.push_str("</dd></div>");
        }
    }
    html.push_str("</dl>");
    if let Some(windows) = &job.windows {
        write!(html, r#"<p class="record-meta">{}</p>"#, windows.source.label())?;
    }
    if network {
        let (title, detail, failure) = network_phase(&job.status, log);
        write!(
            html,
            r#"<div class="job-network-result"><p><strong>{title}</strong></p><p>{detail}</p>"#
        )?;
        if job.status == "failed" {
            if let Some(failure) = failure {
                html.push_str(r#"<p class="job-diagnostic">"#);
                escape(html, failure);
                html.push_str("</p>");
            }
            if account.admin {
                html.push_str(r#"<a class="button button--quiet" href="/settings/network">Revenir aux réglages réseau</a>"#);
            }
        }
        html.push_str("</div>");
    } else {
        if let Some(message) = job
            .message
            .as_deref()
            .filter(|message| !message.trim().is_empty())
        {
            let class = if job.windows.is_some() && job.status == "running" {
                "sr-only"
            } else {
                "job-message"
            };
            write!(html, r#"<p class="{class}" role="status">"#)?;
            escape(html, message);
            html.push_str("</p>");
        }
        if let Some(windows) = &job.windows {
            windows_followup(html, job, windows, account)?;
        } else {
            let progress = job.progress_percent.clamp(0, 100);
            write!(
                html,
                r#"<div class="job-progress"><div><span>Progression</span><strong>{progress} %</strong></div><progress aria-label="Progression de la tâche" max="100" value="{progress}"></progress></div>"#,
            )?;
        }
        if redhat && job.status == "failed" && account.allows(Permission::ImagesEdit) {
            write!(
                html,
                r#"<p><a href="{}">Relancer avec un jeton Red Hat</a></p>"#,
                media::REDHAT_ROUTE
            )?;
        }
    }
    if job.status == "failed"
        && job.windows.is_none()
        && !redhat
        && !network
        && job.job_type != crate::iso_storage::CREATE_JOB
        && account.admin
    {
        write!(
            html,
            r#"<form method="post" action="/api/init-retry-job/{id}"><button>Relancer la tâche</button></form>"#
        )?;
    }
    write!(html, r#"</section><div id="job-journal" tabindex="-1" data-live-fragment="/jobs/{id}/poll" data-live-part="journal"{terminal}>"#)?;
    journal(html, log, job.status == "failed" || job.windows.is_some(), job.windows.is_some());
    html.push_str("</div>");
    Ok(())
}

fn windows_followup(html: &mut String, job: &Job, windows: &media::WindowsJob, account: &Account) -> std::fmt::Result {
    let remote = windows.source.remote();
    let progress = job.progress_percent;
    let ready = windows.kind == "winpe" || (windows.kind == "windows-iso"
        && job.message.as_deref().is_some_and(|text| text.starts_with("Média Windows x64")));
    if job.status == "running" && remote && (15..=80).contains(&progress) {
        transfer_progress(html, windows.transfer)?;
    }
    let transfer = match windows.source {
        media::WindowsSource::Computer => "Envoi du fichier",
        media::WindowsSource::Microsoft | media::WindowsSource::Evaluation => "Téléchargement de l’ISO",
        media::WindowsSource::Server => "Lecture du fichier sur le serveur",
    };
    let iso = windows.kind == "windows-iso";
    let phases = [
        (15, transfer),
        (85, "Vérification de l’empreinte SHA-256"),
        (90, if iso { "Extraction de l’image d’installation" } else { "Préparation du média Windows" }),
        (95, "Préparation de WinPE et lecture des éditions"),
        (98, "Vérification des fichiers de démarrage réseau"),
        (100, if job.status == "success" && !ready { "Média enregistré" } else { "Image prête pour PXE" }),
    ];
    let visible = |stage| iso || !matches!(stage, 95 | 98);
    let current = phases.iter().rfind(|(stage, _)| visible(*stage) && *stage <= progress);
    html.push_str(r#"<ol class="job-preparation-stages" aria-label="Étapes de la préparation">"#);
    for (stage, label) in phases.into_iter().filter(|(stage, _)| visible(*stage)) {
        let state = match job.status.as_str() {
            "success" => r#" data-stage="done""#,
            "failed" if current.is_some_and(|(active, _)| *active == stage) => r#" data-stage="failed" aria-current="step""#,
            _ if current.is_some_and(|(active, _)| *active == stage) => r#" data-stage="current" aria-current="step""#,
            _ if stage < progress => r#" data-stage="done""#,
            _ => "",
        };
        write!(html, "<li{state}>{label}</li>")?;
    }
    html.push_str("</ol>");
    if job.status == "success" {
        if ready && account.allows(Permission::PresetsEdit) {
            html.push_str(r#"<div class="form-actions"><a class="button" href="/presets/new/windows">Créer un modèle Windows</a>
<a href="/settings/images">Voir les images PXE</a></div>"#);
        } else if !ready && account.allows(Permission::ImagesEdit) {
            html.push_str(r#"<p>Importez une archive WinPE associée avant de créer le modèle Windows.</p>
<div class="form-actions"><a class="button" href="/settings/images/media?kind=winpe">Importer une archive WinPE</a></div>"#);
        }
    } else if job.status == "failed" && account.allows(Permission::ImagesEdit) {
        if job.message.as_deref().is_some_and(|message| {
            message.contains("espace insuffisant") || message.contains("Espace insuffisant")
        }) {
            if account.admin {
                html.push_str(r#"<div class="form-actions"><a class="button button--quiet" href="/settings/images/storage">Voir le stockage PXE</a></div>"#);
            }
        } else {
            let action = match windows.source {
                media::WindowsSource::Computer => "Choisir de nouveau le fichier",
                media::WindowsSource::Microsoft => "Vérifier ou remplacer le lien",
                media::WindowsSource::Evaluation => "Relancer le téléchargement",
                media::WindowsSource::Server => "Vérifier le fichier sur le serveur",
            };
            write!(html, r#"<div class="form-actions"><a class="button" href="/settings/images/media?kind={}&amp;source={}">{action}</a></div>"#,
                windows.kind, windows.source.code())?;
        }
    }
    Ok(())
}

pub(super) fn transfer_progress(html: &mut String, transfer: Option<media::TransferProgress>) -> std::fmt::Result {
    let percent = transfer.and_then(media::TransferProgress::percent);
    html.push_str(r#"<div class="job-progress media-transfer"><div><span>"#);
    match transfer {
        Some(transfer) => {
            write!(html, "{} reçus", super::images::format_bytes(transfer.received, 2))?;
            if let Some(total) = transfer.total {
                write!(html, " sur {}", super::images::format_bytes(total, 2))?;
            } else {
                html.push_str(" · total inconnu");
            }
        }
        None => html.push_str("Téléchargement de l’ISO"),
    }
    html.push_str("</span>");
    if let Some(percent) = percent {
        write!(html, r#"<strong>{percent} %</strong></div><progress aria-label="Téléchargement de l’ISO" max="100" value="{percent}"></progress>"#)?;
    } else {
        html.push_str(r#"</div><progress aria-label="Téléchargement de l’ISO" max="100"></progress>"#);
    }
    html.push_str("</div>");
    Ok(())
}

fn fragment(job: &Job, log: &str, account: &Account) -> Result<Reply, ErrorBox> {
    let mut html = String::new();
    task_detail(&mut html, job, log, account)?;
    job_fragment(html)
}

fn job_fragment(html: String) -> Result<Reply, ErrorBox> {
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Cache-Control", "no-store")
        .header(
            "Content-Security-Policy",
            "default-src 'none'; frame-ancestors 'none'",
        )
        .body(bytes(html))?)
}

fn standalone(job: &Job, log: &str, account: &Account) -> Result<Reply, ErrorBox> {
    let mut html = String::new();
    task_detail(&mut html, job, log, account)?;
    detail_links(&mut html, job, "", account)?;
    Ok(page(
        ConsoleSection::Jobs,
        &format!("Tâche #{}", job.id),
        &html,
    ))
}

fn windows_task_page(
    job: &Job, log: &str, account: &Account, number: u32, filter: &str, from_images: bool,
) -> Result<Reply, ErrorBox> {
    let mut html = String::from(r#"<div class="panel-stack windows-task">"#);
    html.push_str(r##"<a class="back-link windows-journal-link" href="#job-journal">Aller au journal</a><div class="windows-task-panel">"##);
    task_detail(&mut html, job, log, account)?;
    html.push_str("</div>");
    detail_links(&mut html, job, &list_query(number, filter), account)?;
    html.push_str("</div>");
    let back = if from_images && account.allows(Permission::ImagesRead) {
        Some(("/settings/images?view=transfers".to_owned(), "Transferts et préparation"))
    } else if account.allows(Permission::JobsRead) {
        Some((format!("/jobs{}", list_query(number, filter).replace("&amp;", "&")), "Toutes les tâches"))
    } else {
        None
    };
    Ok(if let Some((path, label)) = back {
        super::ui::page_with_back(ConsoleSection::Jobs, "Préparation de Windows", &html, (&path, label))
    } else {
        page(ConsoleSection::Jobs, "Préparation de Windows", &html)
    })
}

fn detail_links(html: &mut String, job: &Job, query: &str, account: &Account) -> std::fmt::Result {
    let back = if job.windows.is_some() && account.allows(Permission::ImagesRead) {
        Some(("/settings/images", "Retour aux images PXE"))
    } else if job.job_type == media::REDHAT_JOB && account.allows(Permission::ImagesEdit) {
        Some((media::REDHAT_ROUTE, "Télécharger RHEL"))
    } else if job.job_type == APPLY_NETWORK && job.status != "failed" && account.admin {
        Some((super::settings::NETWORK, "Réseau PXE"))
    } else {
        None
    };
    html.push_str(r#"<nav class="job-detail-links" aria-label="Suivi de la tâche">"#);
    if let Some((path, label)) = back {
        write!(html, r#"<a href="{path}">{label}</a>"#)?;
    }
    if job.status == "needs_confirmation" && account.allows(Permission::PresetsEdit) {
        if let Some(id) = job.job_type.strip_prefix("preset:push_github:")
            .and_then(|id| id.parse::<i64>().ok())
        {
            write!(html, r#"<a href="/presets/{id}">Choisir la version du modèle</a>"#)?;
        }
    }
    write!(
        html,
        r#"<a href="/jobs/{}{query}">Actualiser la tâche</a></nav>"#,
        job.id
    )
}

fn journal(html: &mut String, log: &str, expanded: bool, windows: bool) {
    let open = if expanded { " open" } else { "" };
    let title = if windows { "Journal de la préparation" } else { "Journal technique" };
    html.push_str(&format!(r#"<details class="panel job-journal" data-job-journal{open}><summary>{title}</summary>"#));
    if log.trim().is_empty() {
        let message = if windows && expanded { "Cette tâche n’a enregistré aucun diagnostic détaillé." }
            else { "Aucune ligne de journal pour le moment." };
        let _ = write!(html, r#"<p class="muted">{message}</p>"#);
    } else {
        html.push_str(r#"<div class="job-journal-tools" data-journal-tools hidden role="group" aria-label="Taille du texte du journal">
<button type="button" class="button button--quiet" data-journal-step="-1" aria-label="Réduire le texte du journal">−</button>
<output data-journal-size aria-live="polite">100 %</output>
<button type="button" class="button button--quiet" data-journal-step="1" aria-label="Agrandir le texte du journal">+</button>
</div><pre data-live-log tabindex="0" aria-label="Journal de la tâche"><code>"#);
        escape(html, log);
        html.push_str("</code></pre>");
    }
    html.push_str("</details>");
}
