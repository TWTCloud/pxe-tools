// SPDX-License-Identifier: AGPL-3.0-only

use super::{admin::escape, jobs::json_reply, plain, setup::redirect, ui, ErrorBox, Reply};
use crate::{
    apt_updates::{self, Channel, Phase, State, Step, SystemUpdates},
    connect,
};
use hyper::{body::Bytes, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::json;
use std::{collections::BTreeMap, env, fmt::Write, path::Path, sync::LazyLock};

pub(super) const ROUTE: &str = "/settings/updates";
pub(super) const STATUS: &str = "/settings/updates/status";
const AUTO_CHECK: &str = "apt_console_auto_check";
const LOGIN_CHECK_INTERVAL: i64 = 60;
const PERIODIC_CHECK_INTERVAL: i64 = 6 * 3600;
const REPOSITORY: &str = "https://github.com/TWTCloud/twt-deploy";
const RELEASES: &str = "https://github.com/TWTCloud/twt-deploy/releases";
const PACKAGES: [(&str, &str); 2] = [
    ("pxe-tools", "TWT Deploy"),
    (apt_updates::ANSIBLE, "Module Ansible"),
];

/// The RPM has no in-console update: dnf owns the package.
fn dnf_page() -> Reply {
    ui::page(
        ui::ConsoleSection::Updates,
        "Mises à jour",
        r#"<section class="panel"><p>Sur ce serveur, TWT Deploy se met à jour avec le gestionnaire de paquets :</p>
<pre><code>sudo dnf upgrade twt-deploy</code></pre></section>"#,
    )
}

pub(super) fn serve(
    status_only: bool,
    db: &Connection,
    db_path: &Path,
    form: Option<Bytes>,
    wants_json: bool,
) -> Result<Reply, ErrorBox> {
    if !apt_updates::enabled() {
        if !status_only && form.is_none() {
            if super::startup_updates::docker_enabled() {
                return Ok(super::startup_updates::docker_page());
            }
            if env::var("PXE_PACKAGE_MANAGER").as_deref() == Ok("dnf") {
                return Ok(dnf_page());
            }
        }
        return Ok(plain(
            StatusCode::NOT_FOUND,
            "Mises à jour APT indisponibles\n",
        ));
    }
    if status_only {
        if form.is_some() {
            return Ok(plain(
                StatusCode::METHOD_NOT_ALLOWED,
                "Méthode non autorisée\n",
            ));
        }
        let state = State::read(db)?;
        return status(StatusCode::OK, db, &state);
    }
    let Some(form) = form else {
        return page(db, &State::read(db)?);
    };
    let fields: Vec<_> = form_urlencoded::parse(&form).collect();
    let mut database = connect(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut state = State::read(&tx)?;
    match fields.as_slice() {
        [(key, value)] if key == "action" && matches!(value.as_ref(), "auto-enable" | "auto-disable") => {
            let automatic = value == "auto-enable";
            super::onboarding::store(&tx, AUTO_CHECK, if automatic { "on" } else { "off" })?;
            tx.commit()?;
            if wants_json {
                return json_reply(StatusCode::OK, json!({ "automatic": automatic }));
            }
        }
        [(key, value)] if key == "action" && matches!(value.as_ref(), "check" | "auto") => {
            if value == "check"
                || (check_due(&state, PERIODIC_CHECK_INTERVAL) && automatic_check(&tx)?)
            {
                queue_check(&tx, &mut state)?;
            }
            tx.commit()?;
            if value == "auto" || wants_json {
                return status(StatusCode::OK, db, &state);
            }
        }
        [(key, action), (channel_key, channel)]
            if key == "action" && action == "set-channel" && channel_key == "channel" =>
        {
            let channel = match channel.as_ref() {
                "stable" => Channel::Stable,
                "test" => Channel::Test,
                _ => return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Canal invalide\n")),
            };
            if state.phase.pending() {
                return if wants_json {
                    status(StatusCode::CONFLICT, db, &state)
                } else {
                    Ok(plain(
                        StatusCode::CONFLICT,
                        "Attendez la fin de la mise à jour avant de changer de canal.\n",
                    ))
                };
            }
            if state.channel != channel {
                state.channel = channel;
                state.candidates.clear();
                state.checked_at = 0;
                queue_check(&tx, &mut state)?;
            }
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, db, &state);
            }
        }
        [(key, action), (plan_key, plan)]
            if key == "action" && action == "install" && plan_key == "plan" =>
        {
            if state.phase.pending()
                || state.install_module
                || state.candidates.is_empty()
                || plan.as_ref() != install_plan(&state)?
            {
                if wants_json {
                    return status(StatusCode::CONFLICT, db, &state);
                }
                return Ok(plain(
                    StatusCode::CONFLICT,
                    "La mise à jour a changé. Rechargez la page.\n",
                ));
            }
            state.phase = Phase::InstallQueued;
            state.initial_setup = false;
            state.step = None;
            state.progress = None;
            state.blockers.clear();
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, db, &state);
            }
        }
        [(key, action)] if key == "action" && action == "install-ansible" => {
            if state.phase.pending() {
                return if wants_json {
                    status(StatusCode::CONFLICT, db, &state)
                } else {
                    Ok(redirect(StatusCode::SEE_OTHER, ROUTE))
                };
            }
            if apt_updates::module_installed() {
                return Ok(redirect(StatusCode::SEE_OTHER, super::ansible_settings::ROUTE));
            }
            super::onboarding::store(&tx, "ansible_enabled", "off")?;
            state.queue_module_install(false);
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, db, &state);
            }
        }
        [(key, action)] if key == "action" && action == "reboot" => {
            let Some(boot_id) = apt_updates::boot_id().filter(|_| can_reboot(&state)) else {
                return if wants_json {
                    status(StatusCode::CONFLICT, db, &state)
                } else {
                    Ok(plain(
                        StatusCode::CONFLICT,
                        "Le redémarrage du serveur est indisponible.\n",
                    ))
                };
            };
            state.phase = Phase::RebootQueued;
            state.blockers.clear();
            state.reboot_boot_id = boot_id;
            state.reboot_requested_at = tx.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, db, &state);
            }
        }
        _ => {
            return Ok(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Formulaire invalide\n",
            ))
        }
    }
    Ok(redirect(StatusCode::SEE_OTHER, ROUTE))
}

