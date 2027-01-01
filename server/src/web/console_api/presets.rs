// SPDX-License-Identifier: AGPL-3.0-only

//! Les modèles d’installation pour la nouvelle console : les neuf familles, les réglages Debian,
//! l’import, l’export sans secret et le dépôt Git. Les règles sont celles des pages HTML.

#[cfg(test)]
mod tests;
mod transfer;

pub(in crate::web) use transfer::{export, store};

use super::{
    device_actions::read, devices::device_id, error, method_not_allowed, not_found,
};
use crate::{
    connect, deployment_model,
    web::{
        access::{Account, Permission},
        devices::{linux, Refusal},
        images,
        jobs::json_reply,
        linux_boot::{self, RhelRepositories},
        preset_ansible::Choices,
        presets as pages,
        winpe::Editions,
        ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{borrow::Cow, collections::BTreeMap, path::Path};

/// Un réglage de déploiement ou un fichier importé dépassent la limite des autres demandes.
pub(super) const DEPLOYMENT_LIMIT: usize = 320 * 1024;
pub(super) const IMPORT_LIMIT: usize = crate::preset_import::LIMIT + 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Named {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Model {
    family: Option<String>,
    name: String,
    description: Option<String>,
    codename: Option<String>,
    version: Option<String>,
    login: Option<String>,
    password: Option<String>,
    email: Option<String>,
    ansible_role: Option<String>,
    ansible_extra_vars: Option<String>,
    admin_user_pubkeys: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Settings {
    fields: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Resolution {
    choice: String,
    conflict: String,
}

pub(in crate::web) enum Route {
    List,
    Options,
    Create(Option<Box<Model>>),
    Detail(i64),
    Update(i64, Option<Box<Model>>),
    Delete(i64),
    Duplicate(i64, Option<Named>),
    Deployment(i64),
    SaveDeployment(i64, Option<Settings>),
    Import(Option<Box<transfer::Upload>>),
    Export(i64),
    Pull,
    Publish(i64),
    Resolve(i64, Option<Resolution>),
}

/// La taille de corps admise à cette adresse, quand elle dépasse la limite commune.
pub(super) fn body_limit(path: &str) -> Option<usize> {
    match path.split('/').collect::<Vec<_>>()[..] {
        ["presets", "import"] => Some(IMPORT_LIMIT),
        ["presets", _, "deployment"] => Some(DEPLOYMENT_LIMIT),
        _ => None,
    }
}

impl Route {
    /// `None` : l’adresse n’est pas celle d’un modèle.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let preset = |id| device_id(id).ok_or_else(not_found);
        let data = body.unwrap_or(&Value::Null);
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let segments: Vec<_> = path.split('/').collect();
        let route = match segments[..] {
            ["presets"] if get => Self::List,
            ["presets"] if post => Self::Create(read(data)),
            ["presets", "options"] if get => Self::Options,
            ["presets", "import"] if post => Self::Import(read(data)),
            ["presets", "git", "pull"] if post => Self::Pull,
            ["presets"] | ["presets", "options" | "import"] | ["presets", "git", "pull"] => {
                return Err(method_not_allowed())
            }
            ["presets", id] if get => Self::Detail(preset(id)?),
            ["presets", id] if put => Self::Update(preset(id)?, read(data)),
            ["presets", id] if *method == Method::DELETE => Self::Delete(preset(id)?),
            ["presets", id, "duplicate"] if post => Self::Duplicate(preset(id)?, read(data)),
            ["presets", id, "deployment"] if get => Self::Deployment(preset(id)?),
            ["presets", id, "deployment"] if put => Self::SaveDeployment(preset(id)?, read(data)),
            ["presets", id, "export"] if get => Self::Export(preset(id)?),
            ["presets", id, "git", "publish"] if post => Self::Publish(preset(id)?),
            ["presets", id, "git", "resolve"] if post => Self::Resolve(preset(id)?, read(data)),
            ["presets", _]
            | ["presets", _, "duplicate" | "deployment" | "export"]
            | ["presets", _, "git", "publish" | "resolve"] => return Err(method_not_allowed()),
            _ => return Ok(None),
        };
        Ok(Some(route))
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::List => Permission::PresetsRead,
            _ => Permission::PresetsEdit,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        root: &Path,
    ) -> Result<Reply, ErrorBox> {
        let ansible = account.allows(Permission::Ansible);
        let inventory = account.allows(Permission::DevicesRead);
        match self {
            Self::List => list(db, root, account.allows(Permission::PresetsEdit)),
            Self::Options => choices(db, root, ansible),
            Self::Create(Some(model)) => create(path, root, model, ansible),
            Self::Detail(id) => detail(db, *id, root, ansible),
            Self::Update(id, Some(model)) => update(db, path, *id, root, model, ansible),
            Self::Delete(id) => delete(path, *id),
            Self::Duplicate(id, Some(body)) => duplicate(path, *id, body.name.trim()),
            Self::Deployment(id) => match pages::option_values(db, *id, inventory)? {
                Some(values) => json_reply(StatusCode::OK, values),
                None => Ok(not_found()),
            },
            Self::SaveDeployment(id, Some(settings)) => save_deployment(path, *id, settings, inventory),
            Self::Import(Some(upload)) => transfer::import(path, upload, ansible),
            Self::Export(id) => export(db, *id, ansible),
            Self::Pull => synchronize(path, |tx| {
                Ok(Ok(pages::pull_job(tx)?))
            }),
            Self::Publish(id) => synchronize(path, |tx| {
                if !exists(tx, *id)? {
                    return Ok(Err(pages::unknown_model()));
                }
                Ok(Ok(pages::push_job(tx, *id)?))
            }),
            Self::Resolve(id, Some(resolution)) => synchronize(path, |tx| resolve(tx, *id, resolution)),
            Self::Create(None)
            | Self::Update(_, None)
            | Self::Duplicate(_, None)
            | Self::SaveDeployment(_, None)
            | Self::Import(None)
            | Self::Resolve(_, None) => Ok(unreadable()),
        }
    }
}

fn unreadable() -> Reply {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request",
        "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
        None,
    )
}

fn refused(refusal: Refusal) -> Reply {
    let mut message = refusal.message.into_owned();
    // Les phrases des pages HTML et de l’import ne se terminent pas toutes par un point.
    if !message.ends_with(['.', '?', '!']) {
        message.push('.');
    }
    let field = Some(refusal.field.as_ref()).filter(|field| !field.is_empty());
    error(refusal.status, refusal.code, &message, field)
}

fn writable(path: &Path) -> Result<Connection, ErrorBox> {
    Ok(connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

fn editions(root: &Path) -> Editions {
    Editions::load(root).unwrap_or(Editions::Invalid)
}

fn exists(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM presets WHERE id=?1)", [id], |row| row.get(0))
}

fn method_of(family: &str, variant: &str, guided: bool) -> &'static str {
    match (family, variant, guided) {
        ("windows", deployment_model::VARIANT, _) => "winpe",
        (_, deployment_model::VARIANT, _) => "automatic",
        ("debian", "debian", true) => "debian_guided",
        ("debian", "debian", false) => "debian_advanced",
        _ => "legacy",
    }
}

fn list(db: &Connection, root: &Path, editable: bool) -> Result<Reply, ErrorBox> {
    let repository = pages::repository_configured(db)?;
    let mut statement = db.prepare(&format!(
        "SELECT id,name,COALESCE(description,''),distro,
                COALESCE(NULLIF(version_full,''),codename,''),variant,({}),
                (SELECT COUNT(*) FROM machines WHERE preset_id=presets.id),
                EXISTS(SELECT 1 FROM machines
                        WHERE preset_id=presets.id AND COALESCE(install_config_json,'')='')
           FROM presets ORDER BY name,id",
        pages::GUIDED
    ))?;
    let mut rows = statement.query([])?;
    let mut presets = Vec::new();
    let mut windows = None;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let family: String = row.get(3)?;
        let variant: String = row.get(5)?;
        let mut version: String = row.get(4)?;
        if family == "windows" && !version.is_empty() {
            // Un modèle Windows garde l’identifiant de l’édition ; la liste montre son libellé.
            if let Some(label) = windows.get_or_insert_with(|| editions(root)).label(&version) {
                version = label.to_owned();
            }
        }
        let actions = editable.then(|| -> rusqlite::Result<Value> {
            let used: bool = row.get(8)?;
            Ok(json!({
                "duplicate": variant != "proxmox-ve",
                "delete": {"allowed": !used, "reason": used.then_some("in_use")},
            }))
        });
        presets.push(json!({
            "id": id.to_string(),
            "name": row.get::<_, String>(1)?,
            "description": if editable { row.get::<_, String>(2)? } else { String::new() },
            "family": family,
            "version": version,
            "method": method_of(&family, &variant, row.get(6)?),
            "devices": row.get::<_, i64>(7)?,
            "git_conflict": repository && pages::git_conflict(db, id)?.is_some_and(|(_, job)| job.is_some()),
            "actions": actions.transpose()?,
        }));
    }
    json_reply(StatusCode::OK, json!({"presets": presets, "git": repository}))
}

fn choices(db: &Connection, root: &Path, ansible: bool) -> Result<Reply, ErrorBox> {
    let ansible = ansible.then(|| Choices::read(db)).transpose()?.map(|choices| {
        let (mode, playbooks) = match choices {
            Choices::Local => ("local", Vec::new()),
            Choices::Pending => ("pending", Vec::new()),
            Choices::Profile(roles) => ("profile", roles),
        };
        json!({"mode": mode, "playbooks": playbooks})
    });
    let series: Vec<Value> = pages::SERIES
        .iter()
        .map(|(value, label)| json!({"value": value, "label": label}))
        .collect();
    let windows: Vec<Value> = editions(root)
        .list()
        .map(|(value, label, server)| json!({"value": value, "label": label, "server": server}))
        .collect();
    json_reply(StatusCode::OK, json!({"series": series, "editions": windows, "ansible": ansible}))
}

struct Saved {
    name: String,
    description: String,
    family: String,
    variant: String,
    version: String,
    login: String,
    has_password: bool,
    advanced: String,
    role: String,
    vars: String,
    devices: i64,
    guided: bool,
}

fn find(db: &Connection, id: i64) -> rusqlite::Result<Option<Saved>> {
    db.query_row(
        &format!(
            "SELECT name,COALESCE(description,''),distro,variant,COALESCE(NULLIF(version_full,''),codename,''),
                    admin_user_login,COALESCE(admin_user_pwhash,'')<>'',COALESCE(advanced_config_json,''),
                    COALESCE(ansible_role,''),COALESCE(ansible_extra_vars,''),
                    (SELECT COUNT(*) FROM machines WHERE preset_id=presets.id),({})
               FROM presets WHERE id=?1",
            pages::GUIDED
        ),
        [id],
        |row| {
            Ok(Saved {
                name: row.get(0)?,
                description: row.get(1)?,
                family: row.get(2)?,
                variant: row.get(3)?,
                version: row.get(4)?,
                login: row.get(5)?,
                has_password: row.get(6)?,
                advanced: row.get(7)?,
                role: row.get(8)?,
                vars: row.get(9)?,
                devices: row.get(10)?,
                guided: row.get(11)?,
            })
        },
    )
    .optional()
}

fn detail(db: &Connection, id: i64, root: &Path, ansible: bool) -> Result<Reply, ErrorBox> {
    let Some(saved) = find(db, id)? else {
        return Ok(not_found());
    };
    let repository = pages::repository_configured(db)?;
    let conflict = if repository {
        pages::git_conflict(db, id)?.and_then(|(_, job)| job)
    } else {
        None
    };
    let email = serde_json::from_str::<Value>(&saved.advanced)
        .ok()
        .and_then(|advanced| advanced["deployment"]["proxmox_email"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let edition = (saved.family == "windows" && saved.variant == deployment_model::VARIANT).then(|| {
        let editions = editions(root);
        json!({
            "label": editions.label(&saved.version).unwrap_or(&saved.version),
            "server": editions.server(&saved.version),
            "available": editions.contains(&saved.version),
        })
    });
    let media = images::missing_media(db, id)?.map(|media| {
        let missing: Vec<_> = media
            .missing
            .iter()
            .map(|(image, version, arch)| json!({"image": image.to_string(), "version": version, "arch": arch}))
            .collect();
        json!({"ready": media.ready, "missing": missing})
    });
    let media = match media {
        None if saved.variant == deployment_model::VARIANT
            && !imported_ready(db, root, &saved.family, &saved.version)? => {
            Some(json!({"ready": false, "missing": []}))
        }
        media => media,
    };
    let mut model = json!({
        "id": id.to_string(),
        "name": saved.name,
        "description": saved.description,
        "method": method_of(&saved.family, &saved.variant, saved.guided),
        "family": saved.family,
        "editable": saved.variant != "proxmox-ve",
        "version": saved.version,
        "login": saved.login,
        "has_password": saved.has_password,
        "email": email,
        "edition": edition,
        "playbook": saved.role,
        "ansible": ansible.then(|| json!({"role": saved.role, "vars": saved.vars})),
        "git": {"configured": repository, "conflict": conflict.map(|job| job.to_string())},
        "devices": saved.devices,
        "media": media,
    });
    if saved.variant == deployment_model::VARIANT && deployment_model::kickstart(&saved.family) {
        let keys: String = db.query_row(
            "SELECT COALESCE(admin_user_pubkeys,'') FROM presets WHERE id=?1",
            [id],
            |row| row.get(0),
        )?;
        if pages::valid_model_field("admin_user_pubkeys", &keys) {
            model["admin_user_pubkeys"] = json!(keys);
        }
    }
    json_reply(StatusCode::OK, model)
}

/// Faux quand le système du modèle vient d’un média importé et qu’aucun ne convient plus.
fn imported_ready(db: &Connection, root: &Path, family: &str, version: &str) -> Result<bool, ErrorBox> {
    match family {
        "windows" => return Ok(editions(root).contains(version)),
        "proxmox" | "proxmox-backup" | "rhel" => {}
        _ => return Ok(true),
    }
    let repositories = RhelRepositories::from_environment();
    for arch in ["amd64", "arm64"] {
        let ready = linux_boot::available(db, root, &repositories, arch, "127.0.0.1")?
            .iter()
            .any(|entry| {
                linux::identity(entry).0 == family && (version.is_empty() || entry.version == version)
            });
        if ready {
            return Ok(true);
        }
    }
    Ok(false)
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

fn native<'a>(family: &'a str, model: &'a Model) -> pages::Native<'a> {
    pages::Native {
        system: family,
        name: &model.name,
        version: text(&model.version),
        login: text(&model.login),
        password: text(&model.password),
        confirm: text(&model.password),
        email: text(&model.email),
        role: model.ansible_role.as_deref(),
        extra: model.ansible_extra_vars.as_deref(),
        keys: model.admin_user_pubkeys.as_deref(),
        regional: None,
    }
}

fn create(path: &Path, root: &Path, model: &Model, ansible: bool) -> Result<Reply, ErrorBox> {
    let Some(family) = model.family.as_deref() else {
        return Ok(refused(Refusal::invalid("family", "Choisissez une famille de la liste.")));
    };
    let outcome = if family == "debian" {
        if model.version.is_some()
            || model.email.is_some()
            || model.description.is_some()
            || model.ansible_role.is_some()
            || model.ansible_extra_vars.is_some()
            || model.admin_user_pubkeys.is_some()
        {
            return Ok(unreadable());
        }
        let password = text(&model.password);
        pages::create_debian(
            path,
            &pages::NewDebian {
                name: model.name.trim(),
                codename: model.codename.as_deref().unwrap_or("trixie"),
                login: text(&model.login).trim(),
                password,
                confirm: password,
            },
        )?
    } else {
        if model.codename.is_some() || model.description.is_some() {
            return Ok(unreadable());
        }
        pages::store_native(path, None, &native(family, model), root, ansible)?
    };
    match outcome {
        Ok(id) => json_reply(StatusCode::CREATED, json!({"id": id.to_string()})),
        Err(refusal) => Ok(refused(refusal)),
    }
}

fn update(
    db: &Connection,
    path: &Path,
    id: i64,
    root: &Path,
    model: &Model,
    ansible: bool,
) -> Result<Reply, ErrorBox> {
    if model.family.is_some() || model.codename.is_some() {
        return Ok(unreadable());
    }
    let Some(saved) = find(db, id)? else {
        return Ok(not_found());
    };
    let outcome = if saved.variant == deployment_model::VARIANT {
        if model.description.is_some() {
            return Ok(unreadable());
        }
        pages::store_native(path, Some(id), &native(&saved.family, model), root, ansible)?.map(|_| ())
    } else {
        if model.version.is_some() || model.email.is_some() || model.admin_user_pubkeys.is_some() {
            return Ok(unreadable());
        }
        let password = text(&model.password);
        let mut target = writable(path)?;
        let tx = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let outcome = pages::update_debian(
            &tx,
            id,
            &pages::DebianEdit {
                name: model.name.trim(),
                description: model.description.as_deref().unwrap_or(&saved.description).trim(),
                login: model.login.as_deref().unwrap_or(&saved.login).trim(),
                password,
                confirm: password,
                role: model.ansible_role.as_deref().map(str::trim),
                extra: model.ansible_extra_vars.as_deref().map(str::trim),
            },
            ansible,
        )?;
        if outcome.is_ok() {
            tx.commit()?;
        }
        outcome
    };
    match outcome {
        Ok(()) => json_reply(StatusCode::OK, json!({})),
        Err(refusal) => Ok(refused(refusal)),
    }
}

fn save_deployment(path: &Path, id: i64, settings: &Settings, inventory: bool) -> Result<Reply, ErrorBox> {
    if !settings.fields.keys().all(|name| pages::accepts_option(name)) {
        return Ok(unreadable());
    }
    let fields: pages::Fields<'_> = settings
        .fields
        .iter()
        .map(|(name, value)| (Cow::Borrowed(name.as_str()), Cow::Borrowed(value.as_str())))
        .collect();
    match pages::apply_options(path, id, &fields, inventory)? {
        Ok(()) => json_reply(StatusCode::OK, json!({})),
        Err(refusal) => Ok(refused(refusal)),
    }
}

/// Programme une tâche Git dans une transaction, seulement quand un dépôt est réglé.
fn synchronize(
    path: &Path,
    queue: impl FnOnce(&Transaction<'_>) -> Result<Result<i64, Refusal>, ErrorBox>,
) -> Result<Reply, ErrorBox> {
    let mut target = writable(path)?;
    let tx = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !pages::repository_configured(&tx)? {
        return Ok(refused(Refusal::conflict("", "Aucun dépôt Git actif pour les modèles.")));
    }
    match queue(&tx)? {
        Ok(job) => {
            tx.commit()?;
            json_reply(StatusCode::ACCEPTED, json!({"job_id": job.to_string()}))
        }
        Err(refusal) => Ok(refused(refusal)),
    }
}

fn resolve(tx: &Transaction<'_>, id: i64, resolution: &Resolution) -> Result<Result<i64, Refusal>, ErrorBox> {
    let refusal = |code, message| Refusal { code, ..Refusal::conflict("", message) };
    let expected = resolution.conflict.parse().ok();
    Ok(match pages::resolve_conflict(tx, id, expected, Some(&resolution.choice))? {
        pages::Resolved::Queued(job) => Ok(job),
        pages::Resolved::Stale => Err(refusal(
            "stale",
            "Ce conflit a changé depuis son affichage. Rechargez la page.",
        )),
        pages::Resolved::Busy => Err(refusal("busy", "Une synchronisation de ce modèle est déjà en cours.")),
        pages::Resolved::Invalid => Err(Refusal::invalid("choice", "Choisissez la version à garder.")),
    })
}

fn duplicate(path: &Path, id: i64, name: &str) -> Result<Reply, ErrorBox> {
    if !pages::valid_profile_name(name) {
        return Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_name",
            "Indiquez un nom de modèle de 100 caractères au plus.",
            Some("name"),
        ));
    }
    match pages::copy(path, id, name)? {
        pages::Duplicated::Created(copied) => {
            json_reply(StatusCode::CREATED, json!({"id": copied.to_string()}))
        }
        pages::Duplicated::NotFound => Ok(not_found()),
        pages::Duplicated::NameTaken => Ok(refused(pages::name_taken())),
    }
}

fn delete(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    match pages::delete(path, id)? {
        pages::Removal::Removed => json_reply(StatusCode::OK, json!({})),
        pages::Removal::NotFound => Ok(not_found()),
        pages::Removal::InUse => Ok(error(
            StatusCode::CONFLICT,
            "in_use",
            "Ce modèle est encore utilisé par une fiche avec une configuration historique.",
            None,
        )),
    }
}
