// SPDX-License-Identifier: AGPL-3.0-only

use super::{admin::escape, plain, ui, ErrorBox, Reply};
use crate::{apt_updates::{self, Phase, State, Step}, configured_database, connect};
use hyper::StatusCode;
use serde_json::{json, Value};
use rusqlite::{OpenFlags, TransactionBehavior};
use serde::Deserialize;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

pub(super) const STATUS: &str = "/init/update-status";
pub(super) const RETRY: &str = "/init/update-retry";
pub(super) const INSTALL: &str = "/init/update-install";
const DOCKER_IMAGE: &str = "ghcr.io/twtcloud/twt-deploy";
const RELEASES: &str = "https://github.com/TWTCloud/twt-deploy/releases/tag/";
const RESULT_LIFETIME: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Channel {
    Apt,
    Docker,
}

#[derive(Clone, Deserialize)]
struct Versions {
    installed: String,
    candidate: Option<String>,
    package: Option<String>,
    #[serde(default)]
    channel: apt_updates::Channel,
}

#[derive(Clone)]
enum Check {
    Idle,
    Checking,
    Finished(Versions),
    Unavailable,
}

struct CheckState {
    result: Check,
    finished_at: Option<Instant>,
}

static CHECK: Mutex<CheckState> = Mutex::new(CheckState {
    result: Check::Idle,
    finished_at: None,
});

fn channel() -> Option<Channel> {
    if crate::apt_updates::enabled() {
        Some(Channel::Apt)
    } else if docker_enabled() {
        Some(Channel::Docker)
    } else {
        None
    }
}

pub(super) fn docker_enabled() -> bool {
    env::var("PXE_SETUP_IN_CONTAINER").as_deref() == Ok("1")
}

pub(super) fn check_installed_docker(config: &Path) {
    if channel() == Some(Channel::Docker) {
        let config = config.to_owned();
        tokio::spawn(async move {
            if !super::setup::before_account(&config).await {
                start(Channel::Docker, false);
            }
        });
    }
}

fn start(channel: Channel, retry: bool) -> Check {
    let Ok(mut state) = CHECK.lock() else {
        return Check::Unavailable;
    };
    if matches!(state.result, Check::Checking)
        || (!retry && state.finished_at.is_some_and(|time| time.elapsed() < RESULT_LIFETIME))
    {
        return state.result.clone();
    }
    state.result = Check::Checking;
    tokio::spawn(async move {
        let found = tokio::task::spawn_blocking(move || probe(channel))
            .await
            .ok()
            .flatten()
            .map_or(Check::Unavailable, Check::Finished);
        if let Ok(mut state) = CHECK.lock() {
            state.result = found;
            state.finished_at = Some(Instant::now());
        }
    });
    Check::Checking
}

fn probe(channel: Channel) -> Option<Versions> {
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["25s", "/usr/bin/python3", "-B"]);
    match channel {
        Channel::Apt => {
            command.args([
                "/usr/lib/pxe-tools/native/apt-console-update.py",
                "--probe-available",
            ]);
        }
        Channel::Docker => {
            let packaged = env::var("PXE_DOCKER_IMAGE_VERSION").ok()?;
            let scripts = env::var_os("BOOTSTRAP_SCRIPTS_DIR")
                .map_or_else(|| PathBuf::from("/opt/pxe-tools/scripts"), PathBuf::from);
            command
                .arg(scripts.join("docker-update.py"))
                .arg(packaged.trim());
        }
    }
    let output = command.output().ok()?;
    if !output.status.success() || output.stdout.len() > 1024 {
        return None;
    }
    let versions: Versions = serde_json::from_slice(&output.stdout).ok()?;
    if !version(&versions.installed)
        || versions
            .candidate
            .as_deref()
            .is_some_and(|tag| !version(tag))
    {
        return None;
    }
    Some(versions)
}

fn version(value: &str) -> bool {
    let tag = value.strip_prefix('v').unwrap_or(value);
    !tag.is_empty()
        && tag.len() <= 128
        && tag.as_bytes()[0].is_ascii_digit()
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".+~:-".contains(&byte))
}

fn checked() -> Check {
    CHECK
        .lock()
        .map_or(Check::Unavailable, |state| state.result.clone())
}

pub(super) fn docker_candidate() -> Option<String> {
    match checked() {
        Check::Finished(versions) if docker_enabled() => versions.candidate,
        _ => None,
    }
}

/// The installation to queue when `candidate` is still the version on offer.
pub(super) fn approved_apt_offer(candidate: &str) -> Option<State> {
    if channel() != Some(Channel::Apt) {
        return None;
    }
    match checked() {
        Check::Finished(release) => initial_state(&release, candidate),
        _ => None,
    }
}