fn automatic_check(db: &Connection) -> rusqlite::Result<bool> {
    Ok(crate::setting(db, AUTO_CHECK)? != "off")
}

pub(crate) fn schedule_automatic_check(path: &Path) -> Result<(), ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if crate::setting(&tx, "wizard_completed")? == "1" && automatic_check(&tx)? {
        let mut state = State::read(&tx)?;
        if check_due(&state, LOGIN_CHECK_INTERVAL) {
            queue_check(&tx, &mut state)?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn check_due(state: &State, interval: i64) -> bool {
    let age = crate::now().saturating_sub(state.checked_at);
    !state.phase.pending() && !(0..interval).contains(&age)
}

fn queue_check(db: &Connection, state: &mut State) -> Result<(), ErrorBox> {
    if !state.phase.pending() {
        state.phase = Phase::Queued;
        state.initial_setup = false;
        state.install_module = false;
        state.activate_module = false;
        state.step = None;
        state.progress = None;
        state.blockers.clear();
        super::onboarding::store(db, apt_updates::KEY, &serde_json::to_string(state)?)?;
    }
    Ok(())
}

fn installed_versions(state: &State) -> BTreeMap<String, String> {
    let mut versions = state.installed.clone();
    for (old, new) in [
        (apt_updates::CORE, apt_updates::RENAMED_CORE),
        (apt_updates::ANSIBLE, apt_updates::RENAMED_ANSIBLE),
    ] {
        if let Some(version) = versions.remove(new) {
            versions.insert(old.into(), version);
        }
    }
    if let Ok(version) = env::var("PXE_APT_PACKAGE_VERSION") {
        versions.insert("pxe-tools".into(), version);
    }
    versions
}

/// The running TWT Deploy version, as the console shows it.
pub(super) fn console_version(db: &Connection) -> Option<String> {
    let version = State::read(db)
        .ok()
        .and_then(|state| installed_versions(&state).remove(apt_updates::CORE))
        .or_else(|| env::var("PXE_PACKAGE_VERSION").ok())
        .or_else(|| env::var("PXE_DOCKER_IMAGE_VERSION").ok())?;
    Some(version.trim().replace("~beta", " bêta "))
}

/// Where to read the source of the running version, as section 13 of the AGPL asks of modified ones.
pub(super) fn source() -> &'static str {
    static SOURCE: LazyLock<String> =
        LazyLock::new(|| source_at(&env::var("PXE_SOURCE_COMMIT").unwrap_or_default()));
    &SOURCE
}

/// The build names its commit: a test version has no tag yet.
fn source_at(commit: &str) -> String {
    if commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        format!("{REPOSITORY}/tree/{commit}")
    } else {
        REPOSITORY.to_owned()
    }
}

