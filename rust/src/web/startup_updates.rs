// SPDX-License-Identifier: LGPL-3.0-only

use super::{admin::escape, plain, ui, Reply};
use hyper::StatusCode;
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
const DOCKER_IMAGE: &str = "ghcr.io/twtcloud/pxe-tools";
const RELEASES: &str = "https://github.com/TWTCloud/pxe-tools/releases/tag/";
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

fn versions(versions: &Versions, candidate: &str) -> String {
    let mut html = String::from("<p>Version disponible <strong>");
    escape(&mut html, candidate);
    html.push_str("</strong><br>Version installée ");
    escape(&mut html, &versions.installed);
    html.push_str("</p>");
    html
}

fn instructions(channel: Channel, candidate: &str) -> String {
    let mut html = String::new();
    let tag = if channel == Channel::Apt {
        format!("v{}", candidate.replace('~', "-"))
    } else {
        candidate.to_owned()
    };
    match channel {
        Channel::Apt => html.push_str(r#"<p>Dans un terminal sur le serveur PXE Tools, vérifiez la version proposée par APT puis confirmez l’installation.</p>
<pre><code>sudo apt update
sudo apt install --only-upgrade pxe-tools</code></pre>
<p>Ensuite, relancez <code>sudo pxe-tools setup</code> pour reprendre la configuration.</p>"#),
        Channel::Docker => {
            html.push_str(r#"<p>Sur l’hôte Docker, mettez à jour l’image PXE Tools dans la configuration du projet Compose. Avec le fichier Compose fourni, renseignez <code>PXE_TOOLS_IMAGE</code> avec cette valeur.</p><pre><code>"#);
            escape(&mut html, &format!("{DOCKER_IMAGE}:{candidate}"));
            html.push_str(r#"</code></pre><p>Dans le dossier du projet, relancez le service en conservant ses volumes.</p><pre><code>docker compose -f compose/docker-compose.yml up -d --pull always pxe-tools</code></pre>"#);
        }
    }
    html.push_str(r#"<p><a href=""#);
    escape(&mut html, &format!("{RELEASES}{tag}"));
    html.push_str(r#"">Notes de version</a></p>"#);
    html
}

const CONTINUE: &str = r#"<div class="form-actions wizard-footer"><a class="button" href="/init/code" data-setup-next>Commencer</a></div>"#;
const PENDING: &str = r#"<p class="wizard-catalog-loading" data-startup-pending><span aria-hidden="true"></span>Recherche d’une mise à jour…</p>
<noscript><p><a href="/init/welcome">Actualiser le résultat</a></p></noscript>"#;
const UNAVAILABLE: &str = r#"<h2>Vérification indisponible</h2>
<p>PXE Tools n’a pas pu vérifier les mises à jour. Vérifiez la connexion Internet du serveur ou passez à la configuration.</p>
<form class="form-actions wizard-footer" method="post" action="/init/update-retry" data-startup-retry>
<a class="button button--quiet" href="/init/code" data-setup-next>Passer</a><button type="submit">Réessayer</button></form>"#;

fn welcome_result(channel: Channel, check: &Check) -> String {
    match check {
        Check::Checking => PENDING.to_owned(),
        Check::Unavailable => UNAVAILABLE.to_owned(),
        Check::Finished(release) => match release.candidate.as_deref() {
            Some(candidate) => format!(
                r#"<h2>Mise à jour disponible</h2>{}
<div class="form-actions wizard-footer welcome-update-actions">
<a class="button button--quiet" href="/init/code" data-setup-next>Passer</a>
<details class="welcome-update-instructions"><summary class="button">Mettre à jour</summary>{}</details>
</div>"#,
                versions(release, candidate),
                instructions(channel, candidate)
            ),
            None => format!(r#"<p class="welcome-update-current">PXE Tools est à jour.</p>{CONTINUE}"#),
        },
        Check::Idle => CONTINUE.to_owned(),
    }
}

pub(super) fn welcome_notice() -> String {
    let Some(channel) = channel() else {
        return CONTINUE.to_owned();
    };
    format!(
        r#"<div class="welcome-update" data-startup-update aria-live="polite">{}</div>
<template id="startup-pending">{PENDING}</template><template id="startup-unavailable">{UNAVAILABLE}</template>"#,
        welcome_result(channel, &start(channel, false))
    )
}

pub(super) fn retry() -> Reply {
    let Some(channel) = channel() else {
        return super::setup::not_found();
    };
    start(channel, true);
    super::setup::redirect(StatusCode::SEE_OTHER, "/init/welcome")
}

pub(super) fn status() -> Reply {
    let Some(channel) = channel() else {
        return super::setup::not_found();
    };
    let check = checked();
    let status = if matches!(check, Check::Checking) {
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
    *reply.body_mut() = super::bytes(welcome_result(channel, &check));
    reply
}

pub(super) fn docker_page() -> Reply {
    let html = match checked() {
        Check::Finished(release) => release.candidate.as_deref().map_or_else(
            || format!("<p>Vous utilisez la dernière image proposée pour ce canal.</p><p>Version installée {}</p>", release.installed),
            |candidate| versions(&release, candidate) + &instructions(Channel::Docker, candidate),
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
