// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    admin::escape,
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
const DEFAULT_WORKDIR: &str = "/home/ansible/ansible";

pub(super) enum Activation {
    Saved,
    Installing,
    Busy,
}

pub(super) const APT_BUSY: &str =
    "Une opération APT est en cours. Attendez sa fin, puis enregistrez à nouveau.";

const MODULE_REQUIRED: &str = "Installez le module Ansible avant de configurer son exécution.";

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
                "Method not allowed\n",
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
        let Some(password) = fields.get("vault_password").filter(|value| {
            fields.len() == 1 && (1..=1024).contains(&value.len()) && !value.contains('\0')
        }) else {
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
        Err(message) => return Ok(invalid(message)),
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
    let mut html = String::from(
        r#"<nav class="page-links"><a href="/settings">Paramètres PXE</a></nav>
<div class="panel-stack"><section class="panel panel--form" aria-labelledby="ansible-module-heading">
<h2 id="ansible-module-heading">Module d’exécution</h2>"#,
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
    if installed {
        let pending = if vault_dir().join("unlock").is_file() {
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

fn render_git(db: &Connection, html: &mut String) -> Result<(), ErrorBox> {
    let enabled = crate::worker::schedule::git_sync_enabled(db)?;
    let checked = if enabled { " checked" } else { "" };
    write!(
        html,
        r#"<section class="panel panel--form" aria-labelledby="git-settings-heading">
<h2 id="git-settings-heading">Synchronisation des modèles Git</h2>
<form class="form-stack" method="post" action="{ROUTE}"><input type="hidden" name="section" value="git">
<label class="check-label"><input type="checkbox" name="preset_git_enabled" value="on"{checked}> Synchroniser les modèles avec Git</label>"#
    )?;
    text_fields(
        db,
        html,
        &[
            ("URL du dépôt Git", "repo_url", "ansible_repo_url", ""),
            ("Branche", "repo_branch", "ansible_repo_branch", "main"),
            (
                "Manifeste JSON du profil",
                "repo_profile",
                "ansible_repo_profile",
                "",
            ),
            (
                "Identifiant GitHub",
                "github_push_user",
                "github_push_user",
                "",
            ),
        ],
    )?;
    let token = !setting(db, "github_push_token")?.is_empty();
    write!(
        html,
        r#"<div class="field"><label for="git-token">Jeton GitHub</label>
<input id="git-token" type="password" name="github_push_token" autocomplete="new-password" placeholder="{}"></div>"#,
        if token {
            "Jeton enregistré"
        } else {
            "Facultatif"
        }
    )?;
    if token {
        html.push_str(r#"<label class="check-label"><input type="checkbox" name="github_push_token_clear" value="1"> Supprimer le jeton enregistré</label>"#);
    }
    html.push_str(r#"<div class="form-actions"><button>Enregistrer les réglages Git</button></div></form></section>"#);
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
    text_fields(
        db,
        html,
        &[
            (
                "Utilisateur technique",
                "target_user",
                "ansible_target_user",
                "ansible",
            ),
            (
                "Répertoire des playbooks",
                "playbooks_dir",
                "ansible_playbooks_dir",
                DEFAULT_WORKDIR,
            ),
        ],
    )?;
    match super::preset_ansible::Choices::read(db)? {
        super::preset_ansible::Choices::Local => {}
        super::preset_ansible::Choices::Pending => html.push_str("<small>Profil Git à vérifier. Synchronisez le dépôt depuis les modèles d’installation.</small>"),
        super::preset_ansible::Choices::Profile(roles) => {
            html.push_str("<small>Playbooks autorisés par le profil · ");
            escape(html, &roles.join(", "));
            html.push_str("</small>");
        }
    }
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
    html.push_str(r#"<div class="field"><label for="ansible-ssh-key">Clé publique SSH</label><textarea id="ansible-ssh-key" name="ssh_pubkey">"#);
    escape(html, &public_key);
    let key_installed = if key_path.is_file() {
        "présente sur le worker"
    } else {
        "indisponible sur le worker"
    };
    write!(
        html,
        "</textarea><small>Clé privée SSH · {key_installed}</small></div>"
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
    write!(
        html,
        r#"<fieldset class="form-stack"><legend>Webhook GitHub</legend>
<small>Point d’entrée HTTPS <code>{}</code></small>
<label class="check-label"><input type="checkbox" name="webhook_enabled" value="on"{webhook}> Activer les redéploiements automatiques</label>
<div class="field"><label for="webhook-secret-input">Secret de signature</label>
<input id="webhook-secret-input" type="password" name="webhook_secret" autocomplete="new-password" placeholder="{}"></div>"#,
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
    html.push_str(r#"<div class="form-actions"><button class="button--quiet" name="webhook_action" value="regen_secret">Générer un secret de signature</button></div></fieldset>
<div class="form-actions"><button>Enregistrer le module</button></div></form>"#);
    Ok(())
}

fn text_fields(
    db: &Connection,
    html: &mut String,
    fields: &[(&str, &str, &str, &str)],
) -> Result<(), ErrorBox> {
    for (label, field, key, fallback) in fields {
        write!(
            html,
            r#"<div class="field"><label for="integration-{field}">{label}</label>
<input id="integration-{field}" name="{field}" value=""#
        )?;
        escape(html, &with_default(db, key, fallback)?);
        html.push_str(r#""></div>"#);
    }
    Ok(())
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

type Mutation = (Vec<(&'static str, String)>, Option<String>);
type Fields<'a> = HashMap<std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>>;

fn git_settings(
    db: &Connection,
    fields: &Fields<'_>,
) -> Result<Result<Mutation, &'static str>, ErrorBox> {
    if fields.keys().any(|key| {
        !matches!(
            key.as_ref(),
            "preset_git_enabled"
                | "repo_url"
                | "repo_branch"
                | "repo_profile"
                | "github_push_user"
                | "github_push_token"
                | "github_push_token_clear"
        )
    }) {
        return Ok(Err("Formulaire Git invalide\n"));
    }
    let value = |key| fields.get(key).map(|value| value.trim());
    let enabled = match value("preset_git_enabled") {
        Some("on") => "on",
        None | Some("off") => "off",
        _ => return Ok(Err("Choix de synchronisation Git invalide\n")),
    };
    let current_repo = setting(db, "ansible_repo_url")?;
    let current_branch = with_default(db, "ansible_repo_branch", "main")?;
    let current_profile = setting(db, "ansible_repo_profile")?;
    let repo = value("repo_url").unwrap_or(&current_repo);
    let branch = value("repo_branch").unwrap_or(&current_branch);
    let profile = value("repo_profile").unwrap_or(&current_profile);
    let directory = with_default(db, "ansible_playbooks_dir", DEFAULT_WORKDIR)?;
    if !valid_repository(repo) || (enabled == "on" && repo.is_empty()) {
        return Ok(Err("URL du dépôt Git invalide\n"));
    }
    if !valid_branch(branch) {
        return Ok(Err("Branche Git invalide\n"));
    }
    if !profile_allowed(profile, &directory) {
        return Ok(Err("Profil Git invalide ou clone partiel encore actif\n"));
    }
    let mut values = vec![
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
        return Ok(Err(message));
    }
    Ok(Ok((values, None)))
}

fn profile_allowed(profile: &str, directory: &str) -> bool {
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

fn settings(
    db: &Connection,
    fields: &Fields<'_>,
    module_only: bool,
) -> Result<Result<Mutation, &'static str>, ErrorBox> {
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
        return Ok(Err("Formulaire invalide ou clé privée SSH fournie\n"));
    }
    let enabled = fields.contains_key("ansible_enabled");
    let git = get("preset_git_enabled");
    if git.is_some_and(|value| !matches!(value, "on" | "off")) {
        return Ok(Err("Choix de synchronisation Git invalide\n"));
    }
    let rotate = value("webhook_action") == "regen_secret";
    let webhook = fields.contains_key("webhook_enabled");
    let webhook_value = if webhook { "on" } else { "off" }.to_owned();
    let current_repo = setting(db, "ansible_repo_url")?;
    if rotate {
        if webhook && current_repo.trim().is_empty() {
            return Ok(Err("Enregistrez le dépôt Git avant d’activer le webhook\n"));
        }
        let secret = crate::random_hex::<32>()?;
        let Ok(encoded) = instance_secrets::seal(secret.as_bytes()) else {
            return Ok(Err(
                "Clé maître de l’instance ou chiffrement indisponible\n",
            ));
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
            return Ok(Err("Branche Git invalide\n"));
        }
        let current_profile = setting(db, "ansible_repo_profile")?;
        let profile = get("repo_profile").unwrap_or(&current_profile).trim();
        if !profile_allowed(profile, &current_directory) {
            return Ok(Err("Profil Git invalide ou clone partiel encore actif\n"));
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
    let current_user = with_default(db, "ansible_target_user", "ansible")?;
    let user = get("target_user").unwrap_or(&current_user).trim();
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
        return Ok(Err("URL du dépôt Git invalide\n"));
    }
    if webhook && repository.is_empty() {
        return Ok(Err(
            "Désactivez le webhook pour utiliser des playbooks locaux\n",
        ));
    }
    if !preseed::technical_account(user)
        || !directory.starts_with('/')
        || directory.bytes().any(|byte| byte.is_ascii_control())
    {
        return Ok(Err(
            "Compte technique ou répertoire des playbooks invalide\n",
        ));
    }
    if !public_key.is_empty() && !valid_pubkey(public_key) {
        return Ok(Err("Clé publique SSH invalide\n"));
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
            return Ok(Err(message));
        }
    }
    if let Err(message) = save_secret(
        fields,
        "webhook_secret",
        "webhook_secret_clear",
        "ansible_repo_webhook_secret",
        &mut values,
    ) {
        return Ok(Err(message));
    }
    Ok(Ok((values, None)))
}

pub(super) fn workdir(configured: &str) -> PathBuf {
    env::var_os("ANSIBLE_WORKDIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(if configured.trim().is_empty() {
                DEFAULT_WORKDIR
            } else {
                configured
            })
        })
}

fn with_default(db: &Connection, key: &str, default: &str) -> rusqlite::Result<String> {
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

fn save_vault(password: &[u8]) -> io::Result<()> {
    let directory = vault_dir();
    match fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(&directory)?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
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