fn install_plan(state: &State) -> serde_json::Result<String> {
    serde_json::to_string(&(state.channel, &state.candidates))
}

fn release_notes(state: &State, installed: &BTreeMap<String, String>) -> String {
    if state.channel == Channel::Test {
        return RELEASES.to_owned();
    }
    apt_updates::version(&state.candidates, apt_updates::CORE)
        .or_else(|| apt_updates::version(&state.candidates, apt_updates::ANSIBLE))
        .or_else(|| installed.get(apt_updates::CORE))
        .filter(|version| !version.contains("+git."))
        .map(|version| format!("{RELEASES}/tag/v{}", version.replace('~', "-")))
        .unwrap_or_else(|| RELEASES.to_owned())
}

fn can_reboot(state: &State) -> bool {
    matches!(
        state.phase,
        Phase::Installed | Phase::UpToDate | Phase::RebootBusy | Phase::RebootFailed
    ) && apt_updates::reboot_required()
}

fn stage(state: &State) -> Option<u8> {
    match state.phase {
        Phase::InstallQueued => Some(1),
        Phase::Installing => match state.step {
            Some(Step::Download) => Some(2),
            Some(Step::Prepare | Step::Apply) => Some(3),
            _ => Some(1),
        },
        _ => None,
    }
}

fn progress(state: &State) -> Option<u8> {
    (state.phase == Phase::Installing)
        .then_some(state.progress.filter(|value| *value <= 100))
        .flatten()
}

#[derive(Serialize)]
struct BlockingActivity {
    title: String,
    href: String,
    /// La même destination dans la nouvelle console.
    app: String,
    detail: Option<String>,
}

fn blocked(state: &State) -> bool {
    matches!(state.phase, Phase::Busy | Phase::RebootBusy)
}

const INSTALLATION: &str = "SELECT machine_id,action_id FROM installations WHERE id=?1";
const WIPE: &str = "SELECT machine_id,action_id FROM wipes WHERE id=?1";

/// L’écran de l’opération dans la nouvelle console, rangé sous son appareil. La requête rend
/// l’appareil puis l’opération ; introuvable, on renvoie vers l’activité.
fn tracking(db: &Connection, query: &str, id: i64) -> rusqlite::Result<String> {
    let found = db
        .query_row(query, [id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?))
        })
        .optional()?;
    Ok(match found {
        Some((machine, Some(action))) => format!("/appareils/{machine}/suivi?action={action}"),
        Some((machine, None)) => format!("/appareils/{machine}"),
        None => "/activite".to_owned(),
    })
}

