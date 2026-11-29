// SPDX-License-Identifier: LGPL-3.0-only

use super::{draft_options, field};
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
    fn current(db: &Connection) -> Result<Self, ErrorBox> {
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
            branch: if branch.trim().is_empty() {
                "main".to_owned()
            } else {
                branch
            },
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
                "directory" | "ansible" | "git" | "repo_url" | "repo_branch" | "repo_profile"
            )
        }) || !matches!(field(fields, "ansible"), "" | "on")
            || !matches!(field(fields, "git"), "" | "on")
        {
            return Err("Vérifiez les options de configuration.");
        }
        let git = field(fields, "git") == "on";
        let branch = field(fields, "repo_branch");
        Ok(Self {
            directory: field(fields, "directory").to_owned(),
            ansible: field(fields, "ansible") == "on",
            git,
            repository: if git {
                field(fields, "repo_url").to_owned()
            } else {
                String::new()
            },
            branch: if !git || branch.is_empty() {
                "main".to_owned()
            } else {
                branch.to_owned()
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
        if iso_storage::validate(&self.directory).is_err() {
            return Ok(Some((
                StatusCode::UNPROCESSABLE_ENTITY,
                "Le dossier ISO est inaccessible ou son fichier d’autorisation est absent.",
            )));
        }
        if self.directory != iso_storage::configured(db)? && iso_storage::busy(db)? {
            return Ok(Some((StatusCode::CONFLICT, "Une préparation de média utilise le stockage actuel. Gardez ce répertoire ou attendez la fin de la préparation.")));
        }
        if self.git
            && (!repository_url(&self.repository)
                || !ansible_settings::valid_branch(&self.branch)
                || !ansible_settings::valid_profile(&self.profile))
        {
            return Ok(Some((StatusCode::UNPROCESSABLE_ENTITY, "Indiquez un dépôt Git sans identifiants dans l’URL, une branche et, si nécessaire, le chemin relatif du profil JSON.")));
        }
        Ok(None)
    }
}

fn repository_url(value: &str) -> bool {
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
<form class="form-stack" method="post" action="/init/options">"#,
    );
    if let Some((_, message)) = feedback {
        html.push_str(r#"<p class="profile-feedback profile-feedback--error" role="alert">"#);
        escape(&mut html, message);
        html.push_str("</p>");
    }
    html.push_str(r#"<div class="wizard-grid"><fieldset class="form-stack"><legend>Stockage des ISO</legend>
<p>Vous pourrez télécharger ou importer vos systèmes depuis Images PXE une fois la console ouverte.</p>"#);
    images::storage_field(&mut html, &options.directory)?;
    write!(
        html,
        r#"</fieldset><fieldset class="form-stack"><legend>Ansible et Git</legend>
<label class="check-label"><input type="checkbox" name="ansible" value="on"{}> Activer le module Ansible</label>"#,
        if options.ansible { " checked" } else { "" }
    )?;
    if crate::apt_updates::enabled() {
        if crate::apt_updates::module_installed() {
            html.push_str("<p class=\"muted\">Le module Ansible est installé.</p>");
        } else {
            write!(html,
                r#"<p class="muted">Le module peut être installé pendant ou après la configuration.</p>
<a href="{}" target="_blank" rel="noopener">Ouvrir l’installation du module Ansible</a>"#,
                ansible_settings::ROUTE,
            )?;
        }
    } else if ansible_settings::runtime_status(db)? == "prêt" {
        html.push_str("<p class=\"muted\">Le module est déjà disponible.</p>");
    } else {
        html.push_str("<p class=\"muted\">Ansible exécute vos playbooks après l’installation. Configurez son environnement d’exécution dans le déploiement si nécessaire.</p>");
    }
    write!(
        html,
        r#"<label class="check-label"><input type="checkbox" name="git" value="on" id="wizard-git"{}> Synchroniser les modèles avec Git</label>
<div class="form-stack wizard-git-fields">"#,
        if options.git { " checked" } else { "" }
    )?;
    let repo = if repository_url(&options.repository) {
        &options.repository
    } else {
        ""
    };
    for (key, label, value, hint, limit) in [
        (
            "repo_url",
            "URL du dépôt",
            repo,
            "https://github.com/organisation/configuration.git",
            1024,
        ),
        (
            "repo_branch",
            "Branche",
            options.branch.as_str(),
            "main",
            255,
        ),
        (
            "repo_profile",
            "Profil JSON (facultatif)",
            options.profile.as_str(),
            "pxe-profile.json",
            512,
        ),
    ] {
        write!(
            html,
            r#"<div class="field"><label for="wizard-{key}">{label}</label><input id="wizard-{key}" name="{key}" maxlength="{limit}" spellcheck="false" autocomplete="off" placeholder="{hint}" value=""#
        )?;
        escape(&mut html, value);
        html.push_str(r#""></div>"#);
    }
    html.push_str(r#"<p class="muted">Pour un dépôt privé, configurez la clé d’accès sur le serveur. La synchronisation apparaît dans Tâches après la validation.</p>
</div></fieldset></div><div class="form-actions wizard-footer">
<a class="button button--quiet" href="/init/network">Retour</a><button type="submit">Suivant</button></div></form>"#);
    Ok(ui::wizard(
        Some(WizardStep::Options),
        "Stockage et intégrations",
        &html,
        feedback.map_or(StatusCode::OK, |(status, _)| status),
    ))
}
