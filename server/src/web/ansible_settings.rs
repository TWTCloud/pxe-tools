// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    admin::escape,
    devices::approved_sources,
    onboarding::store,
    plain,
    setup::redirect,
    ui::{page, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{apt_updates, connect, instance_secrets, preseed, setting};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine,
};
use hyper::{body::Bytes, StatusCode};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::Value;
use std::fmt::Write as _;
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(super) const ROUTE: &str = "/settings/ansible";
pub(super) const VAULT: &str = "/settings/ansible/vault-unlock";
pub(super) const DEFAULT_WORKDIR: &str = "/home/ansible/ansible";
pub(super) const DEFAULT_TARGET_USER: &str = "ansible";
pub(super) const PROFILE_PATH_HELP: &str = "Indiquez le chemin du fichier JSON depuis la racine du dépôt. Laissez vide pour utiliser le dépôt complet.";

pub(super) enum Activation {
    Saved,
    Installing,
    Busy,
}

pub(super) const APT_BUSY: &str =
    "Une opération APT est en cours. Attendez sa fin, puis enregistrez à nouveau.";

pub(super) const MODULE_REQUIRED: &str = "Installez le module Ansible avant de configurer son exécution.";

pub(super) fn module_available(db: &Connection) -> Result<bool, ErrorBox> {
    if apt_updates::enabled() {
        let state = apt_updates::State::read(db)?;
        return Ok(apt_updates::module_installed() && !state.installing_module());
    }
    Ok(runtime_status(db)? == "prêt")
}

pub(super) fn configure_activation(db: &Connection, enabled: bool) -> Result<Activation, ErrorBox> {
    if apt_updates::enabled() {
        let mut state = apt_updates::State::read(db)?;
        if state.installing_module() && state.activate_module {
            return Ok(if enabled {
                Activation::Installing
            } else {
                Activation::Busy
            });
        }
        if enabled && (!apt_updates::module_installed() || state.installing_module()) {
            if state.phase.pending() {
                return Ok(Activation::Busy);
            }
            store(db, "ansible_enabled", "off")?;
            state.queue_module_install(true);
            store(db, apt_updates::KEY, &serde_json::to_string(&state)?)?;
            return Ok(Activation::Installing);
        }
    }
    store(db, "ansible_enabled", if enabled { "on" } else { "off" })?;
    Ok(Activation::Saved)
}

pub(super) fn serve(
    db: &Connection,
    path: &Path,
    vault: bool,
    form: Option<Bytes>,
) -> Result<Reply, ErrorBox> {
    let Some(body) = form else {
        return if vault {
            Ok(plain(
                StatusCode::METHOD_NOT_ALLOWED,
                "Méthode non autorisée\n",
            ))
        } else {
            render(db, None, None)
        };
    };
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(&body) {
        if fields.insert(name, value).is_some() {
            return Ok(invalid("Formulaire Ansible invalide\n"));
        }
    }
    if vault {
        if !module_available(db)? {
            return render(db, None, Some(MODULE_REQUIRED));
        }
        let Some(password) = fields
            .get("vault_password")
            .filter(|value| fields.len() == 1 && valid_vault_password(value))
        else {
            return Ok(invalid("Mot de passe Vault invalide\n"));
        };
        return Ok(match save_vault(password.as_bytes()) {
            Ok(()) => redirect(StatusCode::SEE_OTHER, ROUTE),
            Err(_) => plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "Déverrouillage Vault indisponible\n",
            ),
        });
    }
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let group = match fields.remove("section").as_deref() {
        Some("approve-sources") => {
            let Some(role) = fields.get("role").filter(|role| super::presets::valid_playbook(role)) else {
                return Ok(invalid("Playbook invalide\n"));
            };
            let digest = fields.get("digest").map_or("", |value| value.as_ref());
            if fields.len() != 2 || !approve(&tx, role, digest)? {
                return Ok(plain(StatusCode::CONFLICT, "Les sources ont changé. Relisez les fichiers avant de les approuver.\n"));
            }
            tx.commit()?;
            return Ok(redirect(StatusCode::SEE_OTHER, ROUTE));
        }
        Some("approve-variables") => {
            let digest = fields.get("digest").map_or("", |value| value.as_ref());
            if fields.len() != 1 || !approve_variables(&tx, digest)? {
                return Ok(plain(StatusCode::CONFLICT, "Les variables ont changé. Relisez-les avant de les approuver.\n"));
            }
            tx.commit()?;
            return Ok(redirect(StatusCode::SEE_OTHER, ROUTE));
        }
        Some("git") => "git",
        Some("module") => "module",
        None => "",
        _ => return Ok(invalid("Section de réglages invalide\n")),
    };
    if group != "git" && !module_available(&tx)? {
        tx.rollback()?;
        return render(&db, None, Some(MODULE_REQUIRED));
    }
    let mutation = if group == "git" {
        git_settings(&tx, &fields)?
    } else {
        settings(&tx, &fields, group == "module")?
    };
    let (values, secret) = match mutation {
        Ok(settings) => settings,
        Err((_, message)) => return Ok(invalid(message)),
    };
    for (key, value) in values {
        store(&tx, key, &value)?;
    }
    tx.commit()?;
    if let Some(secret) = secret {
        render(&db, Some(&secret), None)
    } else {
        Ok(redirect(StatusCode::SEE_OTHER, ROUTE))
    }
}