fn blocking_activities(db: &Connection, state: &State) -> Result<Vec<BlockingActivity>, ErrorBox> {
    let mut activities = Vec::new();
    if !blocked(state) {
        return Ok(activities);
    }

    for activity in &state.blockers {
        let id = activity.id;
        let (title, href, app, detail) = match activity.source.as_str() {
            "init_jobs" => {
                let kind: Option<String> = db
                    .query_row("SELECT job_type FROM init_jobs WHERE id=?1", [id], |row| {
                        row.get(0)
                    })
                    .optional()?;
                let label = super::jobs::title(kind.as_deref().unwrap_or_default());
                (
                    format!("{label} #{id}"),
                    format!("/jobs/{id}"),
                    format!("/activite/serveur/{id}"),
                    None,
                )
            }
            "machines" => {
                let inventory = db
                    .query_row(
                        "SELECT COALESCE(NULLIF(TRIM(hostname), ''), mac), status,
                                EXISTS(SELECT 1 FROM boot_sessions WHERE machine_id=?1)
                                OR EXISTS(SELECT 1 FROM discoveries WHERE machine_id=?1)
                         FROM machines WHERE id=?1",
                        [id],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, bool>(2)?,
                            ))
                        },
                    )
                    .optional()?;
                let (title, detail) = match inventory {
                    Some((name, status, false)) if status == "inventorying" => (
                        format!("Inventaire #{id} · {name}"),
                        Some("Détecté sur le réseau. Le serveur attend encore le démarrage du client de découverte.".to_owned()),
                    ),
                    Some((name, status, _)) => {
                        let detail = match status.as_str() {
                            "inventorying" => Some("Inventaire en cours"),
                            "installing" => Some("Installation en cours"),
                            "wiping" => Some("Effacement en cours"),
                            "testing" => Some("Diagnostic des disques en cours"),
                            _ => None,
                        };
                        (format!("Inventaire #{id} · {name}"), detail.map(str::to_owned))
                    }
                    None => (format!("Inventaire #{id}"), None),
                };
                (title, format!("/admin/inventaire/{id}"), format!("/appareils/{id}"), detail)
            }
            "os_images" => {
                let image = db
                    .query_row(
                        "SELECT distro, COALESCE(version_full, version), arch FROM os_images WHERE id=?1",
                        [id],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
                    )
                    .optional()?;
                let title = image.map_or_else(
                    || format!("Téléchargement de l’image #{id}"),
                    |(distro, version, arch)| {
                        format!(
                            "Téléchargement · {} {version} · {arch}",
                            crate::deployment_model::label(&distro)
                        )
                    },
                );
                (title, "/settings/images".to_owned(), "/systemes".to_owned(), None)
            }
            "discoveries" => {
                let machine: Option<i64> = db
                    .query_row(
                        "SELECT machine_id FROM discoveries WHERE id=?1",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let href = machine.map_or_else(
                    || "/activity".to_owned(),
                    |id| format!("/admin/inventaire/{id}"),
                );
                let app = machine.map_or_else(
                    || "/activite".to_owned(),
                    |id| format!("/appareils/{id}"),
                );
                (format!("Découverte #{id}"), href, app, None)
            }
            "actions" => (
                format!("Opération PXE #{id}"),
                format!("/tasks/{id}"),
                tracking(db, "SELECT machine_id,id FROM actions WHERE id=?1", id)?,
                None,
            ),
            "installations" => (
                format!("Installation #{id}"),
                format!("/installations/{id}"),
                tracking(db, INSTALLATION, id)?,
                None,
            ),
            "wipes" => (
                format!("Effacement des disques #{id}"),
                format!("/wipes/{id}"),
                tracking(db, WIPE, id)?,
                None,
            ),
            "disk_tests" => (
                format!("Test des disques #{id}"),
                format!("/disktests/{id}"),
                tracking(db, "SELECT machine_id,action_id FROM disk_tests WHERE id=?1", id)?,
                None,
            ),
            _ => continue,
        };
        activities.push(BlockingActivity {
            title,
            href,
            app,
            detail,
        });
    }
    Ok(activities)
}

fn status(code: StatusCode, db: &Connection, state: &State) -> Result<Reply, ErrorBox> {
    let installed = installed_versions(state);
    let candidates: BTreeMap<_, _> = PACKAGES.into_iter()
        .filter_map(|(name, _)| apt_updates::version(&state.candidates, name).map(|version| (name, version)))
        .collect();
    json_reply(
        code,
        json!({
            "phase": state.phase,
            "available": !state.install_module && !state.candidates.is_empty(),
            "message": message(state),
            "blockers": blocking_activities(db, state)?,
            "progress": progress(state),
            "stage": stage(state),
            "reboot_required": can_reboot(state),
            "release_notes": release_notes(state, &installed),
            "installed": installed,
            "install_module": state.install_module,
            "system": state.system,
            "candidates": candidates,
            "plan": install_plan(state)?,
            "channel": state.channel,
            "checked_at": state.checked_at,
            "auto_check": automatic_check(db)?,
        }),
    )
}

