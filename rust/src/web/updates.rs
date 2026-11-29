// SPDX-License-Identifier: LGPL-3.0-only

use super::{admin::escape, jobs::json_reply, plain, setup::redirect, ui, ErrorBox, Reply};
use crate::{
    apt_updates::{self, Phase, State, Step},
    connect,
};
use hyper::{body::Bytes, StatusCode};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::json;
use std::{collections::BTreeMap, env, fmt::Write, path::Path};

pub(super) const ROUTE: &str = "/settings/updates";
pub(super) const STATUS: &str = "/settings/updates/status";
const RELEASES: &str = "https://github.com/TWTCloud/pxe-tools/releases";
const PACKAGES: [(&str, &str); 2] = [
    ("pxe-tools", "PXE Tools"),
    (apt_updates::ANSIBLE, "Module Ansible"),
];

pub(super) fn serve(
    status_only: bool,
    db: &Connection,
    db_path: &Path,
    form: Option<Bytes>,
    wants_json: bool,
) -> Result<Reply, ErrorBox> {
    if !apt_updates::enabled() {
        return Ok(plain(
            StatusCode::NOT_FOUND,
            "Mises à jour APT indisponibles\n",
        ));
    }
    if status_only {
        if form.is_some() {
            return Ok(plain(
                StatusCode::METHOD_NOT_ALLOWED,
                "Method not allowed\n",
            ));
        }
        let state = State::read(db)?;
        return status(StatusCode::OK, &state);
    }
    let Some(form) = form else {
        return page(&State::read(db)?);
    };
    let fields: Vec<_> = form_urlencoded::parse(&form).collect();
    let mut database = connect(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut state = State::read(&tx)?;
    match fields.as_slice() {
        [(key, value)] if key == "action" && matches!(value.as_ref(), "check" | "auto") => {
            let now: i64 = tx.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
            if !state.phase.pending() && (value == "check" || now - state.checked_at >= 6 * 3600) {
                state.phase = Phase::Queued;
                state.install_module = false;
                state.step = None;
                state.progress = None;
                super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            }
            tx.commit()?;
            if value == "auto" || wants_json {
                return status(StatusCode::OK, &state);
            }
        }
        [(key, action), (plan_key, plan)]
            if key == "action" && action == "install" && plan_key == "plan" =>
        {
            if state.phase.pending()
                || state.install_module
                || state.candidates.is_empty()
                || plan.as_ref() != serde_json::to_string(&state.candidates)?
            {
                if wants_json {
                    return status(StatusCode::CONFLICT, &state);
                }
                return Ok(plain(
                    StatusCode::CONFLICT,
                    "La mise à jour a changé. Rechargez la page.\n",
                ));
            }
            state.phase = Phase::InstallQueued;
            state.step = None;
            state.progress = None;
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, &state);
            }
        }
        [(key, action)] if key == "action" && action == "install-ansible" => {
            if state.phase.pending() {
                return if wants_json {
                    status(StatusCode::CONFLICT, &state)
                } else {
                    Ok(redirect(StatusCode::SEE_OTHER, ROUTE))
                };
            }
            if apt_updates::module_installed() {
                return Ok(redirect(StatusCode::SEE_OTHER, super::ansible_settings::ROUTE));
            }
            state.phase = Phase::InstallQueued;
            state.install_module = true;
            state.candidates.clear();
            state.step = None;
            state.progress = None;
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, &state);
            }
        }
        [(key, action)] if key == "action" && action == "reboot" => {
            let Some(boot_id) = apt_updates::boot_id().filter(|_| can_reboot(&state)) else {
                return if wants_json {
                    status(StatusCode::CONFLICT, &state)
                } else {
                    Ok(plain(
                        StatusCode::CONFLICT,
                        "Le redémarrage du serveur est indisponible.\n",
                    ))
                };
            };
            state.phase = Phase::RebootQueued;
            state.reboot_boot_id = boot_id;
            state.reboot_requested_at = tx.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            tx.commit()?;
            if wants_json {
                return status(StatusCode::OK, &state);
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

fn installed_versions(state: &State) -> BTreeMap<String, String> {
    let mut versions = state.installed.clone();
    if let Ok(version) = env::var("PXE_APT_PACKAGE_VERSION") {
        versions.insert("pxe-tools".into(), version);
    }
    versions
}

fn release_notes(state: &State, installed: &BTreeMap<String, String>) -> String {
    state
        .candidates
        .get("pxe-tools")
        .or_else(|| state.candidates.get("pxe-tools-ansible"))
        .or_else(|| installed.get("pxe-tools"))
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

fn status(code: StatusCode, state: &State) -> Result<Reply, ErrorBox> {
    let installed = installed_versions(state);
    json_reply(
        code,
        json!({
            "phase": state.phase,
            "available": !state.install_module && !state.candidates.is_empty(),
            "message": message(state),
            "progress": progress(state),
            "stage": stage(state),
            "reboot_required": can_reboot(state),
            "release_notes": release_notes(state, &installed),
            "installed": installed,
            "candidates": state.candidates,
            "plan": serde_json::to_string(&state.candidates)?,
        }),
    )
}

fn message(state: &State) -> &'static str {
    if state.install_module {
        match state.phase {
            Phase::InstallQueued => return "Préparation de l’installation du module Ansible…",
            Phase::Installed => return "Le module Ansible est installé.",
            Phase::Unavailable => return "Le module Ansible est introuvable dans le dépôt APT signé de PXE Tools.",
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
        Phase::Available => "Une mise à jour est disponible.",
        Phase::UpToDate => "PXE Tools est à jour.",
        Phase::Installed => "Mise à jour terminée.",
        Phase::Busy => "Des tâches PXE sont en cours. Réessayez lorsqu’elles sont terminées.",
        Phase::Changed => "La version proposée a changé. Vérifiez-la avant de l’installer.",
        Phase::Failed => match state.step {
            Some(Step::Download) => "Le téléchargement des paquets a échoué.",
            Some(Step::Prepare | Step::Apply) => "L’installation a échoué. Consultez le journal.",
            _ => "Impossible de vérifier les mises à jour. Réessayez.",
        },
        Phase::Unavailable => "Dépôt APT de PXE Tools indisponible. Vérifiez sa configuration.",
        Phase::RebootQueued => "Demande de redémarrage en cours…",
        Phase::Rebooting => "Redémarrage du serveur…",
        Phase::RebootBusy => {
            "Des tâches PXE sont en cours. Réessayez le redémarrage lorsqu’elles sont terminées."
        }
        Phase::RebootFailed => "Le serveur n’a pas redémarré. Réessayez ou consultez le journal.",
    }
}

fn page(state: &State) -> Result<Reply, ErrorBox> {
    let phase = serde_json::to_string(&state.phase)?;
    let pending = state.phase.pending();
    let disabled = if pending { " disabled" } else { "" };
    let installed = installed_versions(state);
    let mut html = format!(
        r#"<section class="panel update-center" aria-labelledby="update-heading" data-update-phase="{}">
<header class="update-status">
<div class="update-header"><h2 id="update-heading">{}</h2><a data-update-notes href=""#,
        phase.trim_matches('"'),
        if state.install_module { "Module Ansible" } else { "PXE Tools" },
    );
    escape(&mut html, &release_notes(state, &installed));
    write!(
        html,
        r#"">Notes de version</a></div>
<p class="update-message" id="update-message" data-update-message role="status">{}</p>
<div class="update-progress" data-update-activity{}>
<ol class="update-stages" aria-label="Étapes de la mise à jour" data-update-stages{}>"#,
        message(state),
        if pending { "" } else { " hidden" },
        if stage(state).is_some() {
            ""
        } else {
            " hidden"
        },
    )?;
    for (number, label) in [
        (1, "Vérification"),
        (2, "Téléchargement"),
        (3, "Installation"),
    ] {
        let current = match stage(state) {
            Some(active) if active == number => r#" aria-current="step""#,
            Some(active) if active > number => r#" data-done="true""#,
            _ => "",
        };
        write!(html, "<li{current}>{label}</li>")?;
    }
    let percent = progress(state);
    write!(
        html,
        r#"</ol>
<div class="update-progress-row">
<progress id="update-progress" max="100" aria-labelledby="update-message" data-update-progress"#,
    )?;
    if let Some(percent) = percent {
        write!(html, r#" value="{percent}""#)?;
    }
    write!(
        html,
        r#"></progress><span class="update-percent" aria-hidden="true" data-update-percent>{}</span>
</div></div>
</header>
<dl class="update-packages">"#,
        percent
            .map(|percent| format!("{percent} %"))
            .unwrap_or_default(),
    )?;
    for (package, label) in PACKAGES {
        let installed = installed.get(package);
        let available = state.candidates.get(package);
        let hidden = if package != "pxe-tools" && installed.is_none() && available.is_none() {
            " hidden"
        } else {
            ""
        };
        write!(
            html,
            r#"<div class="update-package" data-update-package="{package}"{hidden}><dt>{label}</dt>
<dd><div><span>Version installée</span> <strong data-update-installed>"#
        )?;
        escape(&mut html, installed.map_or("À vérifier", String::as_str));
        html.push_str(
            r#"</strong></div><div><span>Version disponible</span> <strong data-update-candidate>"#,
        );
        escape(&mut html, available.map_or("—", String::as_str));
        html.push_str("</strong></div></dd></div>");
    }
    write!(
        html,
        r#"</dl>
<footer class="update-actions">
<form method="post" action="{ROUTE}" data-update-action="check">
<input type="hidden" name="action" value="check"><button class="button--quiet"{disabled}>Vérifier les mises à jour</button></form>
<form method="post" action="{ROUTE}" data-update-action="install"{}>
<input type="hidden" name="action" value="install"><input type="hidden" name="plan" value=""#,
        if state.install_module || state.candidates.is_empty() {
            " hidden"
        } else {
            ""
        },
    )?;
    escape(&mut html, &serde_json::to_string(&state.candidates)?);
    write!(
        html,
        r#""><button{disabled}>Installer la mise à jour</button></form>
</footer>
<details class="update-diagnostic" data-update-diagnostic{}>
<summary>Consulter le journal sur le serveur</summary>
<pre><code>sudo journalctl -u pxe-tools-apt-update.service -n 60 --no-pager</code></pre></details>"#,
        if matches!(state.phase, Phase::Failed | Phase::RebootFailed) {
            ""
        } else {
            " hidden"
        },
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
    if state.install_module {
        write!(html, r#"<p><a href="{}">Ouvrir les paramètres du module Ansible</a></p>"#, super::ansible_settings::ROUTE)?;
    }
    html.push_str("</section>");
    Ok(ui::page(ui::ConsoleSection::Updates, "Mises à jour", &html))
}
