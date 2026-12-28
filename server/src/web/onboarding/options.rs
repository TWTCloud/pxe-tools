// SPDX-License-Identifier: AGPL-3.0-only

use super::{draft_options, field, git_probe};
use crate::{
    iso_storage, setting,
    web::{
        admin::escape,
        ansible_settings, images,
        ui::{self, WizardStep},
        ErrorBox, Reply,
    },
    worker::schedule,
};
use hyper::StatusCode;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fmt::Write};

pub(super) const ROUTE: &str = "/init/options";

#[derive(Serialize, Deserialize)]
pub(super) struct Options {
    pub(super) directory: String,
    pub(super) ansible: bool,
    pub(super) git: bool,
    pub(super) repository: String,
    pub(super) branch: String,
    pub(super) profile: String,
}

impl Options {
    pub(super) fn current(db: &Connection) -> Result<Self, ErrorBox> {
        if let Some(options) = draft_options(db)? {
            return Ok(options);
        }
        let repository = setting(db, "ansible_repo_url")?;
        let git = schedule::git_sync_enabled(db)? && repository_url(&repository);
        let branch = setting(db, "ansible_repo_branch")?;
        Ok(Self {
            directory: iso_storage::configured(db)?,
            ansible: setting(db, "ansible_enabled")? == "on",
            git,
            repository: if git { repository } else { String::new() },
            branch: if git { branch } else { String::new() },
            profile: if git {
                setting(db, "ansible_repo_profile")?
            } else {
                String::new()
            },
        })
    }

    pub(super) fn parse(fields: &HashMap<String, String>) -> Result<Self, &'static str> {
        if fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "directory"
                    | "ansible"
                    | "ansible_action"
                    | "git"
                    | "repo_url"
                    | "repo_branch"
                    | "repo_profile"
                    | "git_probe"
                    | "git_lookup"
                    | "git_profile_path"
                    | "git_whole_repository"
                    | "continue_without_git"
            )
        }) || !matches!(field(fields, "ansible"), "" | "on")
            || !matches!(field(fields, "ansible_action"), "" | "activate")
            || !matches!(field(fields, "git"), "" | "on")
        {
            return Err("Vérifiez les options de configuration.");
        }
        let git = field(fields, "git") == "on" && field(fields, "continue_without_git") != "yes";
        let branch = field(fields, "repo_branch");
        Ok(Self {
            directory: field(fields, "directory").to_owned(),
            ansible: field(fields, "ansible") == "on",
            git,
            repository: if git {
                normalized_repository(field(fields, "repo_url"))
            } else {
                String::new()
            },
            branch: if git {
                branch.to_owned()
            } else {
                String::new()
            },
            profile: if git {
                field(fields, "repo_profile").to_owned()
            } else {
                String::new()
            },
        })
    }

    pub(super) fn problem(
        &self,
        db: &Connection,
    ) -> Result<Option<(StatusCode, &'static str)>, ErrorBox> {
        if self.ansible
            && !crate::apt_updates::enabled()
            && !ansible_settings::module_available(db)?
        {
            return Ok(Some((
                StatusCode::CONFLICT,
                "Préparez l’environnement Ansible avant d’activer le module.",
            )));
        }
        if iso_storage::validate_choice(&self.directory).is_err() {
            return Ok(Some((
                StatusCode::UNPROCESSABLE_ENTITY,
                "Vérifiez le montage en lecture-écriture, les droits du dossier et son fichier d’autorisation.",
            )));
        }
        if self.directory != iso_storage::configured(db)? && iso_storage::busy(db)? {
            return Ok(Some((StatusCode::CONFLICT, "Une préparation de média utilise le stockage actuel. Gardez ce répertoire ou attendez la fin de la préparation.")));
        }
        if self.git
            && (!repository_url(&self.repository)
                || !ansible_settings::valid_branch(&self.branch)
                || !ansible_settings::valid_profile(&self.profile)
                || (self.profile.is_empty() && !git_probe::whole_repository_allowed(db)?))
        {
            return Ok(Some((
                StatusCode::UNPROCESSABLE_ENTITY,
                git_probe::INVALID_SELECTION,
            )));
        }
        Ok(None)
    }
}