fn message(state: &State) -> &'static str {
    if state.install_module {
        match state.phase {
            Phase::InstallQueued => return "Préparation de l’installation du module Ansible…",
            Phase::Installing => {
                return match state.step {
                    Some(Step::Download) => "Téléchargement du module Ansible…",
                    Some(Step::Prepare) => "Vérification des dépendances du module Ansible…",
                    Some(Step::Apply) => "Installation du module Ansible…",
                    _ => "Vérification du paquet Ansible…",
                }
            }
            Phase::Installed => return "Le module Ansible est installé.",
            Phase::Unavailable => return "Le module Ansible est introuvable dans le dépôt APT signé de TWT Deploy.",
            Phase::Failed if matches!(state.step, None | Some(Step::Verify)) => {
                return "Impossible de préparer l’installation du module Ansible.";
            }
            _ => {}
        }
    }
    match state.phase {
        Phase::Idle => "Recherchez les nouvelles versions pour cette instance.",
        Phase::Queued | Phase::Checking => "Recherche des mises à jour…",
        Phase::InstallQueued => "Préparation de l’installation…",
        Phase::Installing => match state.step {
            Some(Step::Download) => "Téléchargement des paquets…",
            Some(Step::Prepare) => "Vérification des dépendances…",
            Some(Step::Apply) => "Installation des paquets…",
            _ => "Vérification de la version à installer…",
        },
        Phase::Available => "Une mise à jour est disponible pour TWT Deploy ou ses modules.",
        Phase::UpToDate => "TWT Deploy et les modules installés sont à jour.",
        Phase::Installed => "Mise à jour terminée.",
        Phase::Busy => "Des tâches PXE sont en cours. Réessayez lorsqu’elles sont terminées.",
        Phase::Changed => "La version proposée a changé. Vérifiez-la avant de l’installer.",
        Phase::Failed => match state.step {
            Some(Step::Download) => "Le téléchargement des paquets a échoué.",
            Some(Step::Prepare | Step::Apply) => "L’installation a échoué. Consultez le journal.",
            _ => "Impossible de vérifier les mises à jour. Réessayez.",
        },
        Phase::Unavailable => "Dépôt APT de TWT Deploy indisponible. Vérifiez sa configuration.",
        Phase::RebootQueued => "Demande de redémarrage en cours…",
        Phase::Rebooting => "Redémarrage du serveur…",
        Phase::RebootBusy => {
            "Des tâches PXE sont en cours. Réessayez le redémarrage lorsqu’elles sont terminées."
        }
        Phase::RebootFailed => "Le serveur n’a pas redémarré. Réessayez ou consultez le journal.",
    }
}

