// SPDX-License-Identifier: LGPL-3.0-only

mod debian_fields;
mod native;
mod options;

pub(super) use debian_fields::accepted as valid_model_field;
pub(super) use options::{
    config_key, option as select_option, parsed_setting, within_limits, Control, GROUPS,
};

use super::{
    access::{Account, Permission},
    admin::escape,
    devices::{Draft, Refusal},
    preset_ansible::{self, Choices},
    bytes, plain,
    setup::redirect,
    ui::{page, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{connect, deployment_model, preseed};
use hyper::{Method, Response, StatusCode};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{fmt::Write, path::Path};

pub(super) const ROUTE: &str = "/presets";
pub(super) const GUIDED: &str = "distro='debian' AND variant='debian' AND network_mode IN ('dhcp','static')
     AND partition_mode='default'
     AND COALESCE(pre_wipe_mode,'aucun') IN ('aucun','none') AND COALESCE(pre_wipe_mode_json,'')=''
     AND CASE WHEN COALESCE(advanced_config_json,'') IN ('','{}','[]') THEN 1
         WHEN json_valid(advanced_config_json) THEN json_type(advanced_config_json)='object'
           AND NOT EXISTS (
             SELECT 1 FROM json_each(advanced_config_json) section
             WHERE section.type<>'object' OR section.key NOT IN ('localization','timezone','mirror','packages','apt','bootloader','finish')
               OR EXISTS (
                 SELECT 1 FROM json_each(CASE WHEN section.type='object' THEN section.value ELSE '{}' END) option
                 WHERE NOT (
                   (section.key='localization' AND (
                     (option.key IN ('locale','language','country','keymap','keymap_toggle') AND option.type='text')
                     OR (option.key='supported_locales' AND option.type='array')
                     OR (option.key='console_ask_detect' AND option.type IN ('true','false'))
                   ))
                   OR (section.key='timezone' AND (
                     (option.key IN ('zone','ntp_server') AND option.type='text')
                     OR (option.key IN ('utc','ntp') AND option.type IN ('true','false'))
                   ))
                   OR (section.key='mirror' AND option.key IN ('country','hostname','directory','proxy') AND option.type='text')
                   OR (section.key='packages' AND (
                     (option.key IN ('pkgsel_include','tasksel') AND option.type='array')
                     OR (option.key IN ('upgrade','update_policy') AND option.type='text')
                     OR (option.key IN ('install_recommends','popcon') AND option.type IN ('true','false'))
                   ))
                   OR (section.key='apt' AND (
                     (option.key IN ('non_free_firmware','contrib','non_free','hw_detect_load_firmware','disable_services') AND option.type IN ('true','false'))
                     OR (option.key='services_select' AND option.type='array')
                     OR (option.key='security_host' AND option.type='text')
                   ))
                   OR (section.key='bootloader' AND ((option.key IN ('only_debian','with_other_os') AND option.type IN ('true','false')) OR (option.key='bootdev' AND option.type='text')))
                   OR (section.key='finish' AND ((option.key='eject_cdrom' AND option.type IN ('true','false')) OR (option.key='reboot' AND option.type='text')))
                 )
               )
           )
         ELSE 0 END";

#[derive(Clone, Copy)]
pub(super) enum Route {
    New,
    NewFor(&'static str),
    Import,
    Detail(i64),
    Snapshot(i64),
    Push(i64),
    ResolveGit(i64),
    Duplicate(i64),
    Options(i64),
}

impl Route {
    pub(super) fn for_path(path: &str) -> Option<Self> {
        let suffix = path.strip_prefix("/presets/")?;
        if suffix == "new" {
            return Some(Self::New);
        }
        if let Some(system) = suffix.strip_prefix("new/").and_then(deployment_model::system) {
            return Some(Self::NewFor(system));
        }
        if suffix == "import" {
            return Some(Self::Import);
        }
        let parse = |part: &str| part.parse::<i64>().ok().filter(|id| *id > 0);
        if let Some(id) = suffix.strip_suffix(".json") {
            return parse(id).map(Self::Snapshot);
        }
        if let Some(id) = suffix.strip_suffix("/push-github") {
            return parse(id).map(Self::Push);
        }
        if let Some(id) = suffix.strip_suffix("/resolve-git") {
            return parse(id).map(Self::ResolveGit);
        }
        if let Some(id) = suffix.strip_suffix("/duplicate") {
            return parse(id).map(Self::Duplicate);
        }
        if let Some(id) = suffix.strip_suffix("/options") {
            return parse(id).map(Self::Options);
        }
        parse(suffix).map(Self::Detail)
    }

    pub(super) fn allows(self, method: &Method) -> bool {
        match (self, method) {
            (Self::Push(_) | Self::ResolveGit(_), &Method::POST) => true,
            (Self::Import, &Method::POST) => true,
            (Self::Duplicate(_) | Self::Options(_), &Method::POST) => true,
            (Self::Push(_) | Self::ResolveGit(_), _) => false,
            (_, &Method::GET | &Method::HEAD) => true,
            (Self::Detail(_), &Method::PUT | &Method::POST | &Method::DELETE) => true,
            _ => false,
        }
    }
    pub(super) fn form_limit(self) -> usize {
        if matches!(self, Self::Import) {
            3 * crate::preset_import::LIMIT + 32
        } else if matches!(self, Self::Options(_)) {
            320 * 1024
        } else {
            16384
        }
    }
}

pub(super) fn item(
    route: Route,
    method: &Method,
    db: &Connection,
    path: &Path,
    form: Option<&[u8]>,
    account: &Account,
    winpe_root: &Path,
) -> Result<Reply, ErrorBox> {
    let manage_ansible = account.allows(Permission::Ansible);
    let id = match route {
        Route::New => {
            let content = system_choices()?;
            return Ok(page(ConsoleSection::Presets, "Nouveau modèle", &content));
        }
        Route::NewFor(system) => {
            let mut content = String::from(r#"<nav class="page-links"><a href="/presets/new">Choisir un autre système</a></nav>"#);
            if system == "debian" {
                content.push_str(&create_form("", "", "trixie")?);
            } else {
                content.push_str(&native::form(db, None, system, winpe_root, &Draft::default(), manage_ansible)?);
            }
            return Ok(page(ConsoleSection::Presets, &format!("Nouveau modèle · {}", deployment_model::label(system)), &content));
        }
        Route::Import => {
            return match form {
                Some(body) => import(path, body, manage_ansible),
                None => Ok(import_form(None)),
            }
        }
        Route::Duplicate(id) => return duplicate(db, path, id, form),
        Route::Options(id) => return options::serve(db, path, id, form, account.allows(Permission::DevicesRead)),
        Route::Detail(id) | Route::Snapshot(id) | Route::Push(id) | Route::ResolveGit(id) => id,
    };
    if matches!(route, Route::Snapshot(_)) {
        let snapshot = crate::migrations::snapshot_for_preset(db, id)?;
        let (code, data) = if let Some(mut payload) = snapshot {
            let raw: (Option<String>, Option<String>) = db.query_row(
                "SELECT description,advanced_config_json FROM presets WHERE id=?1", [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            payload["description"] = json!(raw.0);
            payload["advanced_config_json"] = json!(raw.1);
            for key in ["partition_custom_json", "pre_wipe_mode"] {
                if let Some(decoded) = payload[key]
                    .as_str()
                    .filter(|raw| key != "pre_wipe_mode" || raw.trim_start().starts_with('{'))
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                    .filter(crate::pxe::is_php_array)
                {
                    payload[key] = decoded;
                }
            }
            (StatusCode::OK, payload)
        } else {
            (StatusCode::NOT_FOUND, json!({"error":"preset not found"}))
        };
        return Ok(Response::builder()
            .status(code)
            .header("Content-Type", "application/json; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(bytes(data.to_string()))?);
    }
    if let Some(form) = form {
        if matches!(route, Route::Detail(_)) && *method == Method::POST {
            if fields(form).is_some_and(|fields| fields.contains_key("system")) {
                return native::save(db, path, Some(id), form, winpe_root, manage_ansible);
            }
        }
        return change(path, id, route, method, form, manage_ansible);
    }
    detail(db, id, account, winpe_root)
}

pub(super) fn serve(
    db: &Connection,
    path: &Path,
    form: Option<&[u8]>,
    number: u32,
    account: &Account,
    winpe_root: &Path,
) -> Result<Reply, ErrorBox> {
    if let Some(form) = form {
        let Some(fields) = fields(form) else { return Ok(invalid()) };
        return match fields.get("system").map(|value| value.as_ref()) {
            Some(system) if system != "debian" => native::save(db, path, None, form, winpe_root, account.allows(Permission::Ansible)),
            _ => create(path, form),
        };
    }
    let mut statement = db.prepare(&format!(
        "SELECT id,name,distro,COALESCE(version_full,''),COALESCE(codename,''),variant,({GUIDED})
         FROM presets ORDER BY name,id LIMIT 51 OFFSET ?",
    ))?;
    let mut presets = statement.query([u64::from(number - 1) * 50])?;
    let edit = account.allows(Permission::PresetsEdit);
    let mut content = String::new();
    if edit {
        content.push_str(r#"<div class="form-actions"><a class="button" href="/presets/new">Nouveau modèle</a>
<a class="button button--quiet" href="/presets/import">Importer un modèle JSON</a>"#);
        if account.allows(Permission::Ansible) {
            content.push_str(r#"<a class="button button--quiet" href="/settings/ansible">Dépôt Git et Ansible</a>"#);
        }
        if repository_configured(db)? {
            content.push_str(r#"<form method="post" action="/presets/pull-github"><button class="button--quiet">Synchroniser depuis Git</button></form>"#);
        }
        content.push_str("</div>");
    }
    content.push_str(r#"<div class="table-region" role="region" aria-label="Modèles d’installation" tabindex="0">
<table><thead><tr><th scope="col">Modèle</th><th scope="col">Système</th><th scope="col">Déploiement</th>"#);
    if edit {
        content.push_str(r#"<th scope="col">Actions</th>"#);
    }
    content.push_str("</tr></thead><tbody>");
    let mut any = false;
    for _ in 0..50 {
        let Some(row) = presets.next()? else { break };
        any = true;
        let id: i64 = row.get(0)?;
        content.push_str("<tr><td>");
        if edit {
            write!(content, "<a href=\"{ROUTE}/{id}\">")?;
        }
        escape(&mut content, &row.get::<_, String>(1)?);
        if edit {
            content.push_str("</a>");
        }
        content.push_str("</td><td>");
        let system: String = row.get(2)?;
        escape(&mut content, deployment_model::label(&system));
        let precise: String = row.get(3)?;
        let series: String = row.get(4)?;
        let version = if precise.is_empty() { &series } else { &precise };
        if !version.is_empty() {
            content.push_str(" · ");
            escape(&mut content, version);
        }
        let variant: String = row.get(5)?;
        let guided: bool = row.get(6)?;
        let method = match (system.as_str(), variant.as_str(), guided) {
            ("windows", deployment_model::VARIANT, _) => "WinPE",
            (_, deployment_model::VARIANT, _) => "Automatique",
            ("debian", "debian", true) => "Debian guidé",
            ("debian", "debian", false) => "Debian avancé",
            _ => "Modèle historique",
        };
        write!(content, "</td><td>{method}</td>")?;
        if edit {
            write!(content, r##"<td><a class="button button--quiet" href="{ROUTE}/{id}#suppression-modele">Supprimer…</a></td>"##)?;
        }
        content.push_str("</tr>");
    }
    if !any {
        write!(content, r#"<tr><td colspan="{}" class="table-empty">Aucun modèle d’installation enregistré.</td></tr>"#, if edit { 4 } else { 3 })?;
    }
    content.push_str("</tbody></table></div><nav aria-label=\"Pagination\">");
    if number > 1 {
        write!(
            content,
            "<a href=\"{ROUTE}?page={}\">Précédente</a> ",
            number - 1
        )?;
    }
    if presets.next()?.is_some() && number < u32::MAX {
        write!(
            content,
            "<a href=\"{ROUTE}?page={}\">Suivante</a> ",
            number + 1
        )?;
    }
    content.push_str(r#"<a href="/admin/inventaire">Inventaire</a></nav>"#);
    Ok(page(
        ConsoleSection::Presets,
        "Modèles d’installation",
        &content,
    ))
}

fn system_choices() -> Result<String, ErrorBox> {
    let mut html = String::from(r#"<section class="panel panel--form"><h2>Système d’exploitation</h2><ul class="system-choices">"#);
    for &(system, label) in deployment_model::SYSTEMS {
        write!(html, r#"<li><a href="/presets/new/{system}">{label}</a></li>"#)?;
    }
    html.push_str("</ul></section>");
    Ok(html)
}

fn fields(form: &[u8]) -> Option<std::collections::HashMap<std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>>> {
    let mut fields = std::collections::HashMap::new();
    for (name, value) in form_urlencoded::parse(form) {
        if fields.insert(name, value).is_some() {
            return None;
        }
    }
    Some(fields)
}

fn create_form(name: &str, login: &str, codename: &str) -> Result<String, ErrorBox> {
    let mut html = String::from(r#"<form class="panel panel--form form-stack" method="post" action="/presets">
<input type="hidden" name="system" value="debian">
<label>Nom du modèle <input name="name" maxlength="100" required value=""#);
    escape(&mut html, name);
    html.push_str(r#""></label><label>Série Debian <select name="codename">"#);
    for &(series, label) in debian_fields::SERIES {
        let selected = if series == codename { " selected" } else { "" };
        write!(html, r#"<option value="{series}"{selected}>{label}</option>"#)?;
    }
    html.push_str(r#"</select></label>
<label>Compte administrateur installé <input name="login" maxlength="32" required value=""#);
    escape(&mut html, login);
    html.push_str(r#""></label>
<label>Mot de passe <input type="password" name="password" minlength="12" maxlength="128" autocomplete="new-password" required aria-describedby="preset-password-help"></label>
<small id="preset-password-help">Au moins 12 caractères.</small>
<label>Confirmation du mot de passe <input type="password" name="confirm" minlength="12" maxlength="128" autocomplete="new-password" required></label>
<p>Le modèle utilise initialement DHCP et le LVM guidé. Ces réglages restent modifiables.</p>
<div class="form-actions"><button>Créer le modèle</button><a class="button button--quiet" href="/presets">Annuler</a></div></form>"#);
    Ok(html)
}

fn import_form(problem: Option<&str>) -> Reply {
    let mut html = String::from(r#"<p><a href="/presets">Liste des modèles</a></p>"#);
    if let Some(message) = problem {
        html.push_str("<p role=\"alert\">");
        escape(&mut html, message);
        html.push_str("</p>");
    }
    html.push_str(
        r#"<form method="post" action="/presets/import"><label>Modèle JSON
<textarea name="preset_json_raw" rows="18" cols="65" required></textarea></label>
<p>Un modèle portant le même nom sera mis à jour.</p><button>Importer</button></form>"#,
    );
    let mut reply = page(ConsoleSection::Presets, "Importer un modèle", &html);
    if problem.is_some() {
        *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    reply
}

fn import(path: &Path, body: &[u8], manage_ansible: bool) -> Result<Reply, ErrorBox> {
    let mut form = form_urlencoded::parse(body);
    let payload = match (form.next(), form.next()) {
        (Some((key, value)), None)
            if key == "preset_json_raw" && value.len() <= crate::preset_import::LIMIT =>
        {
            serde_json::from_str::<Value>(&value)
                .ok()
                .filter(Value::is_object)
        }
        _ => None,
    };
    let Some(payload) = payload else {
        return Ok(import_form(Some("Modèle JSON invalide ou trop volumineux")));
    };
    let name = payload["name"].as_str().unwrap_or_default().trim();
    if !valid_profile_name(name) {
        return Ok(import_form(Some("Le nom du modèle est requis")));
    }
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !manage_ansible && ["ansible_role", "ansible_extra_vars"].iter().any(|key| crate::php_truthy(&payload[*key])) {
        return Ok(plain(StatusCode::FORBIDDEN, "Le droit d’exécuter Ansible est requis pour importer un playbook.\n"));
    }
    let choices = Choices::read(&tx)?;
    let id = match crate::preset_import::ingest(&tx, &payload, choices.roles()) {
        Ok((id, _, _)) => id,
        Err(error) if error.is::<rusqlite::Error>() => return Err(error),
        Err(error) => return Ok(import_form(Some(&error.to_string()))),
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

fn detail(db: &Connection, id: i64, account: &Account, winpe_root: &Path) -> Result<Reply, ErrorBox> {
    let row = db
        .query_row(
            "SELECT name,admin_user_login,variant,description,COALESCE(ansible_role,''),COALESCE(ansible_extra_vars,''),distro FROM presets WHERE id=?1",
            [id],
            |row| Ok((
                row.get::<_, String>(0)?, row.get::<_, String>(1)?,
                row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?, row.get::<_, String>(5)?, row.get::<_, String>(6)?,
            )),
        )
        .optional()?;
    let Some((name, login, variant, description, ansible_role, ansible_extra_vars, system)) = row else {
        return Ok(not_found());
    };
    let mut html = format!(
        r#"<nav><a href="{ROUTE}">Liste des modèles</a> · <a href="{ROUTE}/{id}.json">Configuration JSON</a></nav><p>"#
    );
    escape(&mut html, &name);
    html.push_str("</p>");
    let repository = repository_configured(db)?;
    let conflict = if repository { git_conflict(db, id)? } else { None };
    if let Some(conflict_job) = conflict.as_ref().and_then(|(_, job)| *job) {
        write!(html, r#"<section class="notice" role="region" aria-label="Conflit de synchronisation Git">
<p><strong>Le modèle a été modifié dans Git depuis la dernière synchronisation</strong></p>
<p>Choisissez quelle version conserver. Garder la version Git remplace les modifications locales de ce modèle.</p>
<form method="post" action="{ROUTE}/{id}/resolve-git" class="form-actions">
<input type="hidden" name="conflict" value="{conflict_job}">
<button name="choice" value="overwrite" class="button--danger">Écraser la version Git</button>
<button name="choice" value="keep" class="button--quiet">Garder la version Git</button>
</form></section>"#)?;
    }
    super::images::model_media(db, &mut html, id, account.allows(Permission::ImagesEdit))?;
    if variant == deployment_model::VARIANT {
        html.push_str(&native::form(db, Some(id), &system, winpe_root, &Draft::default(), account.allows(Permission::Ansible))?);
        write!(html, r#"<p><a href="{ROUTE}/{id}/duplicate">Dupliquer le modèle</a></p>"#)?;
    } else if variant != "proxmox-ve" {
        edit_fields(&mut html, id, &name, description.as_deref().unwrap_or_default(), &login)?;
        if account.allows(Permission::Ansible) {
            preset_ansible::model(db, &mut html, &ansible_role, &ansible_extra_vars)?;
        } else if !ansible_role.is_empty() {
            html.push_str("<p>Playbook Ansible associé <strong>");
            escape(&mut html, &ansible_role);
            html.push_str("</strong></p>");
        }
        html.push_str("<button>Enregistrer</button></form>");
        write!(
            html,
            r#"<div class="form-actions"><a class="button button--quiet" href="{ROUTE}/{id}/options">Réglages de déploiement</a>
<a class="button button--quiet" href="{ROUTE}/{id}/duplicate">Dupliquer le modèle</a></div>"#
        )?;
    }
    if repository && conflict.is_none() {
        write!(
            html,
            r#"<form method="post" action="{ROUTE}/{id}/push-github"><button>Publier le modèle dans le dépôt Ansible</button></form>"#
        )?;
    }
    html.push_str(r#"<details id="suppression-modele"><summary>Supprimer le modèle…</summary>"#);
    let linked: i64 = db.query_row(
        "SELECT COUNT(*) FROM machines WHERE preset_id=?1 AND COALESCE(install_config_json,'')=''",
        [id], |row| row.get(0),
    )?;
    if linked > 0 {
        write!(html, "<p>Suppression bloquée. Ce modèle est encore utilisé par {linked} fiche(s) avec une configuration historique.</p>")?;
    } else {
        write!(html, r#"<form method="post" action="{ROUTE}/{id}"><input type="hidden" name="_method" value="DELETE">
<p>Cette action retire le modèle des choix d’installation. Les configurations déjà enregistrées dans l’inventaire sont conservées.</p>
<button class="button--danger">Supprimer le modèle</button></form>"#)?;
    }
    html.push_str("</details>");
    Ok(page(
        ConsoleSection::Presets,
        "Modèle d’installation",
        &html,
    ))
}

fn edit_fields(html: &mut String, id: i64, name: &str, description: &str, login: &str) -> Result<(), ErrorBox> {
    write!(
        html,
        r#"<form method="post" action="{ROUTE}/{id}"><input type="hidden" name="_method" value="PUT">
<p><label>Nom du modèle <input name="name" required maxlength="100" value=""#
    )?;
    escape(html, name);
    html.push_str(
        r#""></label></p><p><label>Description <textarea name="description" maxlength="5000">"#,
    );
    escape(html, description);
    html.push_str(r#"</textarea></label></p><p><label>Compte administrateur installé <input name="login" required maxlength="32" value=""#);
    escape(html, login);
    html.push_str(r#""></label></p><p><label>Nouveau mot de passe <input type="password" name="password" autocomplete="new-password" maxlength="128"></label></p>
<p><label>Confirmation <input type="password" name="confirm" autocomplete="new-password" maxlength="128"></label></p>"#);
    Ok(())
}

fn rejected_edit(id: i64, name: &str, description: &str, login: &str, message: &str) -> Result<Reply, ErrorBox> {
    let mut html = correction_notice(message);
    edit_fields(&mut html, id, &bounded_draft(name, 100), &bounded_draft(description, 5000), &bounded_draft(login, 32))?;
    html.push_str(r#"<p>Ressaisissez tout nouveau mot de passe. Pour modifier les réglages Ansible, rouvrez la fiche du modèle.</p>
<div class="form-actions"><button>Enregistrer</button>"#);
    write!(html, r#"<a class="button button--quiet" href="{ROUTE}/{id}">Retour au modèle</a></div></form>"#)?;
    Ok(unprocessable(page(ConsoleSection::Presets, "Modèle d’installation", &html)))
}

fn duplicate_form(db: &Connection, id: i64, draft: &Draft) -> Result<Reply, ErrorBox> {
    let name: Option<String> = db
        .query_row(
            "SELECT name FROM presets WHERE id=?1 AND variant<>'proxmox-ve'",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(name) = name else {
        return Ok(not_found());
    };
    let mut html = String::new();
    draft.unsaved_notice(&mut html);
    html.push_str(r#"<section class="panel panel--form"><p>Modèle source&nbsp;: <strong>"#);
    escape(&mut html, &name);
    write!(
        html,
        r#"</strong></p><p>La copie reprend les paramètres de déploiement et les identifiants enregistrés.</p>
<form class="form-stack" method="post" action="{ROUTE}/{id}/duplicate">
<div class="field"><label for="duplicate-name">Nom de la copie</label><input id="duplicate-name" name="name" maxlength="100" required{} value=""#,
        draft.attributes("name", "")
    )?;
    escape(&mut html, draft.value("name", ""));
    html.push_str(r#"">"#);
    draft.problem(&mut html, "name");
    write!(
        html,
        r#"</div>
<div class="form-actions"><button>Créer la copie</button><a class="button button--quiet" href="{ROUTE}/{id}">Annuler</a></div></form></section>"#
    )?;
    let mut reply = page(ConsoleSection::Presets, "Dupliquer un modèle", &html);
    *reply.status_mut() = draft.status();
    Ok(reply)
}

fn duplicate(
    db: &Connection,
    path: &Path,
    id: i64,
    form: Option<&[u8]>,
) -> Result<Reply, ErrorBox> {
    let Some(form) = form else {
        return duplicate_form(db, id, &Draft::default());
    };
    let mut fields = form_urlencoded::parse(form);
    let (Some((key, value)), None) = (fields.next(), fields.next()) else {
        return Ok(invalid());
    };
    if key != "name" {
        return Ok(invalid());
    }
    let name = value.trim();
    if !valid_profile_name(name) {
        let refusal = Refusal::invalid("name", "Indiquez un nom de modèle de 100 caractères au plus.");
        return duplicate_form(db, id, &Draft::new(form, refusal));
    }
    let mut target = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
    const CONFIG: &str = "description,distro,codename,version_full,network_mode,static_ip,static_netmask,static_cidr,static_gateway,static_dns,
        partition_mode,partition_custom_json,admin_user_login,admin_user_pwhash,admin_user_password_cipher,admin_user_groups,admin_user_pubkeys,
        ansible_role,ansible_extra_vars,advanced_config_json,root_login_mode,admin_user_fullname,domain,pre_wipe_mode,pre_wipe_mode_json,
        based_on_machine_id,hostname_pattern,hostname_random,variant";
    let copied: Option<i64> = tx
        .query_row(
            &format!(
                "INSERT INTO presets(name,{CONFIG}) SELECT ?2,{CONFIG} FROM presets
                  WHERE id=?1 AND variant<>'proxmox-ve' ON CONFLICT(name) DO NOTHING RETURNING id"
            ),
            params![id, name],
            |row| row.get(0),
        )
        .optional()?;
    let Some(copied) = copied else {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM presets WHERE id=?1 AND variant<>'proxmox-ve')",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(not_found());
        }
        let refusal = Refusal::conflict("name", "Ce nom de modèle est déjà utilisé. Choisissez un autre nom.");
        return duplicate_form(db, id, &Draft::new(form, refusal));
    };
    if repository_configured(&tx)? {
        enqueue(
            &tx,
            &format!("preset:push_github:{copied}"),
            "Synchronisation de la copie demandée",
        )?;
    }
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("{ROUTE}/{copied}")))
}

fn change(
    path: &Path,
    id: i64,
    route: Route,
    method: &Method,
    form: &[u8],
    manage_ansible: bool,
) -> Result<Reply, ErrorBox> {
    let mut fields = std::collections::HashMap::new();
    for (key, value) in form_urlencoded::parse(form) {
        if fields.insert(key, value).is_some() {
            return Ok(invalid());
        }
    }
    let method = match (method, fields.remove("_method").as_deref()) {
        (&Method::POST, Some("PUT")) => Method::PUT,
        (&Method::POST, Some("DELETE")) => Method::DELETE,
        (method, None) => method.clone(),
        _ => return Ok(invalid()),
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old: Option<(String, String, Option<String>)> = tx
        .query_row(
            "SELECT name,variant,admin_user_password_cipher FROM presets WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((old_name, variant, cipher)) = old else {
        return Ok(not_found());
    };
    let synchronize = repository_configured(&tx)?;
    let target = match (route, method) {
        (Route::Push(_), Method::POST) if fields.is_empty() && synchronize => {
            format!(
                "/jobs/{}",
                enqueue(
                    &tx,
                    &format!("preset:push_github:{id}"),
                    "Synchronisation du modèle demandée"
                )?
            )
        }
        (Route::ResolveGit(_), Method::POST) if fields.len() == 2 && synchronize => {
            let Some((document, Some(expected))) = git_conflict(&tx, id)? else {
                return Ok(redirect(StatusCode::SEE_OTHER, format!("{ROUTE}/{id}")));
            };
            if fields.get("conflict").and_then(|value| value.parse::<i64>().ok()) != Some(expected) {
                return Ok(redirect(StatusCode::SEE_OTHER, format!("{ROUTE}/{id}")));
            }
            let push = format!("preset:push_github:{id}");
            let pull = format!("preset:pull_github:{id}");
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type IN (?1,?2)
                  AND status IN ('pending','running'))", params![push, pull], |row| row.get::<_, bool>(0),
            )? {
                return Ok(plain(StatusCode::CONFLICT, "Une synchronisation de ce modèle est déjà en cours\n"));
            }
            let (kind, message) = match fields.get("choice").map(|value| value.as_ref()) {
                Some("overwrite") => (push, "Écrasement de la version Git confirmé"),
                Some("keep") => (pull, "Récupération de la version Git demandée"),
                _ => return Ok(invalid()),
            };
            let job = enqueue(&tx, &kind, message)?;
            tx.execute("INSERT INTO settings(key,value) VALUES(?1,?2)",
                params![format!("preset_git_decision:{job}"), document])?;
            format!("/jobs/{job}")
        }
        (Route::Detail(_), Method::DELETE) if fields.is_empty() => {
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM machines WHERE preset_id=?1 AND COALESCE(install_config_json,'')='')",
                [id],|row|row.get::<_,bool>(0),
            )? {
                return Ok(plain(StatusCode::CONFLICT,"Le modèle est encore utilisé par une configuration historique\n"));
            }
            tx.execute("DELETE FROM presets WHERE id=?1", [id])?;
            tx.execute(
                "UPDATE init_jobs SET status='failed',ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP,
                 message='Modèle supprimé avant la synchronisation'
                 WHERE job_type=?1 AND status='pending'",
                [format!("preset:push_github:{id}")],
            )?;
            if synchronize {
                enqueue_removal(&tx, &old_name)?;
            }
            ROUTE.to_owned()
        }
        (Route::Detail(_), Method::PUT) if !matches!(variant.as_str(), "proxmox-ve" | deployment_model::VARIANT) => {
            let get = |key| {
                fields
                    .get(key)
                    .map(|value| value.as_ref())
                    .unwrap_or_default()
            };
            let name = get("name").trim();
            let login = get("login").trim();
            let description = get("description").trim();
            let password = get("password");
            let reject = |message| rejected_edit(id, name, description, login, message);
            let role = fields.get("ansible_role").map(|value| value.trim());
            let extra = fields.get("ansible_extra_vars").map(|value| value.trim());
            if (role.is_some() || extra.is_some()) && !manage_ansible {
                return Ok(plain(
                    StatusCode::FORBIDDEN,
                    "La configuration Ansible requiert le droit d’exécuter Ansible\n",
                ));
            }
            let (previous_role, previous_extra): (String, String) = tx.query_row(
                "SELECT COALESCE(ansible_role,''),COALESCE(ansible_extra_vars,'') FROM presets WHERE id=?1",
                [id], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if let Some(role) = role.filter(|role| *role != previous_role.trim()) {
                if !Choices::read(&tx)?.allows(role) {
                    return reject("Ce playbook ne figure pas dans le profil validé.");
                }
            }
            let extra = match extra.filter(|extra| *extra != previous_extra.trim()).map(preset_ansible::extra_json) {
                Some(None) => return reject("Les variables Ansible doivent former un objet JSON."),
                Some(Some(extra)) => Some(extra.unwrap_or_default()),
                None => None,
            };
            if fields.keys().any(|name| {
                !matches!(
                    name.as_ref(),
                    "name" | "login" | "description" | "password" | "confirm" | "ansible_role" | "ansible_extra_vars"
                )
            }) || !valid_profile_name(name)
                || !preseed::technical_account(login)
                || description.len() > 5000
                || description.contains('\0')
                || (!password.is_empty() && !valid_password(password))
                || get("confirm") != password
            {
                return reject("Vérifiez le nom, le compte, la description et la confirmation du mot de passe.");
            }
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM presets WHERE name=?2 AND id<>?1)",
                params![id, name],
                |row| row.get::<_, bool>(0),
            )? {
                let mut reply = reject("Ce nom de modèle est déjà utilisé. Choisissez un autre nom.")?;
                *reply.status_mut() = StatusCode::CONFLICT;
                return Ok(reply);
            }
            let generated = if password.is_empty() {
                None
            } else {
                Some(preseed::hash_installation_password(&password)?)
            };
            let cipher =
                if generated.is_some() && cipher.as_deref().is_some_and(|raw| !raw.is_empty()) {
                    Some(crate::instance_secrets::seal(password.as_bytes())?)
                } else {
                    cipher
                };
            tx.execute(
                "UPDATE presets SET name=?2,description=NULLIF(?3,''),admin_user_login=?4,
                 admin_user_pwhash=COALESCE(?5,admin_user_pwhash),admin_user_password_cipher=?6,
                 ansible_role=CASE WHEN ?7 IS NULL THEN ansible_role ELSE NULLIF(?7,'') END,
                 ansible_extra_vars=CASE WHEN ?8 IS NULL THEN ansible_extra_vars ELSE NULLIF(?8,'') END,
                 updated_at=CURRENT_TIMESTAMP WHERE id=?1",
                params![
                    id,
                    name,
                    description,
                    login,
                    generated.as_ref().map(|hash| hash.as_str()),
                    cipher,
                    role,
                    extra,
                ],
            )?;
            if synchronize {
                if name != old_name
                    && crate::worker::schedule::preset_slug(name)
                        != crate::worker::schedule::preset_slug(&old_name)
                {
                    enqueue_removal(&tx, &old_name)?;
                }
                enqueue(
                    &tx,
                    &format!("preset:push_github:{id}"),
                    "Synchronisation du modèle demandée",
                )?;
            }
            format!("{ROUTE}/{id}")
        }
        (Route::Push(_), _) => {
            return Ok(plain(StatusCode::CONFLICT, "Dépôt Ansible indisponible\n"))
        }
        _ => return Ok(invalid()),
    };
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, target))
}

pub(super) use options::option as playbook_option;

pub(super) fn valid_playbook(role: &str) -> bool {
    role.len() <= 128
        && role
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && role
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn not_found() -> Reply {
    plain(StatusCode::NOT_FOUND, "Modèle introuvable\n")
}

pub(super) fn repository_configured(db: &Connection) -> rusqlite::Result<bool> {
    crate::worker::schedule::git_sync_enabled(db)
}

fn git_conflict(db: &Connection, id: i64) -> rusqlite::Result<Option<(String, Option<i64>)>> {
    db.query_row(
        "SELECT value,json_extract(value,'$.job_id') FROM settings WHERE key=?1",
        [format!("preset_git_conflict:{id}")],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()
}

pub(super) fn enqueue(db: &Connection, kind: &str, message: &str) -> rusqlite::Result<i64> {
    if let Some(existing) = db
        .query_row(
            "SELECT id FROM init_jobs WHERE job_type=?1 AND status='pending' ORDER BY id LIMIT 1",
            [kind],
            |row| row.get(0),
        )
        .optional()?
    {
        return Ok(existing);
    }
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
        params![kind, message],
    )?;
    Ok(db.last_insert_rowid())
}

fn enqueue_removal(db: &Connection, name: &str) -> rusqlite::Result<()> {
    let slug = crate::worker::schedule::preset_slug(name);
    if slug.is_empty() {
        return Ok(());
    }
    let mut query = db.prepare("SELECT name FROM presets")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        if crate::worker::schedule::preset_slug(&row.get::<_, String>(0)?) == slug {
            return Ok(());
        }
    }
    enqueue(
        db,
        &format!("preset:delete_github:{slug}"),
        "Retrait du modèle du dépôt Ansible demandé",
    )?;
    Ok(())
}

pub(super) fn valid_profile_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control)
}

fn valid_password(password: &str) -> bool {
    (12..=128).contains(&password.len()) && !password.chars().any(char::is_control)
}

pub(super) fn pull(path: &Path) -> Result<Reply, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !repository_configured(&tx)? {
        return Ok(plain(
            StatusCode::CONFLICT,
            "Aucun dépôt Git actif pour les modèles\n",
        ));
    }
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM init_jobs
         WHERE (job_type='preset:pull_github' OR job_type LIKE 'preset:pull_github:%')
           AND status IN ('pending','running') ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let id = if let Some(id) = existing {
        id
    } else {
        tx.execute(
            "INSERT INTO init_jobs(job_type,status,message)
             VALUES('preset:pull_github','pending','Synchronisation des modèles depuis GitHub')",
            [],
        )?;
        tx.last_insert_rowid()
    };
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{id}")))
}

fn create(path: &Path, form: &[u8]) -> Result<Reply, ErrorBox> {
    let Some(fields) = fields(form) else {
        return rejected_create("", "", "trixie", "Le formulaire n’a pas pu être lu. Reprenez votre saisie.");
    };
    let get = |key| fields.get(key).map(|value| value.as_ref()).unwrap_or_default();
    let name = get("name").trim();
    let login = get("login").trim();
    let password = get("password");
    let codename = fields.get("codename").map_or("trixie", |value| value.as_ref());
    let problem = if fields.keys().any(|key| !matches!(
        key.as_ref(), "system" | "codename" | "name" | "login" | "password" | "confirm"
    )) || (fields.contains_key("system") && get("system") != "debian")
    {
        Some("Le formulaire n’a pas pu être lu. Reprenez votre saisie.")
    } else if !valid_profile_name(name) {
        Some("Indiquez un nom de modèle de 100 caractères au plus.")
    } else if !debian_fields::SERIES.iter().any(|(series, _)| *series == codename) {
        Some("Choisissez une série Debian de la liste.")
    } else if !preseed::technical_account(login) {
        Some("Ce nom de compte ne convient pas. Utilisez des minuscules, des chiffres, des tirets ou des tirets bas, sans nom réservé comme root.")
    } else if !valid_password(password) {
        Some("Le mot de passe doit compter entre 12 et 128 caractères.")
    } else if password != get("confirm") {
        Some("Les deux mots de passe sont différents.")
    } else {
        None
    };
    if let Some(problem) = problem {
        return rejected_create(name, login, codename, problem);
    }

    let hash = preseed::hash_installation_password(password)?;
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created = tx.execute(
        "INSERT INTO presets(name,distro,codename,network_mode,partition_mode,root_login_mode,
                             admin_user_login,admin_user_pwhash)
         VALUES(?,'debian',?,'dhcp','default','disabled',?,?) ON CONFLICT(name) DO NOTHING",
        params![name, codename, login, hash.as_str()],
    )?;
    if created == 0 {
        let mut reply = rejected_create(name, login, codename, "Ce nom de modèle est déjà utilisé. Choisissez un autre nom.")?;
        *reply.status_mut() = StatusCode::CONFLICT;
        return Ok(reply);
    }
    if repository_configured(&tx)? {
        let id = tx.last_insert_rowid();
        enqueue(
            &tx,
            &format!("preset:push_github:{id}"),
            "Synchronisation du modèle demandée",
        )?;
    }
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, ROUTE))
}

fn rejected_create(name: &str, login: &str, codename: &str, problem: &str) -> Result<Reply, ErrorBox> {
    let mut html = correction_notice(&format!("{problem} Ressaisissez aussi le mot de passe et sa confirmation."));
    let selected = if debian_fields::SERIES.iter().any(|(series, _)| *series == codename) {
        codename
    } else {
        "trixie"
    };
    html.push_str(&create_form(
        &bounded_draft(name, 100),
        &bounded_draft(login, 32),
        selected,
    )?);
    Ok(unprocessable(page(ConsoleSection::Presets, "Nouveau modèle · Debian", &html)))
}

fn bounded_draft(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .take(limit)
        .collect()
}

fn correction_notice(message: &str) -> String {
    let mut html = String::from(
        r#"<p class="profile-feedback profile-feedback--error form-refusal" role="alert" tabindex="-1" autofocus>"#,
    );
    escape(&mut html, message);
    html.push_str("</p>");
    html
}

fn unprocessable(mut reply: Reply) -> Reply {
    *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    reply.headers_mut().insert(hyper::header::CACHE_CONTROL, hyper::header::HeaderValue::from_static("no-store"));
    reply
}

// Only a stale or altered page sends such a form: there is no entry to give back.
fn invalid() -> Reply {
    let mut html = correction_notice("Le formulaire n’a pas pu être lu. Rouvrez la page puis reprenez votre saisie.");
    write!(html, r#"<div class="form-actions"><a class="button" href="{ROUTE}">Retour aux modèles</a></div>"#)
        .expect("write to String");
    unprocessable(page(ConsoleSection::Presets, "Modèles d’installation", &html))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{html, DatabaseFile, WindowsMedia};

    const EXISTING: &str = "INSERT INTO presets(id,name,distro,codename,admin_user_login) VALUES(1,'Debian 13','debian','trixie','technique'),(2,'Autre','debian','trixie','technique');";

    fn form(fields: &[(&str, &str)]) -> String {
        form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish()
    }

    #[test]
    fn a_name_already_used_comes_back_in_the_creation_form() {
        let file = DatabaseFile::new(EXISTING);
        let mut fields = vec![
            ("system", "debian"),
            ("codename", "bookworm"),
            ("name", "Debian 13"),
            ("login", "exploitant"),
            ("password", "phrase-de-demo"),
            ("confirm", "phrase-de-demo"),
        ];

        let reply = create(&file.0, form(&fields).as_bytes()).unwrap();
        assert_eq!(reply.status(), StatusCode::CONFLICT);
        let page = html(reply);
        assert!(page.contains("Ce nom de modèle est déjà utilisé"));
        assert!(page.contains(r#"value="Debian 13""#) && page.contains(r#"value="exploitant""#));
        assert!(page.contains(r#"<option value="bookworm" selected>"#));
        assert!(!page.contains("phrase-de-demo"));

        fields[5].1 = "autre-phrase-de-demo";
        let reply = create(&file.0, form(&fields).as_bytes()).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(html(reply).contains("Les deux mots de passe sont différents"));
    }

    fn tag<'a>(page: &'a str, name: &str) -> &'a str {
        let name = format!(r#"name="{name}""#);
        page.split('<')
            .find(|tag| (tag.starts_with("input") || tag.starts_with("select")) && tag.contains(&name))
            .expect("form field")
    }

    #[test]
    fn a_refused_native_model_comes_back_in_its_form() {
        let file = DatabaseFile::new(EXISTING);
        let db = file.open();
        let root = Path::new("/nonexistent");
        let mut fields = vec![
            ("system", "ubuntu"),
            ("name", "Ubuntu serveurs"),
            ("version", "24.04"),
            ("login", "root"),
            ("password", "phrase-de-demo"),
            ("confirm", "phrase-de-demo"),
        ];

        let reply = native::save(&db, &file.0, None, form(&fields).as_bytes(), root, false).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let page = html(reply);
        assert!(page.contains("Rien n’a été enregistré. Corrigez le champ signalé ci-dessous."));
        assert!(page.contains("Ce nom de compte ne convient pas"));
        assert!(tag(&page, "login").contains(r#"aria-invalid="true""#));
        assert!(tag(&page, "name").contains(r#"value="Ubuntu serveurs""#));
        assert!(tag(&page, "version").contains(r#"value="24.04""#));
        assert!(!page.contains("phrase-de-demo"));

        fields[3].1 = "exploitant";
        let created = native::save(&db, &file.0, None, form(&fields).as_bytes(), root, false).unwrap();
        assert_eq!(created.status(), StatusCode::SEE_OTHER);
        let id: i64 = db.query_row("SELECT id FROM presets WHERE name='Ubuntu serveurs'", [], |row| row.get(0)).unwrap();

        fields[1].1 = "Debian 13";
        let reply = native::save(&db, &file.0, Some(id), form(&fields).as_bytes(), root, false).unwrap();
        assert_eq!(reply.status(), StatusCode::CONFLICT);
        let page = html(reply);
        assert!(page.contains(&format!(r#"href="/presets/{id}">Retour au modèle"#)));
        assert!(tag(&page, "name").contains(r#"value="Debian 13""#));
        assert!(tag(&page, "name").contains(r#"aria-invalid="true""#));
        assert!(page.contains("Ce nom de modèle est déjà utilisé"));
    }

    #[test]
    fn a_kickstart_model_keeps_its_language_keyboard_and_time_zone() {
        let file = DatabaseFile::new("");
        let db = file.open();
        let root = Path::new("/nonexistent");
        let page = native::form(&db, None, "almalinux", root, &Draft::default(), false).unwrap();
        for selected in [
            r#"<option value="fr_FR.UTF-8" selected>"#,
            r#"<option value="fr(latin9)" selected>"#,
        ] {
            assert!(page.contains(selected), "{selected}");
        }
        assert!(tag(&page, "zone").contains(r#"value="Europe/Paris""#));

        let account = [
            ("system", "almalinux"),
            ("name", "AlmaLinux"),
            ("login", "exploitant"),
            ("password", "phrase-de-demo"),
            ("confirm", "phrase-de-demo"),
        ];
        let save = |id: Option<i64>, choices: &[(&str, &str)]| {
            let fields = [&account[..], choices].concat();
            native::save(&db, &file.0, id, form(&fields).as_bytes(), root, false).unwrap()
        };
        for (field, value) in [
            ("locale", "xx_YY.UTF-8"),
            ("keymap", "clavier"),
            ("zone", "Europe/Paris\nreboot"),
        ] {
            let reply = save(None, &[(field, value)]);
            assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY, "{field}");
            assert!(tag(&html(reply), field).contains(r#"aria-invalid="true""#), "{field}");
        }

        let choices = [("locale", "de_DE.UTF-8"), ("keymap", "de"), ("zone", "Europe/Berlin")];
        assert_eq!(save(None, &choices).status(), StatusCode::SEE_OTHER);
        let stored = || -> (i64, Option<String>) {
            db.query_row("SELECT id,advanced_config_json FROM presets", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
        };
        let (id, advanced) = stored();
        assert_eq!(
            serde_json::from_str::<Value>(&advanced.unwrap()).unwrap(),
            json!({"localization": {"locale": "de_DE.UTF-8", "keymap": "de"}, "timezone": {"zone": "Europe/Berlin"}})
        );
        let page = native::form(&db, Some(id), "almalinux", root, &Draft::default(), false).unwrap();
        assert!(page.contains(r#"<option value="de_DE.UTF-8" selected>"#));
        assert!(tag(&page, "zone").contains(r#"value="Europe/Berlin""#));

        assert_eq!(save(Some(id), &[("locale", ""), ("keymap", ""), ("zone", "")]).status(), StatusCode::SEE_OTHER);
        assert_eq!(stored(), (id, None));
        let page = native::form(&db, Some(id), "almalinux", root, &Draft::default(), false).unwrap();
        assert!(!page.contains(" selected>") && tag(&page, "zone").contains(r#"value="""#));

        let page = native::form(&db, None, "ubuntu", root, &Draft::default(), false).unwrap();
        assert!(!page.contains(r#"name="locale""#));
    }

    #[test]
    fn a_refused_copy_keeps_its_name_in_the_console() {
        let file = DatabaseFile::new(EXISTING);
        let db = file.open();
        for (name, status) in [("Autre", StatusCode::CONFLICT), ("", StatusCode::UNPROCESSABLE_ENTITY)] {
            let body = form(&[("name", name)]);
            let reply = duplicate(&db, &file.0, 1, Some(body.as_bytes())).unwrap();
            assert_eq!(reply.status(), status, "{name}");
            let page = html(reply);
            assert!(page.contains(r#"action="/presets/1/duplicate""#));
            let field = tag(&page, "name");
            assert!(field.contains(r#"aria-invalid="true""#) && field.contains(&format!(r#"value="{name}""#)));
        }

        let reply = duplicate(&db, &file.0, 1, Some(b"name=a&name=b")).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let page = html(reply);
        assert!(page.contains("Le formulaire n’a pas pu être lu") && page.contains(r#"href="/presets">Retour aux modèles"#));
        assert!(page.to_ascii_lowercase().starts_with("<!doctype html>"));
    }

    #[test]
    fn a_windows_server_model_carries_its_playbook() {
        let media = WindowsMedia::new(&[
            (1, "ServerDatacenterEval", "Windows Server 2025 Datacenter Evaluation"),
            (2, "Professional", "Windows 11 Professionnel"),
        ]);
        let file = DatabaseFile::new("");
        let db = file.open();
        let server = media.edition(1);
        let fields = [
            ("system", "windows"),
            ("name", "Serveurs"),
            ("version", server.as_str()),
            ("ansible_role", "baseline"),
            ("ansible_extra_vars", r#"{"site":"demo"}"#),
        ];

        let reply = native::save(&db, &file.0, None, form(&fields).as_bytes(), &media.root, true).unwrap();
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
        let (id, role, vars): (i64, String, String) = db
            .query_row("SELECT id,ansible_role,ansible_extra_vars FROM presets WHERE name='Serveurs'", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!((role.as_str(), vars.as_str()), ("baseline", r#"{"site":"demo"}"#));
        let page = native::form(&db, Some(id), "windows", &media.root, &Draft::default(), true).unwrap();
        assert!(page.contains(r#"name="ansible_role" maxlength="128" placeholder="baseline" value="baseline""#));

        let renamed = [("system", "windows"), ("name", "Serveurs 2025"), ("version", server.as_str())];
        let reply = native::save(&db, &file.0, Some(id), form(&renamed).as_bytes(), &media.root, false).unwrap();
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
        let role: String = db.query_row("SELECT ansible_role FROM presets WHERE id=?1", [id], |row| row.get(0)).unwrap();
        assert_eq!(role, "baseline", "an edit without the Ansible right keeps the playbook");
        let page = native::form(&db, Some(id), "windows", &media.root, &Draft::default(), false).unwrap();
        assert!(page.contains("Playbook Ansible associé <strong>baseline</strong>") && !page.contains(r#"name="ansible_role""#));

        let reply = native::save(&db, &file.0, Some(id), form(&fields).as_bytes(), &media.root, false).unwrap();
        assert_eq!(reply.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn only_a_windows_server_edition_takes_a_playbook() {
        let media = WindowsMedia::new(&[(2, "Professional", "Windows 11 Professionnel")]);
        let file = DatabaseFile::new("");
        let db = file.open();
        let client = media.edition(2);
        let fields = [
            ("system", "windows"),
            ("name", "Postes"),
            ("version", client.as_str()),
            ("ansible_role", "baseline"),
            ("ansible_extra_vars", ""),
        ];

        let reply = native::save(&db, &file.0, None, form(&fields).as_bytes(), &media.root, true).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(html(reply).contains("Un playbook Ansible ne s’applique qu’à une édition Windows Server."));

        let ubuntu = [("system", "ubuntu"), ("name", "Ubuntu"), ("version", ""), ("login", "exploitant"),
                      ("password", "phrase-de-demo"), ("confirm", "phrase-de-demo"), ("ansible_role", "baseline")];
        let reply = native::save(&db, &file.0, None, form(&ubuntu).as_bytes(), &media.root, true).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(html(reply).contains("Le formulaire n’a pas pu être lu"));
        assert!(!db.query_row("SELECT EXISTS(SELECT 1 FROM presets)", [], |row| row.get::<_, bool>(0)).unwrap());
    }

    #[test]
    fn an_imported_windows_model_keeps_its_playbook() {
        let file = DatabaseFile::new("");
        let mut payload = json!({
            "name": "Serveurs", "distro": "windows", "variant": "netboot",
            "version_full": format!("iso:{}:1", "6".repeat(64)), "admin_user_login": "",
            "network_mode": "dhcp", "partition_mode": "default", "ansible_role": "baseline",
        });

        let body = form(&[("preset_json_raw", &payload.to_string())]);
        assert_eq!(import(&file.0, body.as_bytes(), true).unwrap().status(), StatusCode::SEE_OTHER);
        let role: String = file.open().query_row("SELECT ansible_role FROM presets WHERE name='Serveurs'", [], |row| row.get(0)).unwrap();
        assert_eq!(role, "baseline");

        payload["name"] = json!("Ubuntu");
        payload["distro"] = json!("ubuntu");
        payload["version_full"] = json!("");
        payload["admin_user_login"] = json!("exploitant");
        let body = form(&[("preset_json_raw", &payload.to_string())]);
        let page = html(import(&file.0, body.as_bytes(), true).unwrap());
        assert!(page.contains("Configuration du modèle d’installation réseau invalide"));
    }
}