pub(super) fn ansible_configured(db: &Connection) -> Result<bool, ErrorBox> {
    if setting(db, "ansible_enabled")? == "on" {
        return Ok(true);
    }
    if crate::apt_updates::enabled() {
        let state = crate::apt_updates::State::read(db)?;
        return Ok(state.installing_module() && state.activate_module);
    }
    Ok(false)
}

pub(super) fn normalized_repository(value: &str) -> String {
    let value = value.trim();
    if let Some((owner, repository)) = value
        .strip_prefix("https://github.com/")
        .and_then(|path| path.trim_end_matches('/').split_once('/'))
    {
        let literal = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        };
        if literal(owner) && literal(repository) {
            return if repository.ends_with(".git") {
                format!("https://github.com/{owner}/{repository}")
            } else {
                format!("https://github.com/{owner}/{repository}.git")
            };
        }
    }
    value.to_owned()
}

pub(super) fn repository_url(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 1024
        || value.contains(['?', '#'])
        || !ansible_settings::valid_repository(value)
    {
        return false;
    }
    if value.starts_with("git@") {
        return true;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    let Some((authority, _)) = rest.split_once('/') else {
        return false;
    };
    match scheme {
        "https" => !authority.contains('@'),
        "ssh" => {
            !authority.contains('@')
                || authority
                    .strip_prefix("git@")
                    .is_some_and(|host| !host.contains('@'))
        }
        _ => false,
    }
}

pub(super) fn page(
    db: &Connection,
    attempted: Option<&Options>,
    feedback: Option<(StatusCode, &str)>,
) -> Result<Reply, ErrorBox> {
    let saved;
    let options = if let Some(attempted) = attempted {
        attempted
    } else {
        saved = Options::current(db)?;
        &saved
    };
    let mut html = String::from(
        r#"<p class="wizard-intro">Ces choix sont facultatifs. Vous pourrez les modifier depuis les paramètres.</p>
<form class="form-stack" method="post" action="/init/options" data-wizard-git>"#,
    );
    if let Some((_, message)) = feedback {
        html.push_str(r#"<p class="profile-feedback profile-feedback--error" role="alert">"#);
        escape(&mut html, message);
        html.push_str("</p>");
    }
    html.push_str(r#"<div class="wizard-options-fields"><section class="form-stack" aria-labelledby="wizard-iso"><h2 id="wizard-iso">Stockage des ISO</h2>
<p>Vous pourrez télécharger ou importer vos systèmes depuis Images PXE une fois la console ouverte.</p>"#);
    images::storage_field(&mut html, &options.directory)?;
    html.push_str("</section>");
    let installed = ansible_settings::module_available(db)?;
    let apt = crate::apt_updates::enabled();
    if installed || apt {
        html.push_str(r#"<section class="form-stack" aria-labelledby="wizard-ansible"><h2 id="wizard-ansible">Ansible</h2>"#);
        let active = installed && setting(db, "ansible_enabled")? == "on";
        let installing = apt && crate::apt_updates::State::read(db)?.installing_module();
        if active {
            ui::status_badge(&mut html, "success", "Module actif");
        } else if installing {
            ui::status_badge(&mut html, "running", "Installation demandée");
            html.push_str(r#"<p class="muted">Vous pouvez poursuivre la configuration pendant l’installation.</p>"#);
        } else {
            let action = if installed {
                "Activer le module Ansible"
            } else {
                "Installer et activer le module Ansible"
            };
            write!(html, r#"<div><button type="submit" class="button--quiet" name="ansible_action" value="activate" formnovalidate>{action}</button></div>"#)?;
        }
        html.push_str("</section>");
    }
    write!(
        html,
        r#"<section class="form-stack" aria-labelledby="wizard-git-heading"><h2 id="wizard-git-heading">Git</h2>
<label class="check-label"><input type="checkbox" name="git" value="on" id="wizard-git"{}> Synchroniser les modèles avec Git</label>
<div class="form-stack wizard-git-fields">"#,
        if options.git { " checked" } else { "" }
    )?;
    let repo = if repository_url(&options.repository) {
        &options.repository
    } else {
        ""
    };
    let probe = if options.git && !repo.is_empty() {
        git_probe::current(db, repo)?
    } else {
        None
    };
    let ready = probe.as_ref().is_some_and(git_probe::Probe::usable);
    let waiting = probe.as_ref().is_some_and(git_probe::Probe::waiting);
    let private_help = probe.as_ref().is_some_and(|probe| {
        matches!(probe.state, git_probe::State::Failed | git_probe::State::SshUnavailable)
    });
    let (intent, button) = if waiting {
        ("refresh", "Actualiser")
    } else {
        ("check", "Vérifier le dépôt")
    };
    let whole_allowed = git_probe::whole_repository_allowed(db)?;
    let show_whole = whole_allowed
        && probe
            .as_ref()
            .is_some_and(|probe| probe.profile_state == Some(git_probe::ProfileState::Missing));
    let profiles = probe
        .as_ref()
        .filter(|probe| probe.profile_state == Some(git_probe::ProfileState::Found))
        .map_or(&[][..], |probe| probe.profiles.as_slice());
    let show_profiles = profiles.len() > 1;
    let git_status = probe.as_ref().map_or_else(
        || "Vérifiez le dépôt pour trouver ses profils PXE.".to_owned(),
        |probe| probe.status(whole_allowed),
    );
    let probe_id = probe.as_ref().map_or("", |probe| probe.id.as_str());
    let selected = probe.as_ref().and_then(|probe| {
        probe.inspected_branch.as_deref().or_else(|| {
            probe
                .branches
                .iter()
                .find(|branch| *branch == &probe.requested_branch)
                .map(String::as_str)
        })
    });
    let profile_path = probe.as_ref().map_or_else(
        || options.profile.as_str(),
        |probe| probe.requested_profile.as_str(),
    );
    let advanced = probe.as_ref().is_some_and(|probe| {
        (probe.usable() && probe.inspected_branch.is_none()) || !probe.requested_branch.is_empty()
    }) || !profile_path.is_empty();
    html.push_str(r#"<div class="field"><label for="wizard-repo_url">URL du dépôt</label>
<input id="wizard-repo_url" name="repo_url" inputmode="url" maxlength="1024" spellcheck="false" autocomplete="off" placeholder="https://github.com/organisation/configuration" aria-describedby="wizard-git-access wizard-git-status" value=""#);
    escape(&mut html, repo);
    write!(
        html,
        r#""><small id="wizard-git-access">Collez l’adresse habituelle du dépôt. Pour un dépôt privé, suivez « Donner accès à un dépôt privé ».</small></div>
<div class="form-actions"><button type="submit" class="button--quiet" name="git_lookup" value="{intent}">{button}</button></div>
<p id="wizard-git-status" class="muted" role="status">"#
    )?;
    escape(&mut html, &git_status);
    write!(
        html,
        r#"</p>
<details id="wizard-git-private"{private_open}>
<summary>Donner accès à un dépôt privé</summary>
<div class="form-stack">
<p>TWT Deploy se connecte depuis son serveur. Votre session GitHub dans le navigateur ne lui donne pas accès au dépôt.</p>
<ol>
<li>Munissez-vous de la clé SSH publique du serveur TWT Deploy. <a href="https://github.com/TWTCloud/twt-deploy/blob/main/docs/git-private-access.md" target="_blank" rel="noopener noreferrer">Préparer la clé sur le serveur</a>.</li>
<li>Dans le dépôt GitHub, ouvrez <strong>Settings → Deploy keys → Add deploy key</strong>. Collez la clé publique et laissez l’accès en écriture décoché. <a id="wizard-git-deploy-keys" target="_blank" rel="noopener noreferrer" hidden>Ouvrir les clés de déploiement de ce dépôt</a></li>
<li>Sur la page du dépôt, ouvrez <strong>Code → SSH</strong> et collez cette adresse dans le champ URL. <button id="wizard-git-use-ssh" type="button" class="button--quiet" hidden>Utiliser l’adresse SSH de ce dépôt</button> Puis cliquez sur <strong>Vérifier le dépôt</strong>.</li>
</ol>
<p>Pour terminer l’assistant sans configurer Git maintenant, décochez la synchronisation.</p>
</div></details>
<div id="wizard-git-profiles" class="field"{}><label for="wizard-repo_profile">Profil à utiliser</label>
<select id="wizard-repo_profile" name="repo_profile"{}><option value="">Choisir un profil</option>"#,
        if show_profiles { "" } else { " hidden" },
        if show_profiles { "" } else { " disabled" },
        private_open = if private_help { " open" } else { "" },
    )?;
    if show_profiles {
        for profile in profiles {
            html.push_str(r#"<option value=""#);
            escape(&mut html, &profile.path);
            html.push_str(if options.profile == profile.path {
                r#"" selected>"#
            } else {
                r#"">"#
            });
            escape(&mut html, &profile.name);
            if profiles
                .iter()
                .filter(|other| other.name == profile.name)
                .count()
                > 1
            {
                html.push_str(" (");
                escape(&mut html, &profile.path);
                html.push(')');
            }
            html.push_str("</option>");
        }
    }
    write!(
        html,
        r#"</select></div>
<label id="wizard-git-whole" class="check-label"{}><input type="checkbox" name="git_whole_repository" value="on"{}> Utiliser le dépôt entier</label>
<details id="wizard-git-advanced"{}><summary>Options avancées</summary>
<div class="form-stack">
<div class="field"><label for="wizard-repo_branch">Branche</label>
<select id="wizard-repo_branch" name="repo_branch"{} data-default=""#,
        if show_whole { "" } else { " hidden" },
        if show_whole { "" } else { " disabled" },
        if advanced { " open" } else { "" },
        if ready { "" } else { " disabled" }
    )?;
    escape(
        &mut html,
        probe
            .as_ref()
            .and_then(|probe| probe.default_branch.as_deref())
            .unwrap_or(""),
    );
    html.push_str(r#""><option value="">Choisir une branche</option>"#);
    if let Some(probe) = &probe {
        for branch in &probe.branches {
            html.push_str(r#"<option value=""#);
            escape(&mut html, branch);
            html.push_str(if selected == Some(branch.as_str()) {
                r#"" selected>"#
            } else {
                r#"">"#
            });
            escape(&mut html, branch);
            html.push_str("</option>");
        }
    }
    html.push_str(r#"</select></div>
<div class="field"><label for="wizard-git_profile_path">Chemin d’un profil précis</label>
<input id="wizard-git_profile_path" name="git_profile_path" maxlength="512" spellcheck="false" autocomplete="off" value=""#);
    escape(&mut html, profile_path);
    html.push_str(r#""><small>Si le profil n’est pas détecté, indiquez le chemin du fichier dans le dépôt et vérifiez à nouveau.</small></div></div></details>
<input type="hidden" name="git_probe" data-profile-ready=""#);
    html.push_str(if profiles.is_empty() { "no" } else { "yes" });
    html.push_str(r#"" value=""#);
    escape(&mut html, probe_id);
    html.push_str(r#"">
</div></section></div><p class="muted" data-wizard-next-hint hidden>Vérifiez le dépôt Git et choisissez le modèle à utiliser pour continuer.</p><div class="form-actions wizard-footer">
<button type="submit" class="button--quiet" name="skip_options" value="yes" formnovalidate>Passer les options</button>
<button type="submit" class="button--quiet" name="continue_without_git" value="yes" data-wizard-skip-git>Continuer sans Git</button>
<button type="submit" data-wizard-next>Vérifier la configuration</button></div></form>"#);
    Ok(ui::wizard(
        Some(WizardStep::Options),
        "Options facultatives",
        &html,
        feedback.map_or(StatusCode::OK, |(status, _)| status),
    ))
}