fn page(db: &Connection, state: &State) -> Result<Reply, ErrorBox> {
    let phase = serde_json::to_string(&state.phase)?;
    let pending = state.phase.pending();
    let disabled = if pending { " disabled" } else { "" };
    let installed = installed_versions(state);
    let available = !state.install_module && !state.candidates.is_empty();
    let automatic = automatic_check(db)?;
    let mut html = format!(
        r#"<div class="update-layout" data-update-phase="{}"><section class="panel update-center" aria-labelledby="update-heading">
<header class="update-status">
<div class="update-header"><h2 id="update-heading">État des paquets</h2>
<a class="update-link" data-update-notes href=""#,
        phase.trim_matches('"'),
    );
    escape(&mut html, &release_notes(state, &installed));
    let percent = progress(state);
    write!(
        html,
        r#"">{notes_icon}Notes de version</a></div>
<div class="update-state">
<p class="update-message" id="update-message" data-update-message role="status">{}</p>
<span class="update-percent" aria-hidden="true" data-update-percent>{}</span>
</div>
<div class="update-progress" data-update-activity{}>
<div class="update-progress-row">
<progress id="update-progress" max="100" aria-labelledby="update-message" data-update-progress"#,
        message(state),
        percent
            .map(|value| format!("{value} %"))
            .unwrap_or_default(),
        if pending { "" } else { " hidden" },
        notes_icon = ui::icon(
            "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z M14 2v6h6 M8 13h8 M8 17h8"
        ),
    )?;
    if let Some(percent) = percent {
        write!(html, r#" value="{percent}""#)?;
    }
    html.push_str("></progress></div></div></header>");
    let blockers = blocking_activities(db, state)?;
    write!(
        html,
        r#"<section class="update-blockers" data-update-blockers aria-labelledby="update-blockers-heading"{}>
<h3 id="update-blockers-heading">Blocages à la dernière tentative</h3>
<p class="update-blockers-empty" data-update-blockers-empty{}>Aucun détail n’a été enregistré. <a href="/activity">Consulter l’activité</a></p>
<ul role="list" data-update-blockers-list{}>"#,
        if blocked(state) { "" } else { " hidden" },
        if blockers.is_empty() { "" } else { " hidden" },
        if blockers.is_empty() { " hidden" } else { "" },
    )?;
    for blocker in blockers {
        html.push_str(r#"<li><a href=""#);
        escape(&mut html, &blocker.href);
        html.push_str(r#"">"#);
        escape(&mut html, &blocker.title);
        html.push_str("</a>");
        if let Some(detail) = blocker.detail {
            html.push_str("<span>");
            escape(&mut html, &detail);
            html.push_str("</span>");
        }
        html.push_str("</li>");
    }
    html.push_str(r#"</ul></section><dl class="update-packages">"#);
    for (package, label) in PACKAGES {
        let installed = installed.get(package);
        let available = apt_updates::version(&state.candidates, package);
        let hidden = if package == apt_updates::ANSIBLE
            && !state.install_module
            && installed.is_none()
            && available.is_none()
        {
            " hidden"
        } else {
            ""
        };
        write!(
            html,
            r#"<div class="update-package" data-update-package="{package}"{hidden}><dt><span>{label}</span>"#
        )?;
        if package == apt_updates::ANSIBLE {
            write!(
                html,
                r#"<a class="update-link" href="{}">Paramètres du module</a>"#,
                super::ansible_settings::ROUTE,
            )?;
        }
        html.push_str(
            r#"</dt><dd><div><span>Version installée</span> <strong data-update-installed>"#,
        );
        let fallback = if package == "pxe-tools" { "À vérifier" } else { "—" };
        escape(&mut html, installed.map_or(fallback, String::as_str));
        html.push_str(
            r#"</strong></div><div><span>Version disponible</span> <strong data-update-candidate>"#,
        );
        escape(&mut html, available.map_or("—", String::as_str));
        html.push_str("</strong></div></dd></div>");
    }
    write!(
        html,
        r##"</dl>
<footer class="update-actions">
<form method="post" action="{ROUTE}" data-update-action="check">
<input type="hidden" name="action" value="check"><button class="button--quiet"{disabled}>Vérifier les mises à jour</button></form>
<a class="button" href="#update-review" data-update-review-open{review_hidden}>Voir la mise à jour</a>
{preferences}</footer>
<form class="update-channel" method="post" action="{ROUTE}" data-update-channel>
<input type="hidden" name="action" value="set-channel">
<label class="field">Canal de mise à jour
<select name="channel"{disabled}>
<option value="stable"{stable_selected}>Stable</option>
<option value="test"{test_selected}>Test</option>
</select></label>
<button class="button--quiet"{disabled}>Enregistrer le canal</button>
<p>Le retour à Stable conserve la version installée jusqu’à une mise à jour plus récente.</p>
</form>
<div class="update-diagnostic" data-update-diagnostic{}>
<details><summary>Consulter le journal sur le serveur</summary>
<pre><code>sudo journalctl -u pxe-tools-apt-update.service -n 60 --no-pager</code></pre></details></div>"##,
        if matches!(state.phase, Phase::Failed | Phase::RebootFailed) {
            ""
        } else {
            " hidden"
        },
        review_hidden = if available { "" } else { " hidden" },
        preferences = update_preferences(automatic),
        stable_selected = if state.channel == Channel::Stable { " selected" } else { "" },
        test_selected = if state.channel == Channel::Test { " selected" } else { "" },
    )?;
    write!(
        html,
        r#"<section class="update-restart" data-update-restart{} aria-labelledby="update-restart-heading">
<h3 id="update-restart-heading">Redémarrage du serveur requis</h3>
<p>Le système demande un redémarrage pour appliquer les changements. La console et le démarrage PXE seront temporairement indisponibles.</p>
<details>
<summary>Redémarrer le serveur</summary>
<form method="post" action="{ROUTE}" data-update-action="reboot">
<input type="hidden" name="action" value="reboot"><button>Confirmer le redémarrage</button></form>
</details></section>"#,
        if can_reboot(state) { "" } else { " hidden" },
    )?;
    if pending {
        write!(
            html,
            r#"<noscript><p class="update-diagnostic"><a href="{ROUTE}">Recharger la page pour consulter le résultat</a></p></noscript>"#
        )?;
    }
    html.push_str("</section>");
    system_section(&mut html, &state.system)?;
    review(&mut html, state, &installed, available, disabled, automatic)?;
    html.push_str("</div>");
    Ok(ui::page(ui::ConsoleSection::Updates, "Mises à jour", &html))
}

fn update_preferences(automatic: bool) -> String {
    let action = if automatic { "auto-disable" } else { "auto-enable" };
    format!(
        r#"<form class="update-preferences" method="post" action="{ROUTE}" data-update-preferences>
<button class="update-switch" type="submit" role="switch" aria-checked="{automatic}" name="action" value="{action}"><span aria-hidden="true"></span>Vérifier automatiquement les mises à jour</button>
<p class="update-preference-feedback" role="status"></p></form>"#,
    )
}

fn review(
    html: &mut String,
    state: &State,
    installed: &BTreeMap<String, String>,
    available: bool,
    disabled: &str,
    automatic: bool,
) -> Result<(), ErrorBox> {
    let changes: Vec<_> = PACKAGES.into_iter()
        .filter_map(|(package, label)| {
            apt_updates::version(&state.candidates, package)
                .filter(|_| available)
                .map(|version| (package, label, version.as_str()))
        })
        .collect();
    let (primary, _, candidate) = changes.first().copied().unwrap_or((PACKAGES[0].0, PACKAGES[0].1, "—"));
    let title = if primary == apt_updates::ANSIBLE {
        "Mise à jour du module Ansible"
    } else {
        "Mise à jour de TWT Deploy"
    };

    write!(html, r##"<dialog id="update-review" class="update-review" aria-labelledby="update-review-title">
<header class="update-review-header">
<h2 id="update-review-title" tabindex="-1" autofocus>{title}</h2>
<div class="update-review-tools">
<span class="update-review-installed" title="Version installée" data-update-review-installed>"##)?;
    escape(html, installed.get(primary).map_or("—", String::as_str));
    write!(html, r##"</span>
<a class="button button--quiet update-review-close" href="#update-heading" data-update-review-close aria-label="Fermer">{}</a>
</div></header>
<div class="update-review-body">
<div class="update-review-available">{}
<span>Nouvelle version disponible</span><strong data-update-review-candidate>"##,
        ui::icon("M6 6l12 12M18 6L6 18"),
        ui::icon("M12 3v12m-5-5 5 5 5-5 M4 16v4h16v-4"),
    )?;
    escape(html, candidate);
    write!(html, r#"</strong></div>
<div class="update-review-summary">
<p>La console peut être momentanément indisponible pendant l’installation.</p>
<dl class="update-review-versions" data-update-review-list{}>"#,
        if changes.len() > 1 { "" } else { " hidden" },
    )?;
    for (package, label, version) in changes.into_iter().skip(1) {
        write!(html, "<div><dt>{label}</dt><dd><span>Installée</span><strong>")?;
        escape(html, installed.get(package).map_or("—", String::as_str));
        html.push_str("</strong></dd><dd><span>Disponible</span><strong>");
        escape(html, version);
        html.push_str("</strong></dd></div>");
    }
    write!(html, r#"</dl></div><div class="update-review-info">{}<p>Avant l’installation, consultez les <a data-update-notes href=""#,
        ui::icon("M12 11v5 M12 8h.01 M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0"),
    )?;
    escape(html, &release_notes(state, installed));
    write!(html, r##"">notes de version</a>.</p></div>
{}
</div><footer class="update-review-actions">
<a class="button button--quiet" href="#update-heading" data-update-review-close>Annuler</a>
<form method="post" action="{ROUTE}" data-update-action="install"{}>
<input type="hidden" name="action" value="install"><input type="hidden" name="plan" value=""##,
        update_preferences(automatic),
        if available { "" } else { " hidden" },
    )?;
    escape(html, &install_plan(state)?);
    write!(html, r#""><button{disabled}>Installer la mise à jour</button></form></footer></dialog>"#)?;
    Ok(())
}

fn system_section(html: &mut String, system: &SystemUpdates) -> std::fmt::Result {
    html.push_str(r#"<section class="panel update-system" aria-labelledby="update-system-title">
<header class="update-header"><h2 id="update-system-title">Système du serveur</h2>
<span class="update-system-version" data-update-system-name>"#);
    escape(html, &system.name);
    write!(html, r#"</span></header>
<div class="update-system-release" data-update-system-release{}>
<strong data-update-debian-version>"#,
        if system.debian_available.is_some() { "" } else { " hidden" },
    )?;
    if let Some(version) = &system.debian_available {
        html.push_str("Debian ");
        escape(html, version);
        html.push_str(" est disponible");
    }
    html.push_str(r#"</strong><a class="update-link" href="https://www.debian.org/releases/stable/">Notes de Debian</a></div>
<p class="update-system-status" data-update-system-status role="status">"#);
    match system.packages.as_deref() {
        None if system.name.is_empty() => html.push_str("Vérifiez les mises à jour pour consulter les paquets du serveur."),
        None => html.push_str("Impossible de lire les mises à jour système dans les index APT locaux."),
        Some([]) => html.push_str("Aucune mise à jour système dans les index APT locaux."),
        Some([_]) => html.push_str("1 paquet système peut être mis à jour."),
        Some(packages) => write!(html, "{} paquets système peuvent être mis à jour.", packages.len())?,
    }
    write!(html, r#"</p><details class="update-system-details" data-update-system-details{}>
<summary>Afficher les paquets</summary>
<div class="update-system-table"><table aria-label="Mises à jour système"><thead>
<tr><th scope="col">Paquet</th><th scope="col">Installée</th><th scope="col">Disponible</th></tr>
</thead><tbody data-update-system-packages>"#,
        if system.packages.as_ref().is_some_and(|packages| !packages.is_empty()) { "" } else { " hidden" },
    )?;
    for package in system.packages.iter().flatten() {
        html.push_str(r#"<tr><th scope="row">"#);
        escape(html, &package.name);
        html.push_str("</th><td>");
        escape(html, &package.installed);
        html.push_str("</td><td>");
        escape(html, &package.candidate);
        html.push_str("</td></tr>");
    }
    html.push_str(r#"</tbody></table></div></details>
<p class="update-system-help">Les paquets système sont affichés d’après les index APT locaux. Leur installation se fait depuis le gestionnaire de paquets du serveur.</p>
</section>"#);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apt_updates::BlockerRef;

    #[test]
    fn both_package_names_keep_the_console_labels_and_release_notes() {
        let state: State = serde_json::from_str(
            r#"{"installed":{"pxe-tools-ansible":"1.0","twt-deploy-ansible":"1.1"},
                 "candidates":{"twt-deploy-ansible":"1.2"}}"#,
        )
        .unwrap();
        let installed = installed_versions(&state);
        assert_eq!(installed[apt_updates::ANSIBLE], "1.1");
        assert!(!installed.contains_key(apt_updates::RENAMED_ANSIBLE));
        assert_eq!(release_notes(&state, &installed), format!("{RELEASES}/tag/v1.2"));
        let mut html = String::new();
        review(&mut html, &state, &installed, true, "", false).unwrap();
        assert!(html.contains("Mise à jour du module Ansible"));
        assert!(html.contains(">1.2</strong>"));
    }

    #[test]
    fn the_source_link_follows_the_running_commit() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(source_at(commit), format!("{REPOSITORY}/tree/{commit}"));
        for unknown in ["", "0123456", "../../other/project/tree/0123456789abcdef"] {
            assert_eq!(source_at(unknown), REPOSITORY);
        }
    }

    #[test]
    fn apt_update_explains_a_dhcp_only_inventory_blocker() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO machines(id,mac,status) VALUES(2,'02:00:00:00:00:33','inventorying');
             INSERT INTO init_jobs(id,job_type,status) VALUES(8,'bootstrap:refresh_catalog_v2','running');",
        ).unwrap();
        let mut state: State = serde_json::from_str(r#"{"phase":"busy"}"#).unwrap();
        assert!(blocking_activities(&db, &state).unwrap().is_empty());
        state.blockers = vec![
            BlockerRef {
                source: "init_jobs".to_owned(),
                id: 8,
            },
            BlockerRef {
                source: "machines".to_owned(),
                id: 2,
            },
        ];
        let entries = blocking_activities(&db, &state).unwrap();
        assert_eq!(entries[0].href, "/jobs/8");
        assert_eq!(entries[0].app, "/activite/serveur/8");
        assert_eq!(entries[1].app, "/appareils/2");
        assert_eq!(entries[0].title, "Mise à jour de la liste des systèmes #8");
        assert_eq!(entries[1].href, "/admin/inventaire/2");
        assert_eq!(entries[1].title, "Inventaire #2 · 02:00:00:00:00:33");
        assert!(entries[1]
            .detail
            .as_deref()
            .unwrap()
            .contains("démarrage du client de découverte"));
        state.phase = Phase::Available;
        assert!(blocking_activities(&db, &state).unwrap().is_empty());
    }

    #[test]
    fn chaque_blocage_mene_a_son_ecran_de_la_nouvelle_console() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO machines(id,mac,status) VALUES(2,'02:00:00:00:00:33','installing');
             INSERT INTO actions(id,machine_id,type,token) VALUES(14,2,'install','jeton-fictif');
             INSERT INTO installations(id,machine_id,action_id) VALUES(5,2,14);
             INSERT INTO wipes(id,machine_id,disks_json,wipe_mode) VALUES(6,2,'[]','partial');",
        )
        .unwrap();
        let mut state: State = serde_json::from_str(r#"{"phase":"busy"}"#).unwrap();
        state.blockers = [("actions", 14), ("installations", 5), ("wipes", 6), ("disk_tests", 9)]
            .map(|(source, id)| BlockerRef {
                source: source.to_owned(),
                id,
            })
            .into();
        let routes: Vec<_> = blocking_activities(&db, &state)
            .unwrap()
            .into_iter()
            .map(|entry| entry.app)
            .collect();
        assert_eq!(
            routes,
            [
                "/appareils/2/suivi?action=14",
                "/appareils/2/suivi?action=14",
                "/appareils/2",
                "/activite",
            ]
        );
    }
}