fn initial_state(release: &Versions, candidate: &str) -> Option<State> {
    let package = match release.package.as_deref() {
        None | Some(apt_updates::CORE) => apt_updates::CORE,
        Some(apt_updates::RENAMED_CORE) => apt_updates::RENAMED_CORE,
        _ => return None,
    };
    (release.candidate.as_deref() == Some(candidate)).then(|| State {
        phase: Phase::InstallQueued,
        channel: release.channel,
        candidate_channel: release.channel,
        source_channel: release.channel,
        initial_setup: true,
        installed: [(package.to_owned(), release.installed.clone())].into(),
        candidates: [(package.to_owned(), candidate.to_owned())].into(),
        ..State::default()
    })
}

fn initial_update(config: &Path, retry: bool) -> Result<Option<State>, ErrorBox> {
    let Some(path) = configured_database(config) else {
        return Ok(None);
    };
    let mode = if retry {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut db = connect(&path, mode | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    if !retry {
        let state = State::read(&db)?;
        return Ok(state.initial_setup.then_some(state));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut state = State::read(&tx)?;
    if state.initial_setup && matches!(state.phase, Phase::Failed | Phase::Unavailable | Phase::Changed | Phase::Busy | Phase::UpToDate) {
        state.initial_setup = false;
        super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
    }
    tx.commit()?;
    Ok(state.initial_setup.then_some(state))
}

async fn apt_initial_update(channel: Channel, config: &Path, retry: bool) -> Result<Option<State>, ErrorBox> {
    if channel != Channel::Apt {
        return Ok(None);
    }
    let config = config.to_owned();
    tokio::task::spawn_blocking(move || initial_update(&config, retry)).await?
}

fn versions(versions: &Versions, candidate: &str) -> String {
    let mut html = String::from("<p>Version disponible <strong>");
    escape(&mut html, candidate);
    html.push_str("</strong><br>Version installée ");
    escape(&mut html, &versions.installed);
    html.push_str("</p>");
    html
}

fn docker_instructions(candidate: &str) -> String {
    let mut html = String::from(r#"<p>Sur l’hôte Docker, mettez à jour l’image de TWT Deploy dans la configuration du projet Compose. Avec le fichier Compose fourni, renseignez <code>PXE_TOOLS_IMAGE</code> avec cette valeur.</p><pre><code>"#);
    escape(&mut html, &format!("{DOCKER_IMAGE}:{candidate}"));
    html.push_str(r#"</code></pre><p>Dans le dossier du projet, relancez le service en conservant ses volumes.</p><pre><code>docker compose -f compose/docker-compose.yml up -d --pull always pxe-tools</code></pre>"#);
    html.push_str(r#"<p><a href=""#);
    escape(&mut html, &format!("{RELEASES}{candidate}"));
    html.push_str(r#"">Notes de version</a></p>"#);
    html
}

const CONTINUE: &str = r#"<div class="form-actions wizard-footer"><a class="button" href="/init/code" data-setup-next>Commencer</a></div>"#;
const PENDING: &str = r#"<p class="wizard-catalog-loading" data-startup-pending><span aria-hidden="true"></span>Recherche d’une mise à jour…</p>
<noscript><p><a href="/init/welcome">Actualiser le résultat</a></p></noscript>"#;
const UNAVAILABLE: &str = r#"<h2>Vérification indisponible</h2>
<p>TWT Deploy n’a pas pu vérifier les mises à jour. Vérifiez la connexion Internet du serveur ou passez à la configuration.</p>
<form class="form-actions wizard-footer" method="post" action="/init/update-retry" data-startup-retry>
<a class="button button--quiet" href="/init/code" data-setup-next>Passer</a><button type="submit">Réessayer</button></form>"#;
const INSTALL_PENDING: &str = r#"<h2>Préparation de la mise à jour</h2><p>TWT Deploy vérifie le paquet signé avant son installation.</p>"#;
const RECONNECTING: &str = r#"<h2>Reconnexion à TWT Deploy</h2><p class="wizard-catalog-loading"><span aria-hidden="true"></span>La console peut être brièvement indisponible pendant la mise à jour.</p>"#;
const AUTHORIZE: &str = r#"<h2>Autoriser la mise à jour</h2>
<p>Sur le serveur, exécutez <code>sudo pxe-tools setup</code> et ouvrez le lien affiché pour lancer la mise à jour.</p>
<div class="form-actions wizard-footer"><a class="button button--quiet" href="/init/code" data-setup-next>Passer</a></div>"#;
const RETRY_INSTALL: &str = r#"<form class="form-actions wizard-footer" method="post" action="/init/update-retry" data-startup-retry>
<a class="button button--quiet" href="/init/code" data-setup-next>Passer</a><button type="submit">Vérifier à nouveau</button></form>"#;
const INSTALL_ERROR: &str = r#"<h2>La mise à jour n’a pas abouti</h2>
<p>Vérifiez à nouveau la version disponible ou poursuivez la configuration.</p>"#;
const INSTALL_TIMEOUT: &str = r#"<h2>État de la mise à jour indisponible</h2>
<p>Rechargez l’accueil pour vérifier si la console est de nouveau accessible.</p>
<div class="form-actions wizard-footer"><a class="button" href="/init/welcome">Actualiser l’état</a></div>"#;

fn install_action(channel: Channel, candidate: &str) -> String {
    if channel == Channel::Docker {
        return format!(
            r#"<div class="form-actions wizard-footer">
<a class="button button--quiet" href="/init/code" data-setup-next>Passer</a>
<details class="welcome-update-instructions"><summary class="button">Voir les instructions Docker</summary>{}</details>
</div>"#,
            docker_instructions(candidate)
        );
    }
    let mut value = String::new();
    escape(&mut value, candidate);
    format!(
        r#"<form class="form-actions wizard-footer" method="post" action="{INSTALL}" data-startup-install>
<input type="hidden" name="version" value="{value}">
<a class="button button--quiet" href="/init/code" data-setup-next>Passer</a><button type="submit">Mettre à jour</button></form>"#
    )
}

fn welcome_result(channel: Channel, check: &Check) -> String {
    match check {
        Check::Checking => PENDING.to_owned(),
        Check::Unavailable => UNAVAILABLE.to_owned(),
        Check::Finished(release) => match release.candidate.as_deref() {
            Some(candidate) => format!("<h2>Mise à jour disponible</h2>{}{}",
                versions(release, candidate), install_action(channel, candidate)),
            None => format!(r#"<p class="welcome-update-current">TWT Deploy est à jour.</p>{CONTINUE}"#),
        },
        Check::Idle => CONTINUE.to_owned(),
    }
}

fn install_result(state: &State, running_version: Option<&str>) -> (bool, String) {
    if state.phase == Phase::Installed && apt_updates::version(&state.installed, apt_updates::CORE).map(String::as_str) == running_version
        && running_version.is_some()
    {
        let mut installed = String::new();
        escape(&mut installed, running_version.unwrap_or_default());
        return (false, format!(r#"<div data-startup-installed><h2>Mise à jour terminée</h2>
<p>TWT Deploy {installed} est prêt. Récupérez le code actuel dans le terminal du serveur.</p>{CONTINUE}</div>"#));
    }
    if state.phase == Phase::Installed {
        return (true, format!(r#"<div data-startup-installing>{RECONNECTING}</div>"#));
    }
    if matches!(state.phase, Phase::InstallQueued | Phase::Installing) {
        let (heading, message) = match state.step {
            Some(Step::Download) => ("Téléchargement de la mise à jour", "Le paquet provient du dépôt APT signé de TWT Deploy."),
            Some(Step::Prepare) => ("Préparation de l’installation", "APT vérifie les dépendances."),
            Some(Step::Apply) => ("Installation de la mise à jour", "La console peut être brièvement indisponible."),
            _ => ("Préparation de la mise à jour", "TWT Deploy vérifie le paquet signé avant son installation."),
        };
        let value = state.progress.map_or_else(String::new, |percent| format!(r#" value="{percent}""#));
        let percent = state.progress.map_or_else(String::new, |percent| format!("{percent} %"));
        return (true, format!(r#"<div data-startup-installing><h2>{heading}</h2><p>{message}</p>
<div class="update-progress"><div class="update-progress-row"><progress max="100"{value} aria-label="{heading}"></progress><span aria-hidden="true">{percent}</span></div></div>
<noscript><p><a href="/init/welcome">Actualiser le résultat</a></p></noscript></div>"#));
    }
    let explanation = match state.phase {
        Phase::Busy => "<h2>Le serveur est occupé</h2><p>Attendez la fin des opérations en cours, puis vérifiez à nouveau.</p>",
        Phase::Changed | Phase::UpToDate => "<h2>L’offre de mise à jour a changé</h2><p>Vérifiez à nouveau la version disponible avant d’installer.</p>",
        _ => INSTALL_ERROR,
    };
    (false, format!("{explanation}{RETRY_INSTALL}"))
}

async fn render_initial_update(channel: Channel, config: &Path) -> Option<(bool, String)> {
    match apt_initial_update(channel, config, false).await {
        Ok(Some(update)) => Some(install_result(&update, env::var("PXE_APT_PACKAGE_VERSION").ok().as_deref())),
        Ok(None) => None,
        Err(error) => {
            eprintln!("Initial APT update status: {error}");
            Some((false, format!("{INSTALL_ERROR}{RETRY_INSTALL}")))
        }
    }
}

pub(super) async fn welcome_notice(config: &Path) -> String {
    let Some(channel) = channel() else {
        return CONTINUE.to_owned();
    };
    let html = if let Some((_, html)) = render_initial_update(channel, config).await {
        html
    } else {
        welcome_result(channel, &start(channel, false))
    };
    format!(
        r#"<div class="welcome-update" data-startup-update aria-live="polite">{}</div>
<template id="startup-pending">{PENDING}</template><template id="startup-unavailable">{UNAVAILABLE}</template>
<template id="startup-installing">{INSTALL_PENDING}</template><template id="startup-reconnecting">{RECONNECTING}</template>
<template id="startup-authorize">{AUTHORIZE}</template><template id="startup-install-error">{INSTALL_ERROR}{RETRY_INSTALL}</template>
<template id="startup-install-timeout">{INSTALL_TIMEOUT}</template>"#,
        html
    )
}

pub(super) async fn retry(config: &Path) -> Reply {
    if channel().is_none() {
        return super::setup::not_found();
    }
    if check_again(config).await {
        super::setup::redirect(StatusCode::SEE_OTHER, "/init/welcome")
    } else {
        plain(StatusCode::SERVICE_UNAVAILABLE, "Vérification indisponible\n")
    }
}

/// Forgets a stopped installation, then looks for the current offer.
pub(super) async fn check_again(config: &Path) -> bool {
    let Some(channel) = channel() else {
        return true;
    };
    match apt_initial_update(channel, config, true).await {
        Ok(None) => { start(channel, true); }
        Ok(Some(_)) => {}
        Err(error) => {
            eprintln!("Initial APT update retry: {error}");
            return false;
        }
    }
    true
}

/// Starts the search early: its answer is usually there once the code has been typed.
pub(super) fn prepare() {
    if let Some(channel) = channel() {
        start(channel, false);
    }
}

/// The same states as `welcome_notice`, for the React console.
pub(super) async fn view(config: &Path) -> Value {
    let Some(channel) = channel() else {
        return json!({ "state": "none" });
    };
    let running = env::var("PXE_APT_PACKAGE_VERSION").ok();
    match apt_initial_update(channel, config, false).await {
        Ok(update) => describe(channel, update.as_ref(), &checked(), running.as_deref()),
        Err(error) => {
            eprintln!("Initial APT update status: {error}");
            json!({ "state": "failed" })
        }
    }
}

fn describe(channel: Channel, update: Option<&State>, check: &Check, running: Option<&str>) -> Value {
    if let Some(update) = update {
        let version = |versions: &std::collections::BTreeMap<String, String>| apt_updates::version(versions, apt_updates::CORE).cloned();
        let state = match update.phase {
            Phase::Installed if running.is_some() && version(&update.installed).as_deref() == running => "installed",
            Phase::Installed => "restarting",
            Phase::InstallQueued | Phase::Installing => "installing",
            Phase::Busy => "busy",
            Phase::Changed | Phase::UpToDate => "changed",
            _ => "failed",
        };
        return json!({
            "state": state,
            "installed": version(&update.installed),
            "candidate": version(&update.candidates),
            "step": update.step,
            "progress": update.progress,
        });
    }
    match check {
        Check::Checking | Check::Idle => json!({ "state": "checking" }),
        Check::Unavailable => json!({ "state": "unavailable" }),
        Check::Finished(Versions { installed, candidate: None, .. }) => json!({ "state": "current", "installed": installed }),
        Check::Finished(Versions { installed, candidate: Some(candidate), .. }) => json!({
            "state": "available",
            "installed": installed,
            "candidate": candidate,
            "image": (channel == Channel::Docker).then(|| format!("{DOCKER_IMAGE}:{candidate}")),
        }),
    }
}

pub(super) async fn status(config: &Path) -> Reply {
    let Some(channel) = channel() else {
        return super::setup::not_found();
    };
    let (pending, html) = if let Some(rendered) = render_initial_update(channel, config).await {
        rendered
    } else {
        let check = checked();
        (matches!(check, Check::Checking), welcome_result(channel, &check))
    };
    let status = if pending {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    let mut reply = plain(status, "");
    reply.headers_mut().insert(
        hyper::header::CONTENT_TYPE,
        hyper::header::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    reply.headers_mut().insert(
        hyper::header::CACHE_CONTROL,
        hyper::header::HeaderValue::from_static("no-store"),
    );
    *reply.body_mut() = super::bytes(html);
    reply
}

pub(super) fn docker_page() -> Reply {
    let html = match checked() {
        Check::Finished(release) => release.candidate.as_deref().map_or_else(
            || format!("<p>Vous utilisez la dernière image proposée pour ce canal.</p><p>Version installée {}</p>", release.installed),
        |candidate| versions(&release, candidate) + &docker_instructions(candidate),
        ),
        Check::Checking => String::from("<p>Recherche d’une nouvelle image Docker…</p>"),
        _ => String::from("<p>La vérification de l’image Docker est indisponible.</p>"),
    };
    ui::page(
        ui::ConsoleSection::Updates,
        "Mises à jour",
        &format!(r#"<section class="panel">{html}</section>"#),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_saved_package_names_report_a_completed_installation() {
        for package in ["pxe-tools", "twt-deploy"] {
            let update: State = serde_json::from_str(&format!(
                r#"{{"phase":"installed","installed":{{"{package}":"1.1"}}}}"#
            )).unwrap();
            assert_eq!(describe(Channel::Apt, Some(&update), &Check::Idle, Some("1.1"))["state"], "installed");
            assert!(!install_result(&update, Some("1.1")).0);
        }
    }

    #[test]
    fn each_answer_names_one_screen() {
        let offer = Check::Finished(Versions { installed: "1.0".into(), candidate: Some("1.1".into()), package: None, channel: apt_updates::Channel::default() });
        let state = |channel, update: Option<&State>, check: &Check| describe(channel, update, check, Some("1.1"));
        assert_eq!(state(Channel::Apt, None, &Check::Idle)["state"], "checking");
        assert_eq!(state(Channel::Apt, None, &Check::Unavailable)["state"], "unavailable");
        assert_eq!(state(Channel::Apt, None, &offer), json!({"state": "available", "installed": "1.0", "candidate": "1.1", "image": null}));
        assert_eq!(state(Channel::Docker, None, &offer)["image"], "ghcr.io/twtcloud/twt-deploy:1.1");

        // An installation in progress hides the offer it came from.
        let mut update = State {
            phase: Phase::Installing,
            step: Some(Step::Download),
            progress: Some(42),
            installed: [(apt_updates::CORE.to_owned(), "1.0".to_owned())].into(),
            candidates: [(apt_updates::CORE.to_owned(), "1.1".to_owned())].into(),
            ..State::default()
        };
        assert_eq!(state(Channel::Apt, Some(&update), &offer), json!({"state": "installing", "installed": "1.0", "candidate": "1.1", "step": "download", "progress": 42}));
        update.phase = Phase::Installed;
        assert_eq!(state(Channel::Apt, Some(&update), &offer)["state"], "restarting");
        update.installed.insert(apt_updates::CORE.into(), "1.1".into());
        assert_eq!(state(Channel::Apt, Some(&update), &offer)["state"], "installed");
        for (phase, name) in [(Phase::Busy, "busy"), (Phase::Changed, "changed"), (Phase::Failed, "failed")] {
            update.phase = phase;
            assert_eq!(state(Channel::Apt, Some(&update), &offer)["state"], name);
        }
    }

    #[test]
    fn first_update_is_queued_on_the_channel_that_offered_it() {
        for (probe, channel) in [
            (r#"{"installed":"0.1.0~beta71","candidate":"0.1.0~beta72","channel":"test"}"#, "test"),
            (r#"{"installed":"0.1.0~beta71","candidate":"0.1.0~beta72","channel":"stable"}"#, "stable"),
        ] {
            let release: Versions = serde_json::from_str(probe).unwrap();
            assert!(initial_state(&release, "0.1.0~beta74").is_none());
            let queued = serde_json::to_value(initial_state(&release, "0.1.0~beta72").unwrap()).unwrap();
            assert_eq!(queued["phase"], "install_queued");
            assert_eq!(queued["initial_setup"], true);
            assert_eq!(queued["installed"]["pxe-tools"], "0.1.0~beta71");
            assert_eq!(queued["candidates"]["pxe-tools"], "0.1.0~beta72");
            for field in ["channel", "candidate_channel", "source_channel"] {
                assert_eq!(queued[field], channel, "{field}");
            }
        }
    }
}
