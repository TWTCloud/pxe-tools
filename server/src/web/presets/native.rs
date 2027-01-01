// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    forbidden, invalid, name_taken, repository_configured, unknown_model, valid_password, valid_profile_name, Outcome,
    ROUTE,
};
use crate::{
    catalog::proxmox::Product,
    connect, deployment_model,
    linux_install::{valid_email, Regional},
    preseed,
    web::{
        admin::escape,
        devices::{
            linux::{regional_fields, SSH_KEYS_HINT},
            Draft, Refusal,
        },
        preset_ansible::{self, Choices},
        setup::redirect,
        ui::{page, ConsoleSection},
        winpe::Editions,
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{fmt::Write, path::Path};

struct Model {
    name: String,
    system: String,
    version: String,
    login: String,
    hash: String,
    email: String,
    regional: Regional,
    keys: String,
    role: String,
    vars: String,
}

impl Model {
    fn find(db: &Connection, id: i64) -> Result<Option<Self>, ErrorBox> {
        Ok(db
            .query_row(
                "SELECT name,distro,COALESCE(version_full,''),admin_user_login,
                    COALESCE(admin_user_pwhash,''),advanced_config_json,
                    COALESCE(ansible_role,''),COALESCE(ansible_extra_vars,''),COALESCE(admin_user_pubkeys,'')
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
                        regional: Regional::saved(&advanced),
                        role: row.get(6)?,
                        vars: row.get(7)?,
                        keys: row.get(8)?,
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
    draft: &Draft,
    ansible: bool,
) -> Result<String, ErrorBox> {
    let system = deployment_model::system(system).ok_or("Système de déploiement invalide")?;
    let model = id.map(|id| Model::find(db, id)).transpose()?.flatten();
    let saved = |field: fn(&Model) -> &str| model.as_ref().map(field).unwrap_or_default();
    let mut html = format!(
        r#"<form class="panel panel--form form-stack" method="post" action="{ROUTE}{}">
<input type="hidden" name="system" value="{system}">
<div class="field"><label for="preset-name">Nom du modèle</label><input id="preset-name" name="name" maxlength="100" required{} value=""#,
        id.map_or_else(String::new, |id| format!("/{id}")),
        draft.attributes("name", "")
    );
    escape(&mut html, draft.value("name", saved(|model| &model.name)));
    html.push_str(r#"">"#);
    draft.problem(&mut html, "name");
    html.push_str("</div>");
    let version = saved(|model| &model.version);
    if system == "windows" {
        let editions = editions(root);
        if version.is_empty() && !editions.is_imported() {
            return Ok(r#"<section class="panel"><p>Importez une ISO Windows x64 ou une archive WinPE pour créer un modèle Windows.</p>
<a class="button" href="/settings/images/media?kind=windows-iso">Ouvrir les images Windows</a></section>"#.into());
        }
        write!(
            html,
            r#"<div class="field"><label for="preset-version">Édition Windows</label><select id="preset-version" name="version" required{}><option value="">Choisir une édition</option>"#,
            draft.attributes("version", "")
        )?;
        editions.write_options(&mut html, draft.value("version", version), false)?;
        html.push_str("</select>");
        draft.problem(&mut html, "version");
        html.push_str(r#"<small>Le modèle fixe l’édition. Avec une édition importée d’une ISO, le disque et le mode interactif ou automatique se choisissent sur la fiche de la machine, ainsi que le compte local en mode automatique. Avec une archive WinPE, le média préparé définit l’installation.</small></div>"#);
        let role = saved(|model| &model.role);
        if ansible {
            preset_ansible::model(
                db,
                &mut html,
                draft.value("ansible_role", role),
                draft.value("ansible_extra_vars", saved(|model| &model.vars)),
            )?;
            draft.problem(&mut html, "ansible_role");
            html.push_str(r#"<p>Un playbook s’applique à une édition Windows Server en configuration automatique : au premier démarrage, Windows ouvre SSH au seul serveur TWT Deploy.</p>"#);
        } else if !role.is_empty() {
            html.push_str("<p>Playbook Ansible associé <strong>");
            escape(&mut html, role);
            html.push_str("</strong></p>");
        }
    } else {
        write!(
            html,
            r#"<div class="field"><label for="preset-version">Version du système</label><input id="preset-version" name="version" maxlength="24" placeholder="Toutes les versions compatibles"{} value=""#,
            draft.attributes("version", "")
        )?;
        escape(&mut html, draft.value("version", version));
        html.push_str(r#"">"#);
        draft.problem(&mut html, "version");
        html.push_str(r#"<small>Vous pourrez choisir le média prêt sur la fiche de la cible.</small></div>"#);
        if Product::from_family(system).is_some() {
            write!(
                html,
                r#"<div class="field"><label for="preset-email">Adresse e-mail Proxmox</label><input id="preset-email" name="email" type="email" maxlength="254" required{} value=""#,
                draft.attributes("email", "")
            )?;
            escape(&mut html, draft.value("email", saved(|model| &model.email)));
            html.push_str(r#"">"#);
            draft.problem(&mut html, "email");
            html.push_str(r#"<small>Proxmox utilise le compte root. Le nom DNS complet se renseigne pour chaque cible.</small></div>"#);
        } else {
            write!(
                html,
                r#"<div class="field"><label for="preset-login">Compte administrateur installé</label><input id="preset-login" name="login" maxlength="32" required autocapitalize="none" spellcheck="false"{} value=""#,
                draft.attributes("login", "")
            )?;
            escape(&mut html, draft.value("login", saved(|model| &model.login)));
            html.push_str(r#"">"#);
            draft.problem(&mut html, "login");
            html.push_str("</div>");
        }
        if deployment_model::kickstart(system) {
            let regional = model.as_ref().map_or_else(Regional::proposed, |model| model.regional.clone());
            regional_fields(&mut html, draft, &regional)?;
            write!(
                html,
                r#"<div class="field"><label for="preset-pubkeys">Clés SSH publiques</label>
<textarea id="preset-pubkeys" name="admin_user_pubkeys" rows="3" maxlength="8192" spellcheck="false"{}>"#,
                draft.attributes("admin_user_pubkeys", "")
            )?;
            escape(
                &mut html,
                draft.value("admin_user_pubkeys", saved(|model| &model.keys)),
            );
            html.push_str("</textarea>");
            draft.problem(&mut html, "admin_user_pubkeys");
            html.push_str("<small>Une clé par ligne.</small></div>");
            if ansible {
                preset_ansible::model(
                    db,
                    &mut html,
                    draft.value("ansible_role", saved(|model| &model.role)),
                    draft.value("ansible_extra_vars", saved(|model| &model.vars)),
                )?;
                draft.problem(&mut html, "ansible_role");
            }
        }
        let required = if id.is_none() { " required" } else { "" };
        write!(
            html,
            r#"<div class="field"><label for="preset-password">Mot de passe du compte installé</label><input id="preset-password" name="password" type="password" minlength="12" maxlength="128" autocomplete="new-password"{required}{}>"#,
            draft.attributes("password", "preset-password-help")
        )?;
        html.push_str(r#"<small id="preset-password-help">Au moins 12 caractères.</small>"#);
        draft.problem(&mut html, "password");
        write!(
            html,
            r#"</div>
<div class="field"><label for="preset-confirm">Confirmation du mot de passe</label><input id="preset-confirm" name="confirm" type="password" maxlength="128" autocomplete="new-password"{required}{}>"#,
            draft.attributes("confirm", "")
        )?;
        draft.problem(&mut html, "confirm");
        html.push_str("</div>");
        if id.is_some() {
            html.push_str("<p>Laissez le mot de passe vide pour conserver celui du modèle.</p>");
        }
    }
    html.push_str(r#"<div class="form-actions"><button>Enregistrer le modèle</button><a class="button button--quiet" href="/presets">Annuler</a></div></form>"#);
    Ok(html)
}

// A refused model comes back in its form. The passwords are never shown again.
fn refused(
    db: &Connection,
    id: Option<i64>,
    system: &str,
    root: &Path,
    draft: &Draft,
    ansible: bool,
) -> Result<Reply, ErrorBox> {
    let mut html = match id {
        Some(id) => format!(r#"<nav class="page-links"><a href="{ROUTE}/{id}">Retour au modèle</a></nav>"#),
        None => r#"<nav class="page-links"><a href="/presets/new">Choisir un autre système</a></nav>"#.into(),
    };
    draft.unsaved_notice(&mut html);
    html.push_str(&form(db, id, system, root, draft, ansible)?);
    let title = match id {
        Some(_) => "Modèle d’installation".to_owned(),
        None => format!("Nouveau modèle · {}", deployment_model::label(system)),
    };
    let mut reply = page(ConsoleSection::Presets, &title, &html);
    *reply.status_mut() = draft.status();
    Ok(reply)
}

const ACCOUNT_RULE: &str = "Ce nom de compte ne convient pas. Utilisez des minuscules, des chiffres, des tirets ou des tirets bas, sans nom réservé comme root.";

/// Les champs d’un modèle des familles autres que Debian. `role` et `extra` absents : rien ne change.
pub(in crate::web) struct Native<'a> {
    pub(in crate::web) system: &'a str,
    pub(in crate::web) name: &'a str,
    pub(in crate::web) version: &'a str,
    pub(in crate::web) login: &'a str,
    /// Vide : le mot de passe enregistré reste.
    pub(in crate::web) password: &'a str,
    pub(in crate::web) confirm: &'a str,
    pub(in crate::web) email: &'a str,
    pub(in crate::web) role: Option<&'a str>,
    pub(in crate::web) extra: Option<&'a str>,
    pub(in crate::web) keys: Option<&'a str>,
    /// Absent : les réglages enregistrés restent.
    pub(in crate::web) regional: Option<Regional>,
}

pub(super) fn save(
    db: &Connection,
    path: &Path,
    id: Option<i64>,
    form: &[u8],
    root: &Path,
    ansible: bool,
) -> Result<Reply, ErrorBox> {
    let Some(fields) = super::fields(form) else {
        return Ok(invalid());
    };
    let field = |name| fields.get(name).map(|v| v.as_ref()).unwrap_or_default();
    let system = field("system");
    if fields.keys().any(|key| {
        !matches!(
            key.as_ref(),
            "system" | "name" | "version" | "login" | "password" | "confirm" | "email"
        ) && !((system == "windows" || deployment_model::kickstart(system))
            && matches!(key.as_ref(), "ansible_role" | "ansible_extra_vars"))
            && !(deployment_model::kickstart(system)
                && matches!(
                    key.as_ref(),
                    "locale" | "keymap" | "zone" | "admin_user_pubkeys"
                ))
    }) || deployment_model::system(system).is_none()
        || system == "debian"
        || (system == "windows"
            && (!field("password").is_empty() || !field("login").is_empty() || !field("email").is_empty()))
    {
        return Ok(invalid());
    }
    let input = Native {
        system,
        name: field("name"),
        version: field("version"),
        login: field("login"),
        password: field("password"),
        confirm: field("confirm"),
        email: field("email"),
        role: fields.get("ansible_role").map(|value| value.as_ref()),
        extra: fields.get("ansible_extra_vars").map(|value| value.as_ref()),
        keys: fields.get("admin_user_pubkeys").map(|value| value.as_ref()),
        regional: Some(Regional {
            locale: field("locale").into(),
            keymap: field("keymap").into(),
            zone: field("zone").trim().into(),
        }),
    };
    match store(path, id, &input, root, ansible)? {
        Ok(id) => Ok(redirect(StatusCode::SEE_OTHER, format!("{ROUTE}/{id}"))),
        Err(refusal) if refusal.status == StatusCode::FORBIDDEN => {
            Ok(super::plain_refusal(refusal))
        }
        Err(refusal) if refusal.status == StatusCode::NOT_FOUND => Ok(super::not_found()),
        Err(refusal) => refused(db, id, system, root, &Draft::new(form, refusal), ansible),
    }
}

/// Crée ou modifie un modèle non Debian ; la demande de publication Git suit dans la même transaction.
pub(in crate::web) fn store(
    path: &Path,
    id: Option<i64>,
    input: &Native<'_>,
    root: &Path,
    ansible: bool,
) -> Outcome<i64> {
    let system = input.system;
    if deployment_model::system(system).is_none() || system == "debian" {
        return Ok(Err(Refusal::invalid("family", "Choisissez une famille de la liste.")));
    }
    if system == "windows" && [input.login, input.password, input.email].iter().any(|value| !value.is_empty()) {
        return Ok(Err(Refusal::invalid("", "Un modèle Windows ne porte ni compte ni mot de passe.")));
    }
    let role = input.role.map(str::trim);
    let extra = input.extra.map(str::trim);
    if (role.is_some() || extra.is_some()) && !ansible {
        return Ok(Err(forbidden("La configuration Ansible requiert le droit d’exécuter Ansible")));
    }
    let kickstart = deployment_model::kickstart(system);
    if system != "windows" && !kickstart && (role.is_some() || extra.is_some()) {
        return Ok(Err(Refusal::invalid(
            "ansible_role",
            "Cet installateur ne reçoit pas de playbook Ansible.",
        )));
    }
    if input
        .keys
        .is_some_and(|keys| !kickstart || !super::valid_model_field("admin_user_pubkeys", keys))
    {
        return Ok(Err(Refusal::invalid("admin_user_pubkeys", SSH_KEYS_HINT)));
    }
    let keys = input
        .keys
        .map(|keys| preseed::public_keys(keys).collect::<Vec<_>>().join("\n"));
    let name = input.name.trim();
    let version = input.version.trim();
    let password = input.password;
    if !valid_profile_name(name) {
        return Ok(Err(Refusal::invalid("name", "Indiquez un nom de modèle de 100 caractères au plus.")));
    }
    if !password.is_empty() && !valid_password(password) {
        return Ok(Err(Refusal::invalid("password", "Le mot de passe doit compter entre 12 et 128 caractères.")));
    }
    if password != input.confirm {
        return Ok(Err(Refusal::invalid("confirm", "Les deux mots de passe sont différents.")));
    }
    if let Some((field, message)) = input.regional.as_ref().and_then(Regional::refusal) {
        return Ok(Err(Refusal::invalid(field, message)));
    }

    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = id.map(|id| Model::find(&tx, id)).transpose()?.flatten();
    if id.is_some() && current.as_ref().is_none_or(|model| model.system != system) {
        return Ok(Err(unknown_model()));
    }
    let proxmox = Product::from_family(system).is_some();
    let login = if proxmox { "root" } else { input.login.trim() };
    let hash = if password.is_empty() {
        current
            .as_ref()
            .map(|model| model.hash.clone())
            .unwrap_or_default()
    } else {
        preseed::hash_installation_password(password)?
    };
    let email = input.email.trim();
    let regional = input
        .regional
        .clone()
        .or_else(|| current.as_ref().map(|model| model.regional.clone()))
        .unwrap_or_default();
    let advanced = if proxmox {
        json!({"deployment":{"proxmox_email":email}})
    } else {
        regional.advanced()
    };
    if system == "windows" {
        if !deployment_model::valid(system, login, &hash, version, &advanced)
            || !current.as_ref().is_some_and(|model| model.version == version)
                && !editions(root).contains(version)
        {
            return Ok(Err(Refusal::invalid("version", "Choisissez une édition Windows de la liste.")));
        }
        if role.is_some_and(|role| !role.is_empty()) && !editions(root).server(version) {
            return Ok(Err(Refusal::invalid("ansible_role", "Un playbook Ansible ne s’applique qu’à une édition Windows Server.")));
        }
    } else if !deployment_model::valid(system, login, &hash, version, &advanced) {
        let refusal = if !deployment_model::valid(system, login, &hash, "", &advanced) {
            if proxmox && !valid_email(email) {
                Refusal::invalid("email", "Indiquez une adresse e-mail valide, par exemple admin@example.test.")
            } else if !proxmox && !preseed::technical_account(login) {
                Refusal::invalid("login", ACCOUNT_RULE)
            } else {
                Refusal::invalid("password", "Indiquez le mot de passe du compte installé, de 12 à 128 caractères.")
            }
        } else {
            Refusal::invalid("version", "Indiquez des chiffres séparés par des points ou des tirets, par exemple 24.04, ou laissez le champ vide.")
        };
        return Ok(Err(refusal));
    }
    let previous = |field: fn(&Model) -> &str| {
        current
            .as_ref()
            .map(field)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    if let Some(role) = role.filter(|role| *role != previous(|model| &model.role)) {
        if !Choices::read(&tx)?.allows(role) {
            return Ok(Err(Refusal::invalid(
                "ansible_role",
                "Ce playbook ne figure pas dans le profil validé.",
            )));
        }
    }
    if extra.is_some_and(|extra| {
        extra != previous(|model| &model.vars) && preset_ansible::extra_json(extra).is_none()
    }) {
        return Ok(Err(Refusal::invalid(
            "ansible_role",
            "Les variables Ansible doivent former un objet JSON.",
        )));
    }
    let collision: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM presets WHERE name=?1 AND id IS NOT ?2)",
        params![name, id],
        |row| row.get(0),
    )?;
    if collision {
        return Ok(Err(name_taken()));
    }
    let advanced = (!advanced.is_null()).then(|| advanced.to_string());
    let extra_vars = extra.and_then(preset_ansible::extra_json).map(Option::unwrap_or_default);
    let id = if let Some(id) = id {
        tx.execute(
            "UPDATE presets SET name=?2,version_full=NULLIF(?3,''),admin_user_login=?4,
                    admin_user_pwhash=NULLIF(?5,''),advanced_config_json=?6,
                    ansible_role=CASE WHEN ?7 IS NULL THEN ansible_role ELSE NULLIF(?7,'') END,
                    ansible_extra_vars=CASE WHEN ?8 IS NULL THEN ansible_extra_vars ELSE NULLIF(?8,'') END,
                    admin_user_pubkeys=CASE WHEN ?9 IS NULL THEN admin_user_pubkeys ELSE NULLIF(?9,'') END,
                    updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            params![id, name, version, login, hash, advanced, role, extra_vars, keys],
        )?;
        if let Some(old) = current.filter(|old| old.name != name) {
            if repository_configured(&tx)? {
                super::enqueue_removal(&tx, &old.name)?;
            }
        }
        id
    } else {
        tx.execute(
            "INSERT INTO presets(name,distro,variant,version_full,admin_user_login,admin_user_pwhash,advanced_config_json,
                                 ansible_role,ansible_extra_vars,admin_user_pubkeys)
             VALUES(?1,?2,?3,NULLIF(?4,''),?5,NULLIF(?6,''),?7,NULLIF(?8,''),NULLIF(?9,''),NULLIF(?10,''))",
            params![name, system, deployment_model::VARIANT, version, login, hash, advanced, role, extra_vars, keys],
        )?;
        tx.last_insert_rowid()
    };
    if repository_configured(&tx)? {
        super::push_job(&tx, id)?;
    }
    tx.commit()?;
    Ok(Ok(id))
}