fn render(
    db: &Connection,
    issued: Option<&str>,
    feedback: Option<&str>,
) -> Result<Reply, ErrorBox> {
    let mut html = format!(
        r#"<nav class="page-links" aria-label="Retour"><a class="back-link" href="/settings">{}Retour aux paramètres PXE</a></nav>
<div class="panel-stack"><section class="panel panel--form" aria-labelledby="ansible-module-heading">
<h2 id="ansible-module-heading">Module d’exécution</h2>"#,
        super::ui::icon(super::ui::ARROW_LEFT),
    );
    if let Some(message) = feedback {
        html.push_str(r#"<p class="profile-feedback profile-feedback--error" role="alert">"#);
        escape(&mut html, message);
        html.push_str("</p>");
    }
    let installed = module_available(db)?;
    if installed {
        super::ui::status_badge(&mut html, "success", "Installé");
        render_module(db, &mut html, issued)?;
    } else if apt_updates::enabled() {
        let state = apt_updates::State::read(db)?;
        let updates = super::updates::ROUTE;
        if state.installing_module() {
            super::ui::status_badge(&mut html, "running", "Installation en cours");
            write!(
                html,
                r#"<div class="form-actions permission-form"><a class="button button--quiet" href="{updates}">Suivre l’installation</a></div>"#
            )?;
        } else {
            super::ui::status_badge(&mut html, "neutral", "Non installé");
            if state.phase.pending() {
                write!(
                    html,
                    r#"<p>Une opération APT est en cours.</p><div class="form-actions"><a class="button button--quiet" href="{updates}">Suivre l’opération</a></div>"#
                )?;
            } else {
                write!(
                    html,
                    r#"<form class="form-actions permission-form" method="post" action="{updates}">
<button name="action" value="install-ansible">Installer le module Ansible</button>"#
                )?;
                if state.install_module {
                    write!(
                        html,
                        r#"<a class="button button--quiet" href="{updates}">Voir la dernière tentative</a>"#
                    )?;
                }
                html.push_str("</form>");
            }
        }
    } else {
        super::ui::status_badge(&mut html, "neutral", "Environnement indisponible");
        html.push_str(
            "<p>Préparez l’environnement Ansible de ce déploiement avant d’activer le module.</p>",
        );
    }
    html.push_str("</section>");
    render_git(db, &mut html)?;
    render_approved_sources(db, &mut html)?;
    if installed {
        let pending = if vault_pending() {
            "Déverrouillage en attente"
        } else {
            "En attente d’un mot de passe"
        };
        write!(
            html,
            r#"<section class="panel panel--form"><h2>Vault Ansible</h2><p>{pending}</p>
<form class="form-stack" method="post" action="{VAULT}"><div class="field"><label for="vault-password">Mot de passe pour la prochaine exécution</label>
<input id="vault-password" type="password" name="vault_password" autocomplete="off" maxlength="1024" required></div>
<div class="form-actions"><button>Déverrouiller</button></div></form></section>"#
        )?;
    }
    html.push_str("</div>");
    let mut reply = page(ConsoleSection::Ansible, "Module Ansible", &html);
    if feedback.is_some() {
        *reply.status_mut() = StatusCode::CONFLICT;
    }
    Ok(reply)
}

fn render_approved_sources(db: &Connection, html: &mut String) -> Result<(), ErrorBox> {
    if setting(db, "ansible_approved_sources")? != "on" {
        return Ok(());
    }
    html.push_str(r#"<section class="panel panel--form"><h2>Sources Ansible approuvées</h2>"#);
    if let Some(candidate) = approved_sources::candidate(db)? {
        let revision = candidate["revision"].as_str().unwrap_or_default();
        if let (Some(playbooks), Some(files)) = (candidate["playbooks"].as_object(), candidate["files"].as_object()) {
            html.push_str("<p>Révision vérifiée <code>");
            escape(html, revision);
            html.push_str("</code>. Vérifiez ces fichiers dans le dépôt avant de les approuver.</p><ul>");
            for (file, entry) in files {
                html.push_str("<li><code>");
                escape(html, file);
                html.push_str("</code> · SHA-256 <code>");
                escape(html, entry["sha256"].as_str().unwrap_or_default());
                html.push_str("</code></li>");
            }
            html.push_str("</ul>");
            for role in playbooks.keys().filter(|role| super::presets::valid_playbook(role)) {
                let Some(receipt) = approved_sources::receipt(&candidate, role) else { continue };
                if setting(db, &format!("ansible_approved_source:{role}"))? == receipt {
                    html.push_str("<p>Approuvé : <code>");
                    escape(html, role);
                    html.push_str("</code></p>");
                } else {
                    write!(html, r#"<form method="post" action="{ROUTE}"><input type="hidden" name="section" value="approve-sources"><input type="hidden" name="digest" value="{}"><button name="role" value="{role}">Approuver les fichiers pour {role}</button></form>"#, approved_sources::fingerprint(&receipt))?;
                }
            }
        }
    } else {
        html.push_str("<p>En attente d’un profil Git vérifié contenant la liste <code>ansible_approval_paths</code>.</p>");
    }
    render_approved_variables(db, html)?;
    html.push_str("</section>");
    Ok(())
}

// ASCII only: no invisible or reordering character can disguise a value being approved.
fn ascii_only(text: &str) -> String {
    let mut shown = String::new();
    for ch in text.chars() {
        if ch == '\n' || (' '..='~').contains(&ch) {
            shown.push(ch);
        } else {
            shown.extend(ch.escape_unicode());
        }
    }
    shown
}

/// Des variables telles qu’un administrateur les relit avant de les approuver.
pub(super) struct ReviewedVariables {
    pub(super) role: String,
    pub(super) used_by: Vec<String>,
    pub(super) text: String,
    pub(super) digest: String,
    pub(super) approvable: bool,
    pub(super) approved: bool,
}

pub(super) fn reviewed_variables(db: &Connection) -> Result<Vec<ReviewedVariables>, ErrorBox> {
    let mut reviewed = Vec::new();
    for entry in approved_sources::variables_in_use(db)? {
        let object = entry.object();
        // Written again from the parsed object, as the worker hands it to Ansible.
        let text = match &object {
            Some(object) => serde_json::to_string_pretty(object)?,
            None => entry.text.clone(),
        };
        let approvable = object.is_some();
        let approved = approvable
            && setting(db, &approved_sources::variables_key(&entry.role, &entry.text))? == entry.text;
        reviewed.push(ReviewedVariables {
            text: ascii_only(&text),
            digest: entry.digest(),
            approvable,
            approved,
            role: entry.role,
            used_by: entry.used_by,
        });
    }
    Ok(reviewed)
}

// Listed whatever the repository state: the variables come from models and devices, not from Git alone.
fn render_approved_variables(db: &Connection, html: &mut String) -> Result<(), ErrorBox> {
    let entries = reviewed_variables(db)?;
    if entries.is_empty() {
        return Ok(());
    }
    html.push_str(r"<h3>Variables supplémentaires</h3><p>Elles accompagnent le playbook à chaque exécution et peuvent en changer le résultat. Lisez-les avant de les approuver. Les caractères hors ASCII sont écrits <code>\u{…}</code>.</p>");
    for entry in entries {
        html.push_str("<p>Playbook <code>");
        escape(html, &entry.role);
        html.push_str("</code> · ");
        escape(html, &entry.used_by.join(", "));
        html.push_str(r#"</p><pre class="approval-variables"><code>"#);
        escape(html, &entry.text);
        html.push_str("</code></pre>");
        if !entry.approvable {
            html.push_str("<p>Ces variables ne forment pas un objet JSON simple (une clé <code>__ansible…</code> est réservée) : elles ne peuvent pas être approuvées.</p>");
        } else if entry.approved {
            html.push_str("<p>Variables approuvées.</p>");
        } else {
            write!(html, r#"<form method="post" action="{ROUTE}"><input type="hidden" name="section" value="approve-variables"><input type="hidden" name="digest" value="{}"><button>Approuver ces variables</button></form>"#, entry.digest)?;
        }
    }
    Ok(())
}

fn render_git(db: &Connection, html: &mut String) -> Result<(), ErrorBox> {
    let enabled = crate::worker::schedule::git_sync_enabled(db)?;
    let checked = if enabled { " checked" } else { "" };
    let repo = setting(db, "ansible_repo_url")?;
    let branch = with_default(db, "ansible_repo_branch", "main")?;
    let profile = setting(db, "ansible_repo_profile")?;
    let github_user = setting(db, "github_push_user")?;
    let token = !setting(db, "github_push_token")?.is_empty();
    write!(
        html,
        r#"<section class="panel panel--form" aria-labelledby="git-settings-heading">
<h2 id="git-settings-heading">Dépôt Git et modèles</h2>
<p>Le même dépôt peut fournir les playbooks Ansible et les modèles d’installation de TWT Deploy.</p>
<form class="form-stack" method="post" action="{ROUTE}"><input type="hidden" name="section" value="git">"#
    )?;
    text_field(
        html,
        "repo_url",
        "URL du dépôt Git",
        &repo,
        "https://github.com/organisation/configuration.git",
        r#"Copiez l’adresse depuis le bouton <strong>Code</strong> de GitHub. Pour un dépôt privé, utilisez son URL SSH et configurez une clé de lecture sur le serveur. Laissez vide si vous gérez vos playbooks sur le serveur. <a href="https://docs.github.com/fr/authentication/connecting-to-github-with-ssh/managing-deploy-keys#clés-de-déploiement" target="_blank" rel="noopener noreferrer">Configurer une clé de déploiement GitHub</a>."#,
    )?;
    text_field(
        html,
        "repo_branch",
        "Branche à suivre",
        &branch,
        "main",
        "Indiquez la branche sur laquelle se trouvent les modèles ou les playbooks, généralement <code>main</code>.",
    )?;
    write!(
        html,
        r#"<div class="field"><label class="check-label"><input type="checkbox" name="preset_git_enabled" value="on" aria-describedby="git-sync-help"{checked}> Synchroniser les modèles avec Git</label>
<small id="git-sync-help">Importe les modèles JSON du dépôt. En mode dépôt complet, ils se trouvent dans <code>host_vars/</code>. La synchronisation manuelle est disponible dans <a href="{}">Modèles d’installation</a>.</small></div>"#,
        super::presets::ROUTE,
    )?;

    write!(
        html,
        r#"<details class="ansible-details"{}><summary>Profil PXE (facultatif)</summary>
<div class="form-stack ansible-details-body">"#,
        if profile.is_empty() { "" } else { " open" }
    )?;
    text_field(
        html,
        "repo_profile",
        "Chemin du profil JSON",
        &profile,
        "pxe/profile.json",
        PROFILE_PATH_HELP,
    )?;
    html.push_str(
        r#"<div><p>Ce fichier se crée dans votre dépôt. Il indique le dossier des modèles, les playbooks autorisés et les fichiers à récupérer. Voici un exemple pour un dépôt qui contient <code>playbooks/base.yml</code>.</p>
<pre><code>{
  "schema_version": 1,
  "name": "installation-linux",
  "presets_path": "host_vars",
  "paths": ["host_vars", "playbooks"],
  "playbooks": { "base": "playbooks/base.yml" }
}</code></pre>
<p class="muted">Ajoutez à <code>paths</code> les dépendances de vos playbooks, par exemple le dossier <code>roles/</code>. Enregistrez ensuite le fichier sur la branche sélectionnée.</p></div>"#,
    );
    if !profile.is_empty() {
        html.push_str(r#"<p class="muted">Pour revenir à un dépôt complet, préparez un clone complet avant d’effacer le chemin du profil.</p>"#);
    }
    let approval_checked = if setting(db, "ansible_approved_sources")? == "on" { " checked" } else { "" };
    write!(html, r#"<label class="check-label"><input type="checkbox" name="approved_sources" value="on"{approval_checked}> Exiger une approbation des sources Ansible</label>
<small>Déclarez les fichiers à approuver dans <code>ansible_approval_paths</code> dans le profil Git. La liste doit inclure les playbooks et leurs dépendances.</small></div></details>"#)?;

    write!(
        html,
        r#"<details class="ansible-details"{}><summary>Publication sur GitHub (facultative)</summary>
<div class="form-stack ansible-details-body"><p>Renseignez ces champs pour publier vos modèles depuis TWT Deploy avec un jeton. Ce mode utilise l’URL SSH du dépôt GitHub configurée ci-dessus.</p>"#,
        if token || !github_user.is_empty() {
            " open"
        } else {
            ""
        },
    )?;
    text_field(
        html,
        "github_push_user",
        "Identifiant GitHub",
        &github_user,
        "utilisateur-github",
        "Indiquez le nom du compte GitHub qui crée le jeton.",
    )?;
    write!(
        html,
        r#"<div class="field"><label for="git-token">Jeton GitHub de publication</label>
<input id="git-token" type="password" name="github_push_token" autocomplete="new-password" aria-describedby="git-token-help" placeholder="{}">
<small id="git-token-help">Dans GitHub, choisissez le propriétaire, limitez le jeton au dépôt dans lequel publier les modèles et sélectionnez <strong>Contents → Read and write</strong>. Collez ensuite ici le jeton généré. <a href="https://github.com/settings/personal-access-tokens/new?name=PXE%20Tools&amp;contents=write" target="_blank" rel="noopener noreferrer">Créer un jeton GitHub</a>.</small></div>"#,
        if token {
            "Jeton enregistré · laisser vide pour le conserver"
        } else {
            "Coller le jeton GitHub"
        }
    )?;
    if token {
        html.push_str(r#"<label class="check-label"><input type="checkbox" name="github_push_token_clear" value="1"> Supprimer le jeton enregistré</label>"#);
    }
    html.push_str(r#"</div></details><div class="form-actions ansible-save"><button>Enregistrer les réglages Git</button></div></form></section>"#);
    Ok(())
}

fn render_module(db: &Connection, html: &mut String, issued: Option<&str>) -> Result<(), ErrorBox> {
    let checked = if setting(db, "ansible_enabled")? == "on" {
        " checked"
    } else {
        ""
    };
    write!(
        html,
        r#"<form class="form-stack permission-form" method="post" action="{ROUTE}"><input type="hidden" name="section" value="module">
<label class="check-label"><input type="checkbox" name="ansible_enabled" value="on"{checked}> Activer le module</label>"#
    )?;
    let target = setting(db, "ansible_target_user")?;
    text_field(
        html,
        "target_user",
        "Compte SSH sur les machines cibles",
        if target == DEFAULT_TARGET_USER { "" } else { &target },
        DEFAULT_TARGET_USER,
        "Ansible utilise ce compte par défaut pour se connecter aux machines à configurer. Laissez vide pour utiliser <code>ansible</code>. TWT Deploy crée ce compte lors d’une installation Debian avec un playbook et une clé publique configurée.",
    )?;
    let workspace = workdir_override();
    let directory = workspace
        .as_deref()
        .unwrap_or_else(|| Path::new(DEFAULT_WORKDIR));
    html.push_str(
        r#"<dl class="field ansible-workdir"><dt>Dossier local des playbooks</dt><dd><code>"#,
    );
    escape(html, &directory.to_string_lossy());
    html.push_str(r#"</code><small>Le service Ansible conserve ici sa copie du dépôt Git. Si vous gérez les fichiers directement sur le serveur, placez-les dans le sous-dossier <code>playbooks/</code>.</small></dd></dl>"#);
    match super::preset_ansible::Choices::read(db)? {
        super::preset_ansible::Choices::Local => {}
        super::preset_ansible::Choices::Pending => html.push_str("<small>Profil Git à vérifier. Synchronisez le dépôt depuis les modèles d’installation.</small>"),
        super::preset_ansible::Choices::Profile(roles) => {
            html.push_str("<small>Playbooks autorisés par le profil · ");
            escape(html, &roles.join(", "));
            html.push_str("</small>");
        }
    }
    let (public_key, key_on_worker) = ssh_keys(db)?;
    html.push_str(r#"<div class="field"><label for="ansible-ssh-key">Clé publique SSH</label><textarea id="ansible-ssh-key" name="ssh_pubkey" aria-describedby="ansible-ssh-key-help">"#);
    escape(html, &public_key);
    let key_installed = if key_on_worker {
        "présente sur le worker"
    } else {
        "indisponible sur le worker"
    };
    write!(
        html,
        r#"</textarea><small id="ansible-ssh-key-help">Utilisez la clé publique qui correspond à la clé privée du service Ansible. Sur les cibles déjà installées, ajoutez-la au compte SSH choisi ci-dessus. Clé privée SSH · {key_installed}.</small></div>"#
    )?;
    if !setting(db, "ansible_ssh_privkey")?.is_empty() {
        html.push_str(r#"<label class="check-label"><input type="checkbox" name="ssh_privkey_clear" value="1"> Supprimer l’ancienne clé privée enregistrée en base</label>"#);
    }
    let webhook = if setting(db, "ansible_repo_webhook_enabled")? == "on" {
        " checked"
    } else {
        ""
    };
    let webhook_secret = !setting(db, "ansible_repo_webhook_secret")?.is_empty();
    let webhook_open = if !webhook.is_empty() || webhook_secret || issued.is_some() {
        " open"
    } else {
        ""
    };
    write!(
        html,
        r##"<details class="ansible-details"{webhook_open}><summary>Redéploiement automatique (facultatif)</summary>
<div class="form-stack ansible-details-body">
<p>Un webhook GitHub avertit TWT Deploy des changements poussés sur la branche configurée et peut lancer Ansible sur les machines qui ont activé le redéploiement automatique.</p>
<label class="check-label"><input type="checkbox" name="webhook_enabled" value="on"{webhook} aria-describedby="webhook-help"> Activer les redéploiements automatiques</label>
<small id="webhook-help">Dans les réglages du dépôt GitHub, ajoutez un webhook pour les événements <code>push</code>. Pour son adresse, ajoutez <code>{}</code> à l’URL HTTPS de TWT Deploy.</small>
<div class="field"><label for="webhook-secret-input">Secret de signature</label>
<input id="webhook-secret-input" type="password" name="webhook_secret" autocomplete="new-password" aria-describedby="webhook-secret-help" placeholder="{}">
<small id="webhook-secret-help">Utilisez la même valeur dans GitHub et TWT Deploy pour authentifier les notifications du dépôt.</small></div>"##,
        super::ansible_webhook::ROUTE,
        if webhook_secret {
            "Secret enregistré"
        } else {
            ""
        }
    )?;
    if webhook_secret {
        html.push_str(r#"<label class="check-label"><input type="checkbox" name="webhook_secret_clear" value="1"> Supprimer le secret enregistré</label>"#);
    }
    if let Some(secret) = issued {
        html.push_str(
            r#"<small>Copiez le nouveau secret du webhook GitHub <code id="webhook-secret">"#,
        );
        escape(html, secret);
        html.push_str("</code></small>");
    }
    if workspace.is_none() {
        text_field(
            html,
            "playbooks_dir",
            "Dossier local lu par le webhook (facultatif)",
            &with_default(db, "ansible_playbooks_dir", DEFAULT_WORKDIR)?,
            DEFAULT_WORKDIR,
            "Ce chemin sert au webhook pour repérer les machines concernées. Le dossier d’exécution du service est défini par <code>ANSIBLE_WORKDIR</code>.",
        )?;
    }
    html.push_str(r#"<div class="form-actions ansible-save"><button class="button--quiet" name="webhook_action" value="regen_secret">Générer un secret de signature</button></div></div></details>
<div class="form-actions ansible-save"><button>Enregistrer le module</button></div></form>"#);
    Ok(())
}

fn text_field(
    html: &mut String,
    field: &str,
    label: &str,
    value: &str,
    placeholder: &str,
    help: &str,
) -> std::fmt::Result {
    write!(
        html,
        r#"<div class="field"><label for="integration-{field}">{label}</label>
<input id="integration-{field}" name="{field}" placeholder="{placeholder}" autocomplete="off" spellcheck="false" aria-describedby="integration-{field}-help" value=""#
    )?;
    escape(html, value);
    write!(
        html,
        r#""><small id="integration-{field}-help">{help}</small></div>"#
    )
}

pub(super) fn runtime_status(db: &Connection) -> rusqlite::Result<&'static str> {
    let raw = setting(db, "ansible_runtime_status")?;
    let state: Value = serde_json::from_str(&raw).unwrap_or_default();
    let now = crate::now();
    Ok(
        match (state["state"].as_str(), state["checked_at"].as_i64()) {
            (state, Some(checked)) if (now - 180..=now + 30).contains(&checked) => match state {
                Some("ready") => "prêt",
                Some("unavailable") => "indisponible",
                Some("not_configured") => "à configurer",
                _ => "état inconnu",
            },
            _ => "état inconnu",
        },
    )
}

/// La clé publique enregistrée, sinon celle que le service a posée, et la présence de sa clé privée.
pub(super) fn ssh_keys(db: &Connection) -> rusqlite::Result<(String, bool)> {
    let key_path = env::var_os("PXE_ANSIBLE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/ansible"))
        .join(".ssh/ansible_automation");
    let mut public_key = setting(db, "ansible_ssh_pubkey")?;
    if public_key.is_empty() {
        if let Ok(file) = fs::File::open(key_path.with_extension("pub")) {
            let mut raw = String::new();
            if file.take(8192).read_to_string(&mut raw).is_ok() && valid_pubkey(raw.trim()) {
                public_key = raw.trim().to_owned();
            }
        }
    }
    Ok((public_key, key_path.is_file()))
}

/// Approuve les fichiers présentés pour un playbook. Faux s’ils ont changé depuis leur lecture.
pub(super) fn approve(db: &Connection, role: &str, digest: &str) -> Result<bool, ErrorBox> {
    let current = approved_sources::candidate(db)?
        .and_then(|candidate| approved_sources::receipt(&candidate, role));
    let Some(receipt) = current.filter(|receipt| digest == approved_sources::fingerprint(receipt))
    else {
        return Ok(false);
    };
    store(db, &format!("ansible_approved_source:{role}"), &receipt)?;
    Ok(true)
}

/// Approuve les variables présentées. Faux si elles ont changé depuis leur lecture, ou si elles ne
/// s’approuvent pas.
pub(super) fn approve_variables(db: &Connection, digest: &str) -> Result<bool, ErrorBox> {
    let found = approved_sources::variables_in_use(db)?
        .into_iter()
        .find(|entry| entry.object().is_some() && digest == entry.digest());
    let Some(entry) = found else {
        return Ok(false);
    };
    store(db, &approved_sources::variables_key(&entry.role, &entry.text), &entry.text)?;
    Ok(true)
}

type Mutation = (Vec<(&'static str, String)>, Option<String>);
/// Le champ de formulaire en cause, vide s’il n’y en a pas un seul, et le message.
pub(super) type Refused = (&'static str, &'static str);
pub(super) type Fields<'a> = HashMap<std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>>;

pub(super) fn git_settings(
    db: &Connection,
    fields: &Fields<'_>,
) -> Result<Result<Mutation, Refused>, ErrorBox> {
    if fields.keys().any(|key| {
        !matches!(
            key.as_ref(),
            "preset_git_enabled"
                | "approved_sources"
                | "repo_url"
                | "repo_branch"
                | "repo_profile"
                | "github_push_user"
                | "github_push_token"
                | "github_push_token_clear"
        )
    }) {
        return Ok(Err(("", "Formulaire Git invalide\n")));
    }
    let value = |key| fields.get(key).map(|value| value.trim());
    let enabled = match value("preset_git_enabled") {
        Some("on") => "on",
        None | Some("off") => "off",
        _ => return Ok(Err(("preset_git_enabled", "Choix de synchronisation Git invalide\n"))),
    };
    let current_repo = setting(db, "ansible_repo_url")?;
    let current_branch = with_default(db, "ansible_repo_branch", "main")?;
    let current_profile = setting(db, "ansible_repo_profile")?;
    let repo = value("repo_url").unwrap_or(&current_repo);
    let branch = value("repo_branch").unwrap_or(&current_branch);
    let profile = value("repo_profile").unwrap_or(&current_profile);
    let directory = with_default(db, "ansible_playbooks_dir", DEFAULT_WORKDIR)?;
    if !valid_repository(repo) || (enabled == "on" && repo.is_empty()) {
        return Ok(Err(("repo_url", "URL du dépôt Git invalide\n")));
    }
    if !valid_branch(branch) {
        return Ok(Err(("repo_branch", "Branche Git invalide\n")));
    }
    if !profile_allowed(profile, &directory) {
        return Ok(Err(("repo_profile", "Profil Git invalide ou clone partiel encore actif\n")));
    }
    let approved = match value("approved_sources") {
        Some("on") if !repo.is_empty() && !profile.is_empty() => "on",
        None | Some("off") => "off",
        _ => return Ok(Err(("approved_sources", "L’approbation Ansible exige un dépôt et un profil Git.\n"))),
    };
    let mut values = vec![
        ("ansible_approved_sources", approved.to_owned()),
        ("preset_git_enabled", enabled.to_owned()),
        ("ansible_repo_url", repo.to_owned()),
        ("ansible_repo_branch", branch.to_owned()),
        ("ansible_repo_profile", profile.to_owned()),
    ];
    if let Some(user) = value("github_push_user") {
        values.push(("github_push_user", user.to_owned()));
    }
    if let Err(message) = save_secret(
        fields,
        "github_push_token",
        "github_push_token_clear",
        "github_push_token",
        &mut values,
    ) {
        return Ok(Err(("github_push_token", message)));
    }
    Ok(Ok((values, None)))
}

pub(super) fn profile_allowed(profile: &str, directory: &str) -> bool {
    valid_profile(profile)
        && (!profile.is_empty()
            || fs::symlink_metadata(workdir(directory).join(".git/info/sparse-checkout")).is_err())
}

fn save_secret(
    fields: &Fields<'_>,
    name: &str,
    clear: &str,
    key: &'static str,
    values: &mut Vec<(&'static str, String)>,
) -> Result<(), &'static str> {
    match fields.get(clear).map(|value| value.trim()) {
        Some("1") => values.push((key, String::new())),
        None | Some("") => {
            if let Some(secret) = fields.get(name).filter(|secret| !secret.is_empty()) {
                let ciphertext = instance_secrets::seal(secret.as_bytes())
                    .map_err(|_| "Clé maître de l’instance ou chiffrement indisponible\n")?;
                values.push((key, ciphertext));
            }
        }
        _ => return Err("Formulaire invalide\n"),
    }
    Ok(())
}

pub(super) fn settings(
    db: &Connection,
    fields: &Fields<'_>,
    module_only: bool,
) -> Result<Result<Mutation, Refused>, ErrorBox> {
    let get = |key| fields.get(key).map(|value| value.as_ref());
    let value = |key| get(key).unwrap_or_default().trim();
    if fields.keys().any(|name| {
        !matches!(
            name.as_ref(),
            "ansible_enabled"
                | "preset_git_enabled"
                | "repo_url"
                | "repo_branch"
                | "repo_profile"
                | "target_user"
                | "playbooks_dir"
                | "github_push_user"
                | "github_push_token"
                | "github_push_token_clear"
                | "ssh_pubkey"
                | "ssh_privkey"
                | "ssh_privkey_clear"
                | "webhook_enabled"
                | "webhook_action"
                | "webhook_secret"
                | "webhook_secret_clear"
        )
    }) || !value("ssh_privkey").is_empty()
        || [
            "ssh_privkey_clear",
            "github_push_token_clear",
            "webhook_secret_clear",
        ]
        .into_iter()
        .any(|field| !matches!(value(field), "" | "1"))
        || !matches!(value("webhook_action"), "" | "regen_secret")
    {
        return Ok(Err(("", "Formulaire invalide ou clé privée SSH fournie\n")));
    }
    let enabled = fields.contains_key("ansible_enabled");
    let git = get("preset_git_enabled");
    if git.is_some_and(|value| !matches!(value, "on" | "off")) {
        return Ok(Err(("preset_git_enabled", "Choix de synchronisation Git invalide\n")));
    }
    let rotate = value("webhook_action") == "regen_secret";
    let webhook = fields.contains_key("webhook_enabled");
    let webhook_value = if webhook { "on" } else { "off" }.to_owned();
    let current_repo = setting(db, "ansible_repo_url")?;
    if rotate {
        if webhook && current_repo.trim().is_empty() {
            return Ok(Err(("webhook_enabled", "Enregistrez le dépôt Git avant d’activer le webhook\n")));
        }
        let secret = crate::random_hex::<32>()?;
        let Ok(encoded) = instance_secrets::seal(secret.as_bytes()) else {
            return Ok(Err((
                "",
                "Clé maître de l’instance ou chiffrement indisponible\n",
            )));
        };
        return Ok(Ok((
            vec![
                ("ansible_repo_webhook_secret", encoded),
                ("ansible_repo_webhook_enabled", webhook_value),
            ],
            Some(secret),
        )));
    }
    let current_directory = with_default(db, "ansible_playbooks_dir", DEFAULT_WORKDIR)?;
    let mut values = vec![(
        "ansible_enabled",
        if enabled { "on" } else { "off" }.to_owned(),
    )];
    if value("ssh_privkey_clear") == "1" {
        values.push(("ansible_ssh_privkey", String::new()));
    }
    if !module_only {
        let current_branch = with_default(db, "ansible_repo_branch", "main")?;
        let branch = get("repo_branch").unwrap_or(&current_branch).trim();
        if !valid_branch(branch) {
            return Ok(Err(("repo_branch", "Branche Git invalide\n")));
        }
        let current_profile = setting(db, "ansible_repo_profile")?;
        let profile = get("repo_profile").unwrap_or(&current_profile).trim();
        if !profile_allowed(profile, &current_directory) {
            return Ok(Err(("repo_profile", "Profil Git invalide ou clone partiel encore actif\n")));
        }
        values.extend([
            ("ansible_repo_branch", branch.to_owned()),
            ("ansible_repo_profile", profile.to_owned()),
        ]);
        if let Some(git) = git {
            values.push(("preset_git_enabled", git.to_owned()));
        }
        if !enabled && git != Some("on") {
            return Ok(Ok((values, None)));
        }
    }
    let repository = if module_only {
        &current_repo
    } else {
        get("repo_url").unwrap_or(&current_repo)
    }
    .trim();
    let current_user = setting(db, "ansible_target_user")?;
    let user = get("target_user").unwrap_or(&current_user).trim();
    let user = if user.is_empty() {
        DEFAULT_TARGET_USER
    } else {
        user
    };
    let directory = get("playbooks_dir").unwrap_or(&current_directory).trim();
    let directory = if directory.is_empty() {
        DEFAULT_WORKDIR
    } else {
        directory
    };
    let current_key = setting(db, "ansible_ssh_pubkey")?;
    let public_key = get("ssh_pubkey").unwrap_or(&current_key).trim();
    if !module_only
        && (!valid_repository(repository) || (git == Some("on") && repository.is_empty()))
    {
        return Ok(Err(("repo_url", "URL du dépôt Git invalide\n")));
    }
    if webhook && repository.is_empty() {
        return Ok(Err((
            "webhook_enabled",
            "Désactivez le webhook pour utiliser des playbooks locaux\n",
        )));
    }
    if !preseed::technical_account(user)
        || !directory.starts_with('/')
        || directory.bytes().any(|byte| byte.is_ascii_control())
    {
        let field = if preseed::technical_account(user) {
            "playbooks_dir"
        } else {
            "target_user"
        };
        return Ok(Err((field, "Compte technique ou répertoire des playbooks invalide\n")));
    }
    if !public_key.is_empty() && !valid_pubkey(public_key) {
        return Ok(Err(("ssh_pubkey", "Clé publique SSH invalide\n")));
    }
    values.extend([
        ("ansible_ssh_pubkey", public_key.to_owned()),
        ("ansible_playbooks_dir", directory.to_owned()),
        ("ansible_target_user", user.to_owned()),
        ("ansible_repo_webhook_enabled", webhook_value),
    ]);
    if !module_only {
        values.push(("ansible_repo_url", repository.to_owned()));
        if !value("github_push_user").is_empty() {
            values.push(("github_push_user", value("github_push_user").to_owned()));
        }
        if let Err(message) = save_secret(
            fields,
            "github_push_token",
            "github_push_token_clear",
            "github_push_token",
            &mut values,
        ) {
            return Ok(Err(("github_push_token", message)));
        }
    }
    if let Err(message) = save_secret(
        fields,
        "webhook_secret",
        "webhook_secret_clear",
        "ansible_repo_webhook_secret",
        &mut values,
    ) {
        return Ok(Err(("webhook_secret", message)));
    }
    Ok(Ok((values, None)))
}

pub(super) fn workdir(configured: &str) -> PathBuf {
    workdir_override().unwrap_or_else(|| {
        PathBuf::from(if configured.trim().is_empty() {
            DEFAULT_WORKDIR
        } else {
            configured
        })
    })
}

pub(super) fn workdir_override() -> Option<PathBuf> {
    env::var_os("ANSIBLE_WORKDIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub(super) fn with_default(db: &Connection, key: &str, default: &str) -> rusqlite::Result<String> {
    let configured = setting(db, key)?;
    Ok(if configured.is_empty() {
        default.to_owned()
    } else {
        configured
    })
}

pub(super) fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 255
        && branch != "HEAD"
        && !branch.contains("..")
        && branch.split('/').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && !segment.ends_with('.')
                && !segment.ends_with(".lock")
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        })
}

pub(super) fn valid_profile(profile: &str) -> bool {
    profile.is_empty()
        || profile.len() <= 512
            && profile.ends_with(".json")
            && !profile.contains("..")
            && profile.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && !segment.eq_ignore_ascii_case(".git")
                    && segment
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            })
}

pub(super) fn valid_repository(repo: &str) -> bool {
    repo.is_empty()
        || repo.ends_with(".git")
            && !repo.chars().any(char::is_whitespace)
            && !repo.bytes().any(|byte| byte.is_ascii_control())
            && (["https://", "http://", "ssh://"].into_iter().any(|prefix| {
                repo.strip_prefix(prefix)
                    .and_then(|tail| tail.split_once('/'))
                    .is_some_and(|(host, path)| !host.is_empty() && path.len() > 4)
            }) || repo
                .strip_prefix("git@")
                .and_then(|tail| tail.split_once(':'))
                .is_some_and(|(host, path)| {
                    !host.is_empty()
                        && path.len() > 4
                        && host
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                }))
}

fn valid_pubkey(key: &str) -> bool {
    if key.contains(['\r', '\n', '\0']) {
        return false;
    }
    let mut parts = key.split_whitespace();
    let Some(kind) = parts.next() else {
        return false;
    };
    let Some(data) = parts.next() else {
        return false;
    };
    (matches!(kind, "ssh-ed25519" | "ssh-rsa" | "ssh-dss")
        || kind.strip_prefix("ecdsa-sha2-").is_some_and(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        }))
        && !data.is_empty()
        && (STANDARD.decode(data).is_ok() || STANDARD_NO_PAD.decode(data).is_ok())
}

fn vault_dir() -> PathBuf {
    env::var_os("PXE_VAULT_UNLOCK_DIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/dev/shm/pxe-vault"))
}

pub(super) fn valid_vault_password(password: &str) -> bool {
    (1..=1024).contains(&password.len()) && !password.contains('\0')
}

pub(super) fn vault_pending() -> bool {
    vault_dir().join("unlock").is_file()
}

/// Déposé en mémoire pour la prochaine exécution, qui le consomme. Rien ne le relit ici.
pub(crate) fn save_vault(password: &[u8]) -> io::Result<()> {
    let directory = vault_dir();
    match fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(&directory)?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 || metadata.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Unsafe Vault directory",
        ));
    }
    let staging = directory.join(format!("unlock-{}", crate::random_hex::<16>()?));
    let result = (|| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)?
            .write_all(password)?;
        fs::rename(&staging, directory.join("unlock"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staging);
    }
    result
}

fn invalid(message: &'static str) -> Reply {
    plain(StatusCode::UNPROCESSABLE_ENTITY, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, html, DatabaseFile};

    fn submit(file: &DatabaseFile, fields: &[(&str, &str)]) -> StatusCode {
        let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish();
        serve(&file.open(), &file.0, false, Some(Bytes::from(body))).unwrap().status()
    }

    // The worker computes the same key: tests/integration/test_ansible_redeploy.py holds this value too.
    #[test]
    fn the_key_of_approved_variables_is_shared_with_the_worker() {
        assert_eq!(
            approved_sources::variables_key("web", r#"{"site":"demo"}"#),
            "ansible_approved_variables:e9964891f65e9579e94e633d93692b528582fb4f24b22443997361aedf3004a8"
        );
    }

    #[test]
    fn the_variables_of_models_and_devices_are_read_before_being_approved() {
        let file = DatabaseFile::new(
            r#"INSERT INTO settings(key,value) VALUES('ansible_approved_sources','on');
               INSERT INTO presets(name,distro,admin_user_login,ansible_role,ansible_extra_vars) VALUES
                 ('Modèle Web','debian','technique','web','{"site":"<demo>"}'),
                 ('Modèle fichier','debian','technique','web','@vars.yml'),
                 ('Sans variables','debian','technique','web',NULL);
               INSERT INTO machines(mac,hostname,status,install_config_json) VALUES
                 ('02:00:00:00:00:01','srv-demo','installed','{"ansible_role":"db","ansible_extra_vars":"{\"tier\":1}"}'),
                 ('02:00:00:00:00:02','srv-vide','installed','{"ansible_role":"db","ansible_extra_vars":null}'),
                 ('02:00:00:00:00:03','srv-casse','installed','not json');"#,
        );
        let db = file.open();

        let entries = approved_sources::variables_in_use(&db).unwrap();
        let listed: Vec<_> = entries.iter().map(|entry| (entry.role.as_str(), entry.text.as_str())).collect();
        assert_eq!(listed, [("db", r#"{"tier":1}"#), ("web", "@vars.yml"), ("web", r#"{"site":"<demo>"}"#)]);

        let mut page = String::new();
        render_approved_sources(&db, &mut page).unwrap();
        assert!(page.contains("Modèle Web") && page.contains("srv-demo"), "{page}");
        assert!(page.contains("&lt;demo&gt;") && !page.contains("<demo>"), "{page}");
        assert!(page.contains("ne peuvent pas être approuvées"), "{page}");
        assert_eq!(page.matches(r#"value="approve-variables""#).count(), 2, "no button for @file: {page}");

        let digest = entries[2].digest();
        assert_eq!(submit(&file, &[("section", "approve-variables"), ("digest", &"0".repeat(64))]), StatusCode::CONFLICT);
        assert_eq!(submit(&file, &[("section", "approve-variables"), ("digest", &entries[1].digest())]), StatusCode::CONFLICT);
        assert_eq!(submit(&file, &[("section", "approve-variables"), ("digest", &digest)]), StatusCode::SEE_OTHER);
        let key = approved_sources::variables_key("web", r#"{"site":"<demo>"}"#);
        assert_eq!(setting(&db, &key).unwrap(), r#"{"site":"<demo>"}"#);

        let after = html(render(&db, None, None).unwrap());
        assert_eq!(after.matches(r#"value="approve-variables""#).count(), 1, "{after}");
    }

    #[test]
    fn what_is_shown_cannot_hide_what_would_run() {
        let db = database();
        db.execute_batch(
            "INSERT INTO settings(key,value) VALUES('ansible_approved_sources','on');
             INSERT INTO presets(name,distro,admin_user_login,ansible_role,ansible_extra_vars) VALUES
               ('Invisible','debian','technique','web',json_object('line','a' || char(8238) || 'b' || char(133))),
               ('Types Ansible','debian','technique','web','{\"x\":[{\"__ansible_vault\":\"data\"}]}');",
        ).unwrap();

        let mut page = String::new();
        render_approved_sources(&db, &mut page).unwrap();
        assert!(page.contains(r"a\u{202e}b\u{85}"), "{page}");
        assert!(!page.contains('\u{202e}') && !page.contains('\u{85}'), "{page}");
        assert_eq!(page.matches(r#"value="approve-variables""#).count(), 1, "no button for a reserved key: {page}");
    }

    #[test]
    fn variables_need_an_approval_only_while_sources_do() {
        let db = database();
        let plan = serde_json::json!({"ansible_role": "web", "ansible_extra_vars": r#" {"site":"demo"} "#});
        assert!(approved_sources::variables_approved(&db, &plan).unwrap());
        store(&db, "ansible_approved_sources", "on").unwrap();
        assert!(!approved_sources::variables_approved(&db, &plan).unwrap());
        let key = approved_sources::variables_key("web", r#"{"site":"demo"}"#);
        store(&db, &key, r#"{"site":"demo"}"#).unwrap();
        assert!(approved_sources::variables_approved(&db, &plan).unwrap());
        for other in [
            serde_json::json!({"ansible_role": "db", "ansible_extra_vars": r#"{"site":"demo"}"#}),
            serde_json::json!({"ansible_role": "web", "ansible_extra_vars": r#"{"site":"prod"}"#}),
            serde_json::json!({"ansible_role": "web", "ansible_extra_vars": {"site": "demo"}}),
        ] {
            assert!(!approved_sources::variables_approved(&db, &other).unwrap(), "{other}");
        }
    }
}
