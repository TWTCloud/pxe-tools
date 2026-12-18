// SPDX-License-Identifier: LGPL-3.0-only

use super::{enqueue, invalid, repository_configured, valid_password, valid_profile_name, ROUTE};
use crate::{
    connect, deployment_model, preseed,
    web::{admin::escape, plain, setup::redirect, winpe::Editions, ErrorBox, Reply},
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

struct Model {
    name: String,
    system: String,
    version: String,
    login: String,
    hash: String,
    email: String,
}

impl Model {
    fn find(db: &Connection, id: i64) -> Result<Option<Self>, ErrorBox> {
        Ok(db
            .query_row(
                "SELECT name,distro,COALESCE(version_full,''),admin_user_login,
                    COALESCE(admin_user_pwhash,''),advanced_config_json
             FROM presets WHERE id=?1 AND variant=?2",
                params![id, deployment_model::VARIANT],
                |row| {
                    let advanced = row
                        .get::<_, Option<String>>(5)?
                        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                        .unwrap_or_default();
                    Ok(Self {
                        name: row.get(0)?,
                        system: row.get(1)?,
                        version: row.get(2)?,
                        login: row.get(3)?,
                        hash: row.get(4)?,
                        email: advanced["deployment"]["proxmox_email"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                    })
                },
            )
            .optional()?)
    }
}

fn editions(root: &Path) -> Editions {
    Editions::load(root).unwrap_or(Editions::Invalid)
}

pub(super) fn form(
    db: &Connection,
    id: Option<i64>,
    system: &str,
    root: &Path,
) -> Result<String, ErrorBox> {
    let system = deployment_model::system(system).ok_or("Système de déploiement invalide")?;
    let model = id.map(|id| Model::find(db, id)).transpose()?.flatten();
    let mut html = format!(
        r#"<form class="panel panel--form form-stack" method="post" action="{ROUTE}{}">
<input type="hidden" name="system" value="{system}">
<div class="field"><label for="preset-name">Nom du modèle</label><input id="preset-name" name="name" maxlength="100" required value=""#,
        id.map_or_else(String::new, |id| format!("/{id}"))
    );
    if let Some(model) = &model {
        escape(&mut html, &model.name);
    }
    html.push_str(r#""></div>"#);
    let version = model
        .as_ref()
        .map(|model| model.version.as_str())
        .unwrap_or_default();
    if system == "windows" {
        let editions = editions(root);
        if version.is_empty() && !editions.is_imported() {
            return Ok(r#"<section class="panel"><p>Importez une ISO Windows x64 ou une archive WinPE pour créer un modèle Windows.</p>
<a class="button" href="/settings/images/media?kind=windows-iso">Ouvrir les images Windows</a></section>"#.into());
        }
        html.push_str(r#"<div class="field"><label for="preset-version">Édition Windows</label><select id="preset-version" name="version" required><option value="">Choisir une édition</option>"#);
        editions.write_options(&mut html, version, false)?;
        html.push_str(r#"</select><small>Le modèle fixe l’édition. Avec une édition importée d’une ISO, le disque et le mode interactif ou automatique se choisissent sur la fiche de la machine, ainsi que le compte local en mode automatique. Avec une archive WinPE, le média préparé définit l’installation.</small></div>"#);
    } else {
        html.push_str(r#"<div class="field"><label for="preset-version">Version du système</label><input id="preset-version" name="version" maxlength="24" placeholder="Toutes les versions compatibles" value=""#);
        escape(&mut html, version);
        html.push_str(r#""><small>Vous pourrez choisir le média prêt sur la fiche de la cible.</small></div>"#);
        if system == "proxmox" {
            html.push_str(r#"<div class="field"><label for="preset-email">Adresse e-mail Proxmox VE</label><input id="preset-email" name="email" type="email" maxlength="254" required value=""#);
            escape(
                &mut html,
                model
                    .as_ref()
                    .map(|model| model.email.as_str())
                    .unwrap_or_default(),
            );
            html.push_str(r#""><small>Proxmox VE utilise le compte root. Le nom DNS complet se renseigne pour chaque cible.</small></div>"#);
        } else {
            html.push_str(r#"<div class="field"><label for="preset-login">Compte administrateur installé</label><input id="preset-login" name="login" maxlength="32" required value=""#);
            escape(
                &mut html,
                model
                    .as_ref()
                    .map(|model| model.login.as_str())
                    .unwrap_or_default(),
            );
            html.push_str(r#""></div>"#);
        }
        let required = if id.is_none() { " required" } else { "" };
        html.push_str(&format!(
            r#"<div class="field"><label for="preset-password">Mot de passe du compte installé</label><input id="preset-password" name="password" type="password" minlength="12" maxlength="128" autocomplete="new-password"{required}></div>
<div class="field"><label for="preset-confirm">Confirmation du mot de passe</label><input id="preset-confirm" name="confirm" type="password" maxlength="128" autocomplete="new-password"{required}></div>"#
        ));
        if id.is_some() {
            html.push_str("<p>Laissez le mot de passe vide pour conserver celui du modèle.</p>");
        }
    }
    html.push_str(r#"<div class="form-actions"><button>Enregistrer le modèle</button><a class="button button--quiet" href="/presets">Annuler</a></div></form>"#);
    Ok(html)
}

pub(super) fn save(
    path: &Path,
    id: Option<i64>,
    fields: &HashMap<std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>>,
    root: &Path,
) -> Result<Reply, ErrorBox> {
    let field = |name| fields.get(name).map(|v| v.as_ref()).unwrap_or_default();
    if fields.keys().any(|key| {
        !matches!(
            key.as_ref(),
            "system" | "name" | "version" | "login" | "password" | "confirm" | "email"
        )
    }) {
        return Ok(invalid());
    }
    let name = field("name").trim();
    let system = field("system");
    let version = field("version").trim();
    let password = field("password");
    if !valid_profile_name(name)
        || deployment_model::system(system).is_none()
        || system == "debian"
        || password != field("confirm")
        || (!password.is_empty() && !valid_password(password))
        || (system == "windows"
            && (!password.is_empty() || !field("login").is_empty() || !field("email").is_empty()))
    {
        return Ok(invalid());
    }

    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = id.map(|id| Model::find(&tx, id)).transpose()?.flatten();
    if id.is_some() && current.as_ref().is_none_or(|model| model.system != system) {
        return Ok(super::not_found());
    }
    let login = if system == "proxmox" {
        "root"
    } else {
        field("login").trim()
    };
    let hash = if password.is_empty() {
        current
            .as_ref()
            .map(|model| model.hash.clone())
            .unwrap_or_default()
    } else {
        preseed::hash_installation_password(password)?
    };
    let advanced = if system == "proxmox" {
        json!({"deployment":{"proxmox_email":field("email").trim()}})
    } else {
        Value::Null
    };
    if !deployment_model::valid(system, login, &hash, version, &advanced)
        || (system == "windows"
            && !current
                .as_ref()
                .is_some_and(|model| model.version == version)
            && !editions(root).contains(version))
    {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Vérifiez le système, sa version et les paramètres du modèle.\n",
        ));
    }
    let collision: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM presets WHERE name=?1 AND id IS NOT ?2)",
        params![name, id],
        |row| row.get(0),
    )?;
    if collision {
        return Ok(plain(
            StatusCode::CONFLICT,
            "Ce nom de modèle est déjà utilisé\n",
        ));
    }
    let advanced = (!advanced.is_null()).then(|| advanced.to_string());
    let id = if let Some(id) = id {
        tx.execute(
            "UPDATE presets SET name=?2,version_full=NULLIF(?3,''),admin_user_login=?4,
                    admin_user_pwhash=NULLIF(?5,''),advanced_config_json=?6,updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            params![id, name, version, login, hash, advanced],
        )?;
        if let Some(old) = current.filter(|old| old.name != name) {
            if repository_configured(&tx)? {
                super::enqueue_removal(&tx, &old.name)?;
            }
        }
        id
    } else {
        tx.execute(
            "INSERT INTO presets(name,distro,variant,version_full,admin_user_login,admin_user_pwhash,advanced_config_json)
             VALUES(?1,?2,?3,NULLIF(?4,''),?5,NULLIF(?6,''),?7)",
            params![name, system, deployment_model::VARIANT, version, login, hash, advanced],
        )?;
        tx.last_insert_rowid()
    };
    if repository_configured(&tx)? {
        enqueue(
            &tx,
            &format!("preset:push_github:{id}"),
            "Synchronisation du modèle demandée",
        )?;
    }
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("{ROUTE}/{id}")))
}
