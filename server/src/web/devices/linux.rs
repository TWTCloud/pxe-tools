// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    approved_sources, manual, readiness, record_plan, review_fingerprint, Device, Draft, Refusal,
    CONSENT, HOSTNAME_RULE,
};
use crate::{
    catalog::{self, proxmox::Product},
    connect, deployment_model,
    disk_identity::SOLE_DISK,
    linux_install::{
        storage, valid_email, valid_fqdn, valid_hostname, Plan, Regional, Source,
        KEYMAPS, LOCALES,
    },
    preseed, pxe, setting,
    web::{
        admin::escape,
        linux_boot::{self, Entry, RhelRepositories},
        plain,
        preset_ansible::Override,
        presets::valid_model_field,
        setup::redirect,
        ui::{page, ConsoleSection},
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fmt::Write, net::Ipv4Addr, path::Path};

pub(in crate::web) fn route(path: &str) -> Option<i64> {
    path.strip_prefix("/admin/inventaire/")?
        .strip_suffix("/install/linux")?
        .parse()
        .ok()
        .filter(|id| *id > 0)
}

pub(super) fn supports(device: &Device) -> bool {
    matches!(device.arch.as_deref(), Some("amd64" | "arm64"))
        && device.inventory["inventory"]["boot_mode"] == "UEFI"
}

pub(in crate::web) const SSH_KEYS_HINT: &str = "Indiquez une clé SSH publique par ligne.";

fn selector(entry: &Entry) -> String {
    match &entry.source {
        Source::Ubuntu(version) => format!("ubuntu-{version}"),
        Source::XcpNg => format!("xcp-ng-{}", entry.version),
        Source::Agama { distro, image } => format!("{distro}-{image}"),
        Source::Proxmox(_) | Source::ProxmoxBackup(_) => {
            format!("{}-{}", identity(entry).0, entry.version)
        }
        Source::Rpm { distro, version } => format!("{distro}-{version}"),
        Source::Rhel9(url) => match url.trim_end_matches('/').rsplit_once('/') {
            Some((base, digest))
                if base.ends_with("/pxe/rhel9") && crate::media::digest(digest) =>
            {
                format!("rhel9-{digest}")
            }
            _ => "rhel9".into(),
        },
    }
}

pub(in crate::web) fn identity(entry: &Entry) -> (&str, &str) {
    let system = match &entry.source {
        Source::Ubuntu(_) => "ubuntu",
        Source::XcpNg => "xcp-ng",
        Source::Proxmox(_) => Product::Ve.family(),
        Source::ProxmoxBackup(_) => Product::Backup.family(),
        Source::Rpm { distro, .. } | Source::Agama { distro, .. } => distro,
        Source::Rhel9(_) => "rhel",
    };
    (system, &entry.version)
}

fn single_disk_unavailable(system: &str, version: &str) -> Option<String> {
    let name = match system {
        "rhel" if version.starts_with("10.") => "Red Hat Enterprise Linux 10",
        "proxmox" | "proxmox-backup" | "opensuse" | "sles" | "xcp-ng" => deployment_model::label(system),
        _ => return None,
    };
    Some(format!(
        "{name} demande un disque avec un numéro de série ou un WWID."
    ))
}

fn compatible(entry: &Entry, system: &str, version: &str) -> bool {
    let (entry_system, entry_version) = identity(entry);
    entry_system == system && (version.is_empty() || version == entry_version)
}

/// Ce que l’inventaire suffit à exclure : l’installateur s’arrêterait avant de pouvoir
/// signaler quoi que ce soit.
fn unbootable(device: &Device, entry: &Entry) -> Option<String> {
    let hardware = &device.inventory["inventory"];
    if entry.unsigned && hardware["secure_boot"] == true {
        if entry.source == Source::XcpNg {
            return Some("Secure Boot est actif. XCP-ng ne démarre pas dans ce cas. L’installation n’est pas lancée.".into());
        }
        if matches!(entry.source, Source::Agama { .. }) {
            return Some("Secure Boot est actif. Le démarrage de cet installateur Agama avec Secure Boot reste à vérifier.".into());
        }
        let remedy = match &entry.source {
            Source::Ubuntu(_) | Source::Rpm { .. } | Source::Agama { .. } | Source::XcpNg => {
                "Relancez son téléchargement."
            }
            Source::Rhel9(url) if url.starts_with("http://") => {
                "Il vient d’un dépôt externe : préparez plutôt le DVD RHEL depuis le catalogue."
            }
            Source::Rhel9(_) => "Préparez de nouveau ce DVD pour le signer.",
            Source::Proxmox(_) | Source::ProxmoxBackup(_) => {
                "Sélectionnez de nouveau cette image dans le catalogue pour le signer."
            }
        };
        return Some(format!(
            "Secure Boot est actif sur cet appareil et refuserait cette image {} : son noyau n’est pas signé avec la clé de ce serveur. {remedy}",
            entry.title
        ));
    }
    let (distro, version) = match &entry.source {
        Source::Rpm { distro, version } => (distro.as_str(), version.as_str()),
        Source::Rhel9(_) => ("rhel", entry.version.as_str()),
        _ => return None,
    };
    if matches!(distro, "oracle" | "rhel") && device.arch.as_deref() != Some("amd64") {
        return None;
    }
    let required = catalog::rpm_cpu_level(distro, version);
    hardware["cpu_level"]
        .as_u64()
        .filter(|level| *level < required)
        .map(|level| format!(
            "{} demande un processeur x86-64-v{required}. Celui de cet appareil est de niveau x86-64-v{level} : choisissez une version plus ancienne.",
            entry.title
        ))
}

/// Langue, clavier et fuseau d’une installation par Kickstart, sur la fiche et dans un modèle.
pub(in crate::web) fn regional_fields(
    html: &mut String,
    draft: &Draft,
    saved: &Regional,
) -> Result<(), ErrorBox> {
    for (name, label, choices, saved, default) in [
        ("locale", "Langue", LOCALES, &saved.locale, "Anglais (États-Unis), par défaut"),
        ("keymap", "Clavier", KEYMAPS, &saved.keymap, "Américain, par défaut"),
    ] {
        write!(
            html,
            r#"<div class="field"><label for="install-{name}">{label}</label><select id="install-{name}" name="{name}"{}><option value="">{default}</option>"#,
            draft.attributes(name, "")
        )?;
        let chosen = draft.value(name, saved);
        for (value, label) in choices {
            let selected = if *value == chosen { " selected" } else { "" };
            write!(html, r#"<option value="{value}"{selected}>{label}</option>"#)?;
        }
        html.push_str("</select>");
        draft.problem(html, name);
        html.push_str("</div>");
    }
    write!(
        html,
        r#"<div class="field"><label for="install-zone">Fuseau horaire</label><input id="install-zone" name="zone" maxlength="64" autocapitalize="none" spellcheck="false"{} value=""#,
        draft.attributes("zone", "install-zone-help")
    )?;
    escape(html, draft.value("zone", &saved.zone));
    html.push_str(r#""><small id="install-zone-help">Exemple : Europe/Paris. Si vide : UTC.</small>"#);
    draft.problem(html, "zone");
    html.push_str("</div>");
    Ok(())
}

fn form(
    db: &Connection,
    root: &Path,
    repositories: &RhelRepositories,
    id: i64,
    device: &Device,
    system: &str,
    draft: &Draft,
) -> Result<Reply, ErrorBox> {
    let title = if system.is_empty() {
        "Installation automatique Linux".to_owned()
    } else {
        format!("Installation · {}", deployment_model::label(system))
    };
    let mut entries = linux_boot::available(
        db,
        root,
        repositories,
        device.arch.as_deref().unwrap_or_default(),
        "127.0.0.1",
    )?;
    entries.retain(|entry| {
        entry.source != Source::XcpNg && (system.is_empty() || compatible(entry, system, ""))
    });
    let proxmox = Product::from_family(system).is_some();
    let single_disk_refusal = single_disk_unavailable(system, "");
    let disks: Vec<_> = device
        .install_disks()
        .filter(|(_, _, identity)| single_disk_refusal.is_none() || identity != SOLE_DISK)
        .collect();
    let mut blockers = readiness::device(db, id, device, None)?;
    if disks.is_empty() {
        blockers.push(readiness::disk(id));
    }
    if entries.is_empty() {
        blockers.push(readiness::image(system));
    }
    let mut html = format!(
        r#"<nav class="page-links"><a href="/admin/inventaire/{id}/deploy">Changer de système</a></nav>"#
    );
    readiness::notice(&mut html, &blockers)?;
    draft.notice(&mut html);
    write!(
        html,
        r#"
<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/install/linux">
<input type="hidden" name="system" value="{system}">
<label>Modèle d’installation <select name="preset" data-deploy-preset{}><option value="">Saisir les paramètres pour cette cible</option>"#,
        draft.attributes("preset", "")
    )?;
    let mut options = String::new();
    let mut models = db.prepare(
        "SELECT id,name,distro,COALESCE(version_full,'') FROM presets WHERE variant=?1 AND distro<>'windows' ORDER BY name,id",
    )?;
    let mut rows = models.query([deployment_model::VARIANT])?;
    while let Some(row) = rows.next()? {
        let model_system: String = row.get(2)?;
        let version: String = row.get(3)?;
        if system.is_empty() || system == model_system
        {
            write!(
                options,
                r#"<option value="{}" data-system=""#,
                row.get::<_, i64>(0)?
            )?;
            escape(&mut options, &model_system);
            options.push_str(r#"" data-version=""#);
            escape(&mut options, &version);
            options.push_str(r#"">"#);
            escape(&mut options, &row.get::<_, String>(1)?);
            options.push_str("</option>");
        }
    }
    draft.select(&mut options, "preset");
    html.push_str(&options);
    html.push_str("</select></label>");
    draft.problem(&mut html, "preset");
    write!(
        html,
        r#"<label>Image <select name="image" data-deploy-image{} required><option value="" selected disabled>Choisir</option>"#,
        draft.attributes("image", "")
    )?;
    options.clear();
    for entry in entries {
        let (entry_system, entry_version) = identity(&entry);
        write!(
            options,
            r#"<option value="{}" data-system=""#,
            selector(&entry)
        )?;
        escape(&mut options, entry_system);
        options.push_str(r#"" data-version=""#);
        escape(&mut options, entry_version);
        options.push_str(r#"">"#);
        escape(&mut options, &entry.title);
        options.push_str("</option>");
    }
    draft.select(&mut options, "image");
    html.push_str(&options);
    html.push_str("</select></label>");
    draft.problem(&mut html, "image");
    super::image_recovery(&mut html, system)?;
    write!(
        html,
        r#"<label>Disque cible <select name="disk" data-erase-disk{} required><option value="" selected disabled>Choisir</option>"#,
        draft.attributes("disk", "")
    )?;
    options.clear();
    for (path, serial, _) in disks {
        options.push_str("<option value=\"");
        escape(&mut options, &format!("{path}:{serial}"));
        options.push_str("\">");
        escape(&mut options, &format!("{path} · {}", device.identity_label(&serial)));
        options.push_str("</option>");
    }
    draft.select(&mut options, "disk");
    html.push_str(&options);
    html.push_str("</select></label>");
    draft.problem(&mut html, "disk");
    if let Some(message) = single_disk_refusal.filter(|_| {
        device.install_disks().any(|(_, _, identity)| identity == SOLE_DISK)
    }) {
        write!(html, "<p>{message}</p>")?;
    }
    let rule = if proxmox {
        "linux-hostname-fqdn"
    } else {
        "linux-hostname-help"
    };
    write!(
        html,
        r#"<label>Nom d’hôte <input name="hostname" required maxlength="253" autocapitalize="none" spellcheck="false"{} value=""#,
        draft.attributes("hostname", rule)
    )?;
    escape(&mut html, draft.value("hostname", &device.hostname));
    html.push_str(r#""></label>"#);
    draft.problem(&mut html, "hostname");
    if !proxmox {
        html.push_str(r#"<small id="linux-hostname-help">Lettres sans accent, chiffres et tirets. Exemple : srv-web-01</small>"#);
    }
    html.push_str(r#"<fieldset data-deploy-manual><legend>Paramètres sans modèle</legend>"#);
    if !proxmox {
        write!(
            html,
            r#"<label>Compte administrateur Linux <input name="login" maxlength="32" autocapitalize="none" spellcheck="false"{} value=""#,
            draft.attributes("login", "")
        )?;
        escape(&mut html, draft.value("login", ""));
        html.push_str(r#""></label>"#);
        draft.problem(&mut html, "login");
    }
    if system.is_empty() || proxmox {
        write!(
            html,
            r#"<p id="linux-hostname-fqdn">Pour Proxmox, indiquez un nom DNS complet. Le compte est root.</p>
<label>Adresse e-mail Proxmox <input name="proxmox_email" type="email" maxlength="254"{} value=""#,
            draft.attributes("proxmox_email", "")
        )?;
        escape(&mut html, draft.value("proxmox_email", ""));
        html.push_str(r#""></label>"#);
        draft.problem(&mut html, "proxmox_email");
    }
    write!(
        html,
        r#"<label>Mot de passe <input name="password" type="password" autocomplete="new-password" minlength="12" maxlength="128"{}></label>"#,
        draft.attributes("password", "")
    )?;
    draft.problem(&mut html, "password");
    write!(
        html,
        r#"<label>Confirmer le mot de passe <input name="password_confirm" type="password" autocomplete="new-password"{}></label>"#,
        draft.attributes("password_confirm", "")
    )?;
    draft.problem(&mut html, "password_confirm");
    if system.is_empty() {
        html.push_str("<p>Langue, clavier et fuseau horaire : pour Fedora, CentOS Stream, AlmaLinux, Rocky Linux et Red Hat Enterprise Linux seulement.</p>");
    }
    if system.is_empty() || deployment_model::kickstart(system) {
        regional_fields(&mut html, draft, &Regional::proposed())?;
    }
    html.push_str("</fieldset>");
    super::erasure_consent(&mut html, device, "du disque cible", draft);
    write!(
        html,
        r#"<div class="form-actions"><button class="button--danger"{}>Programmer l’installation</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#,
        readiness::disabled(&blockers)
    )?;
    let mut reply = page(ConsoleSection::Devices, &title, &html);
    *reply.status_mut() = draft.status();
    Ok(reply)
}

/// Les images et les modèles proposés à la nouvelle console ; rien sans démarrage UEFI.
pub(in crate::web) fn options(
    db: &Connection,
    root: &Path,
    repositories: &RhelRepositories,
    device: &Device,
) -> Result<Option<Value>, ErrorBox> {
    if !supports(device) {
        return Ok(None);
    }
    let arch = device.arch.as_deref().unwrap_or_default();
    let images: Vec<_> = linux_boot::available(db, root, repositories, arch, "127.0.0.1")?
        .iter()
        .map(|entry| {
            let (family, version) = identity(entry);
            json!({"id": selector(entry), "family": family, "version": version,
                   "supports_ansible": entry.source.supports_ansible(),
                   "single_disk_unavailable": single_disk_unavailable(family, version),
                   "applications_unavailable": crate::applications::unavailable(family, version)})
        })
        .collect();
    let models = db
        .prepare(
            "SELECT id,name,distro,COALESCE(version_full,''),COALESCE(admin_user_login,''),
                    advanced_config_json,COALESCE(admin_user_pubkeys,'')
             FROM presets WHERE variant=?1 AND distro<>'windows' ORDER BY name,id",
        )?
        .query_map([deployment_model::VARIANT], |row| {
            let family: String = row.get(2)?;
            let mut model = json!({
                "id": row.get::<_, i64>(0)?.to_string(),
                "name": row.get::<_, String>(1)?,
                "family": family,
                "version": row.get::<_, String>(3)?,
                "account": row.get::<_, String>(4)?,
            });
            if deployment_model::kickstart(&family) {
                let advanced = row
                    .get::<_, Option<String>>(5)?
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .unwrap_or_default();
                model["regional"] = json!(Regional::saved(&advanced));
                let keys: String = row.get(6)?;
                if valid_model_field("admin_user_pubkeys", &keys) {
                    model["admin_user_pubkeys"] = json!(keys);
                }
            }
            Ok(model)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let choices = |entries: &[(&str, &str)]| {
        entries
            .iter()
            .map(|(value, label)| json!({"value": value, "label": label}))
            .collect::<Vec<_>>()
    };
    let ansible_ready = match preseed::AnsibleAccess::read(db) {
        Ok(access) => access.is_some(),
        Err(preseed::ProfileError::Invalid(_)) => false,
        Err(preseed::ProfileError::Db(error)) => return Err(error.into()),
    };
    Ok(Some(json!({
        "images": images, "models": models,
        "regional": {"locales": choices(LOCALES), "keymaps": choices(KEYMAPS)},
        "ansible_ready": ansible_ready,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(default)]
    system: String,
    #[serde(default)]
    preset: String,
    image: String,
    #[serde(default)]
    disk: String,
    partition_recipe: Option<String>,
    hostname: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    proxmox_email: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    password_confirm: String,
    #[serde(default)]
    locale: String,
    #[serde(default)]
    keymap: String,
    #[serde(default)]
    zone: String,
    #[serde(default)]
    admin_user_pubkeys: String,
    #[serde(default)]
    confirm: String,
    #[serde(default)]
    review: String,
    #[serde(default)]
    replace_image: String,
    #[serde(flatten)]
    ansible: Override,
}

fn selection(form: &[u8]) -> Option<Selection> {
    let mut values = serde_json::Map::new();
    for (key, value) in form_urlencoded::parse(form) {
        if values
            .insert(key.into_owned(), Value::String(value.into_owned()))
            .is_some()
        {
            return None;
        }
    }
    serde_json::from_value(Value::Object(values)).ok()
}

pub(in crate::web) fn serve(
    read: &Connection,
    path: &Path,
    id: i64,
    root: &Path,
    repositories: &RhelRepositories,
    input: Option<&[u8]>,
    username: &str,
    query: &str,
) -> Result<Reply, ErrorBox> {
    let Some(device) = Device::get(read, id)? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    };
    if !supports(&device) {
        return Ok(readiness::refused(id, &[readiness::uefi(id)])?);
    }
    let Some(input) = input else {
        let system = form_urlencoded::parse(query.as_bytes())
            .find_map(|(name, value)| {
                (name == "system")
                    .then(|| deployment_model::system(&value))
                    .flatten()
            })
            .unwrap_or_default();
        if matches!(system, "debian" | "windows") {
            return Ok(redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}/deploy")));
        }
        return form(read, root, repositories, id, &device, system, &Draft::default());
    };
    match schedule(path, id, root, repositories, input, username)? {
        Ok(action) => Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}"))),
        Err(refusal) => {
            let draft = Draft::new(input, refusal);
            let system = deployment_model::system(draft.value("system", ""))
                .filter(|system| !matches!(*system, "debian" | "windows"))
                .unwrap_or_default();
            form(read, root, repositories, id, &device, system, &draft)
        }
    }
}

fn unreadable(form: &[u8]) -> Refusal {
    let values: std::collections::HashMap<_, _> = form_urlencoded::parse(form).collect();
    if values.contains_key("partition_recipe") {
        return Refusal::invalid(
            "partition_recipe",
            "Cette recette contient un réglage de stockage que l’installateur ne reprend pas.",
        );
    }
    for (field, message) in [
        ("image", "Choisissez une image."),
        ("disk", "Choisissez le disque cible."),
        ("hostname", "Indiquez le nom d’hôte."),
        ("confirm", CONSENT),
    ] {
        if values.get(field).is_none_or(|value| value.trim().is_empty()) {
            return Refusal::invalid(field, message);
        }
    }
    Refusal::invalid("", "Le formulaire n’a pas pu être lu. Vérifiez votre saisie.")
}

fn schedule(
    path: &Path,
    id: i64,
    root: &Path,
    repositories: &RhelRepositories,
    form: &[u8],
    username: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    schedule_with(
        path,
        id,
        (root, repositories),
        form,
        username,
        None,
        |_, _| Ok(None),
    )
}

/// Keep application registration in the same transaction as the install action.
pub(in crate::web) fn schedule_with(
    path: &Path,
    id: i64,
    (root, repositories): (&Path, &RhelRepositories),
    form: &[u8],
    username: &str,
    provisioning: Option<(bool, bool)>,
    attach: impl FnOnce(&rusqlite::Transaction<'_>, i64) -> Result<Option<Refusal>, ErrorBox>,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    Ok(process(
        path,
        id,
        (root, repositories),
        form,
        Some(username),
        provisioning,
        attach,
    )?
    .map(|result| result.as_i64().expect("scheduled action")))
}

pub(in crate::web) fn partition_review(
    path: &Path,
    id: i64,
    library: (&Path, &RhelRepositories),
    form: &[u8],
    can_ansible: bool,
    applications: bool,
) -> Result<Result<Value, Refusal>, ErrorBox> {
    process(
        path,
        id,
        library,
        form,
        None,
        Some((can_ansible, applications)),
        |_, _| Ok(None),
    )
}

fn process(
    path: &Path,
    id: i64,
    (root, repositories): (&Path, &RhelRepositories),
    form: &[u8],
    username: Option<&str>,
    provisioning: Option<(bool, bool)>,
    attach: impl FnOnce(&rusqlite::Transaction<'_>, i64) -> Result<Option<Refusal>, ErrorBox>,
) -> Result<Result<Value, Refusal>, ErrorBox> {
    let Some(input) = selection(form) else {
        return Ok(Err(unreadable(form)));
    };
    if username.is_some() && input.confirm != "yes" {
        return Ok(Err(Refusal::invalid("confirm", CONSENT)));
    }
    if username.is_none() && input.partition_recipe.is_none() {
        return Ok(Err(Refusal::invalid(
            "partition_recipe",
            "Ajoutez les disques et leurs partitions.",
        )));
    }
    if input.disk.is_empty() && input.partition_recipe.is_none() {
        return Ok(Err(Refusal::invalid("disk", "Choisissez le disque cible.")));
    }
    let preset = if input.preset.is_empty() {
        None
    } else if let Ok(id) = input.preset.parse::<i64>() {
        Some(id)
    } else {
        return Ok(Err(Refusal::invalid("preset", "Choisissez un modèle de la liste.")));
    };
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(Err(Refusal::conflict(
            "",
            "Cet appareil ne peut plus recevoir d’installation Linux. Revenez à sa fiche.",
        )));
    };
    if !supports(&device) {
        return Ok(Err(Refusal::conflict(
            "image",
            "Inventoriez cet appareil en mode UEFI pour installer ce système.",
        )));
    }
    if !readiness::device(&tx, id, &device, None)?.is_empty() {
        return Ok(Err(Refusal::conflict("", "")));
    }
    let arch = device.arch.as_deref().unwrap_or_default();
    let Some(boot_mac) = device.inventory["boot_mac"]
        .as_str()
        .and_then(pxe::normalize_mac)
    else {
        return Ok(Err(Refusal::conflict("", "L’adresse MAC de démarrage manque dans l’inventaire. Refaites l’inventaire de l’appareil.")));
    };
    let Some(client) = device.inventory["discovery_ip"]
        .as_str()
        .and_then(|value| value.parse::<Ipv4Addr>().ok())
        .map(|client| {
            crate::boot_networks::contains_client(&tx, client)
                .map(|allowed| allowed.then_some(client))
        })
        .transpose()?
        .flatten()
    else {
        return Ok(Err(Refusal::conflict("", "Relancez l’inventaire sur le sous-réseau PXE avant de programmer l’installation.")));
    };
    let available = linux_boot::available(&tx, root, repositories, arch, "127.0.0.1")?;
    let Some(entry) = available.iter().find(|entry| selector(entry) == input.image) else {
        return Ok(Err(Refusal::conflict("image", "Cette image n’est plus disponible pour cet appareil. Choisissez une autre image.")));
    };
    let (distro, version) = identity(entry);
    if !input.system.is_empty() && input.system != distro {
        return Ok(Err(Refusal::invalid("image", "Choisissez une image du système demandé.")));
    }
    if let Some((_, true)) = provisioning {
        if let Some(reason) = crate::applications::unavailable(distro, version) {
            return Ok(Err(Refusal::invalid("applications", reason)));
        }
    }
    if let Some(reason) = unbootable(&device, entry) {
        return Ok(Err(Refusal::conflict("image", reason)));
    }
    let proxmox = entry.source.proxmox().is_some();
    let xcp_ng = entry.source == Source::XcpNg;
    let kickstart = entry.source.kickstart();
    let mut recipe_targets = Vec::new();
    let storage = if let Some(raw) = &input.partition_recipe {
        if !kickstart || !input.disk.is_empty() {
            return Ok(Err(Refusal::invalid(
                "partition_recipe",
                "Choisissez un seul mode de partitionnement compatible avec l’image.",
            )));
        }
        let Some(recipe) = (raw.len() <= manual::RECIPE_LIMIT)
            .then(|| serde_json::from_str::<Value>(raw).ok())
            .flatten()
        else {
            return Ok(Err(Refusal::invalid(
                "partition_recipe",
                "La recette est illisible ou dépasse 24 Kio.",
            )));
        };
        if let Err(message) = storage::translate(&recipe, &device.inventory) {
            return Ok(Err(Refusal::invalid("partition_recipe", message)));
        }
        for path in pxe::array_values(&recipe["target_disks"]).filter_map(Value::as_str) {
            let Some((path, value, kind)) =
                device.install_disks().find(|(found, _, _)| found == path)
            else {
                return Ok(Err(Refusal::conflict("partition_recipe", "Un disque de la recette n’a plus d’identité vérifiable. Choisissez à nouveau les disques.")));
            };
            recipe_targets.push(storage::Disk { path, value, kind });
        }
        let second = (recipe_targets.len() == 2).then(|| recipe_targets.pop().unwrap());
        Some(storage::Layout { recipe, second })
    } else {
        None
    };
    let Some((disk, serial, disk_identity)) = (if let Some(first) = recipe_targets.pop() {
        Some((first.path, first.value, first.kind))
    } else {
        device
            .install_disks()
            .find(|(path, serial, _)| input.disk == format!("{path}:{serial}"))
    }) else {
        return Ok(Err(Refusal::conflict(
            "disk",
            "Ce disque ne correspond plus à l’inventaire. Choisissez à nouveau le disque cible.",
        )));
    };
    if disk_identity == SOLE_DISK {
        if let Some(message) = single_disk_unavailable(distro, version) {
            return Ok(Err(Refusal::conflict("disk", message)));
        }
    }
    let hostname = input.hostname.trim().to_ascii_lowercase();
    if proxmox && !valid_fqdn(&hostname) {
        return Ok(Err(Refusal::invalid("hostname", "Indiquez un nom DNS complet, avec des lettres sans accent, des chiffres et des tirets. Exemple : serveur-01.example.test")));
    }
    if !proxmox && !valid_hostname(&hostname) {
        return Ok(Err(Refusal::invalid("hostname", HOSTNAME_RULE)));
    }
    if crate::ansible_hosts::names_other_hosts(&tx, &hostname)? {
        return Ok(Err(Refusal::invalid("hostname", crate::ansible_hosts::RULE)));
    }
    let mut regional = Regional::default();
    let mut keys = String::new();
    let mut snapshot = json!({"distro": distro, "version_full": version, "hostname": hostname, "network_mode": "dhcp"});
    let mut preset_ansible = None;
    let (login, hash, email) = if let Some(preset) = preset {
        let record = tx.query_row(
            "SELECT distro,COALESCE(version_full,''),admin_user_login,COALESCE(admin_user_pwhash,''),
                    advanced_config_json,COALESCE(admin_user_pubkeys,''),ansible_role,ansible_extra_vars
             FROM presets WHERE id=?1 AND variant=?2",
            params![preset, deployment_model::VARIANT],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?, row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?, row.get::<_, Option<String>>(7)?)),
        ).optional()?;
        let Some((system, version, login, hash, config, saved_keys, role, vars)) = record else {
            return Ok(Err(Refusal::conflict("preset", "Ce modèle n’est plus disponible. Choisissez un autre modèle.")));
        };
        let advanced = config
            .and_then(|config| serde_json::from_str::<Value>(&config).ok())
            .unwrap_or_default();
        let replacement = input.replace_image == "yes"
            && system == distro
            && !available.iter().any(|candidate| compatible(candidate, &system, &version));
        if !compatible(entry, &system, &version) && !replacement {
            return Ok(Err(Refusal::conflict("preset", "Ce modèle ne correspond pas à l’image choisie. Récupérez son image ou choisissez une image de remplacement lorsque celle du modèle est indisponible.")));
        }
        if !deployment_model::valid(&system, &login, &hash, &version, &advanced) {
            return Ok(Err(Refusal::invalid("preset", "Les paramètres de ce modèle sont incomplets. Corrigez le modèle ou choisissez-en un autre.")));
        }
        if kickstart {
            regional = Regional::saved(&advanced);
            keys = saved_keys;
        }
        preset_ansible = Some((role, vars));
        (
            login,
            hash,
            advanced["deployment"]["proxmox_email"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    } else {
        let email = input.proxmox_email.trim().to_ascii_lowercase();
        if !proxmox && !xcp_ng && !preseed::technical_account(&input.login) {
            return Ok(Err(Refusal::invalid("login", "Ce nom de compte ne convient pas. Utilisez des minuscules, des chiffres, des tirets ou des tirets bas, sans nom réservé comme root.")));
        }
        if proxmox && !valid_email(&email) {
            return Ok(Err(Refusal::invalid("proxmox_email", "Indiquez une adresse e-mail valide, par exemple admin@example.test.")));
        }
        if username.is_some()
            && (!(12..=128).contains(&input.password.len())
                || input.password.chars().any(char::is_control))
        {
            return Ok(Err(Refusal::invalid(
                "password",
                "Le mot de passe doit compter entre 12 et 128 caractères.",
            )));
        }
        if input.password != input.password_confirm {
            return Ok(Err(Refusal::invalid("password_confirm", "Les deux mots de passe sont différents.")));
        }
        let login = if proxmox || xcp_ng {
            "root".into()
        } else {
            input.login
        };
        let hash = if username.is_some() {
            preseed::hash_installation_password(&input.password)?
        } else {
            String::new()
        };
        (login, hash, email)
    };
    for (saved, value) in [
        (&mut regional.locale, input.locale.trim()),
        (&mut regional.keymap, input.keymap.trim()),
        (&mut regional.zone, input.zone.trim()),
    ] {
        if !value.is_empty() {
            *saved = value.into();
        }
    }
    if let Some((field, message)) = regional.refusal() {
        return Ok(Err(Refusal::invalid(field, message)));
    }
    if !input.admin_user_pubkeys.trim().is_empty() {
        if !kickstart {
            return Ok(Err(Refusal::invalid(
                "admin_user_pubkeys",
                "Cet installateur ne reçoit pas de clés SSH.",
            )));
        }
        keys = input.admin_user_pubkeys;
    }
    if !valid_model_field("admin_user_pubkeys", &keys) {
        return Ok(Err(Refusal::invalid("admin_user_pubkeys", SSH_KEYS_HINT)));
    }
    let mut ansible = None;
    if let Some((can_ansible, applications)) = provisioning.or(kickstart.then_some((false, false))) {
        if !entry.source.supports_ansible() {
            if !input.ansible.ansible_mode.is_empty()
                || !input.ansible.ansible_role.is_empty()
                || !input.ansible.ansible_extra_vars.is_empty()
            {
                return Ok(Err(Refusal::invalid(
                    "ansible_role",
                    "Le playbook après installation n’est pas disponible pour ce système.",
                )));
            }
        } else {
            let enabled = setting(&tx, "ansible_enabled")? == "on";
            if let Some((role, vars)) = preset_ansible.filter(|_| enabled) {
                snapshot["ansible_role"] = json!(role);
                snapshot["ansible_extra_vars"] = json!(vars);
            }
            if let Err(error) = input.ansible.apply(&tx, &mut snapshot, can_ansible) {
                return Ok(Err(Refusal::invalid("ansible_role", error.to_string())));
            }
            let role = snapshot["ansible_role"]
                .as_str()
                .is_some_and(|role| !role.trim().is_empty());
            if role {
                if !approved_sources::variables_approved(&tx, &snapshot)? {
                    return Ok(Err(Refusal::conflict(
                        "ansible_role",
                        approved_sources::VARIABLES_REFUSED,
                    )));
                }
                if let Err(error) = approved_sources::selected(&tx, &snapshot) {
                    return Ok(Err(Refusal::conflict("ansible_role", error.to_string())));
                }
            }
            if role || applications {
                let field = if role { "ansible_role" } else { "applications" };
                ansible = match preseed::AnsibleAccess::read(&tx) {
                    Ok(Some(access)) if access.user == login => return Ok(Err(Refusal::invalid(
                        "login", "Choisissez un compte administrateur différent du compte technique Ansible.",
                    ))),
                    Ok(Some(access)) => Some(access),
                    Err(preseed::ProfileError::Db(error)) => return Err(error.into()),
                    Ok(None) | Err(preseed::ProfileError::Invalid(_)) => return Ok(Err(Refusal::invalid(
                        field, "Configurez la clé publique et le compte technique du module Ansible.",
                    ))),
                };
            }
        }
    } else if !input.ansible.ansible_mode.is_empty()
        || !input.ansible.ansible_role.is_empty()
        || !input.ansible.ansible_extra_vars.is_empty()
    {
        return Ok(Err(unreadable(form)));
    }
    let plan = Plan {
        source: entry.source.clone(),
        arch: arch.into(),
        boot_mac,
        client,
        disk,
        serial,
        identity: disk_identity,
        storage,
        hostname,
        login,
        password_hash: hash,
        proxmox_email: email,
        regional: if kickstart {
            regional
        } else {
            Regional::default()
        },
        admin_user_pubkeys: preseed::public_keys(&keys).collect::<Vec<_>>().join("\n"),
        ansible,
    };
    if let Some(layout) = &plan.storage {
        let targets = std::iter::once((plan.disk.as_str(), plan.serial.as_str(), plan.identity.as_str()))
            .chain(layout.second.iter().map(|d| (d.path.as_str(), d.value.as_str(), d.kind.as_str())))
            .map(|(path, serial, kind)| {
                let report = pxe::array_values(&device.inventory["disks"])
                    .find(|d| d["name"].as_str().is_some_and(|name| path == name || path.strip_prefix("/dev/") == Some(name)));
                let bytes = report.and_then(|d| d["size_bytes"].as_u64()).unwrap_or_default();
                json!({"path": path, "serial": serial, "size_mb": bytes / 1_000_000, "kind": kind, "size_bytes": bytes})
            }).collect::<Vec<_>>();
        let source = approved_sources::selected(&tx, &snapshot)?
            .as_deref()
            .map(approved_sources::fingerprint);
        let fingerprint = review_fingerprint(json!({
            "id": id, "preset": preset, "image": input.image, "snapshot": snapshot,
            "targets": targets, "recipe": layout.recipe, "boot_mac": plan.boot_mac, "client": plan.client,
            "arch": arch, "regional": plan.regional, "login": plan.login, "keys": plan.admin_user_pubkeys,
            "ansible": plan.ansible, "ansible_source": source,
        }))?;
        if username.is_none() {
            let summary = manual::summary(
                &device,
                &json!({"partition_custom_json": layout.recipe.to_string()}),
                &[],
            );
            return Ok(Ok(json!({
                "fingerprint": fingerprint, "version": version, "series": distro, "architecture": arch,
                "hostname": plan.hostname, "account": plan.login, "partitions": summary.partitions,
                "targets": targets, "preserved": summary.preserved, "bootloader": plan.disk, "erase": [],
                "network": ["Automatique (DHCP)"], "network_notes": [], "password_required": preset.is_none(),
                "root_password_required": false, "playbook": snapshot["ansible_role"], "ansible_source": source,
            })));
        }
        if input.review != fingerprint {
            return Ok(Err(Refusal::conflict("partition_recipe", "L’inventaire ou les réglages ont changé. Vérifiez à nouveau les disques à effacer.")));
        }
    }
    if !plan.valid() {
        return Ok(Err(Refusal::invalid("", "Ces paramètres d’installation ne conviennent pas. Vérifiez l’image, le disque et le modèle.")));
    }
    snapshot["linux_deployment"] = json!(plan);
    let action = record_plan(
        &tx,
        id,
        username.expect("confirmation"),
        preset,
        snapshot,
        None,
        false,
    )?;
    if let Some(refusal) = attach(&tx, action)? {
        return Ok(Err(refusal));
    }
    tx.commit()?;
    Ok(Ok(json!(action)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{html, DatabaseFile};

    const SEED: &str = r#"
        INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
        INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64',
          '{"boot_mac":"02:00:00:00:00:07","discovery_ip":"192.0.2.50","inventory":{"boot_mode":"UEFI"},
            "disks":[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#;

    const CERTIFICATE: &str = "certificat-du-serveur";

    struct Media(std::path::PathBuf);

    impl Media {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("pxe-tools-linux-{}", crate::random_hex::<16>().unwrap()));
            let image = root.join("media/rhel9").join("a".repeat(64));
            std::fs::create_dir_all(&image).unwrap();
            std::fs::write(image.join(".pxe-media.json"), r#"{"arch":"amd64","version":"9.6"}"#).unwrap();
            std::fs::write(root.join("MOK.der"), CERTIFICATE).unwrap();
            Self(root)
        }

        fn rpm(self, distro: &str, version: &str, signature: &str) -> Self {
            let folder = self.0.join("netboot").join(distro).join(version).join("amd64");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("linux"), format!("noyau {signature}")).unwrap();
            std::fs::write(folder.join("initrd.gz"), b"fixture").unwrap();
            let mut marker = catalog::rpm_repository(distro, version, "amd64").unwrap() + "\n";
            for name in ["vmlinuz", "initrd.img"] {
                marker += &format!("{}  images/pxeboot/{name}\n", "a".repeat(64));
            }
            std::fs::write(folder.join(".rpm-verified"), marker).unwrap();
            self
        }
    }

    impl Drop for Media {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn install(seed: &str, fields: &[(&str, &str)]) -> (StatusCode, String) {
        install_from(Media::new(), &RhelRepositories::default(), seed, fields)
    }

    fn install_from(
        media: Media,
        repositories: &RhelRepositories,
        seed: &str,
        fields: &[(&str, &str)],
    ) -> (StatusCode, String) {
        let file = DatabaseFile::new(&format!("{SEED}{seed}"));
        let image = format!("rhel9-{}", "a".repeat(64));
        let mut values = vec![
            ("image", image.as_str()),
            ("disk", "/dev/sda:DEMO-01"),
            ("hostname", "srv-demo"),
            ("login", "exploitant"),
            ("password", "phrase-de-demo"),
            ("password_confirm", "phrase-de-demo"),
            ("confirm", "yes"),
        ];
        for (key, value) in fields {
            values.retain(|(name, _)| name != key);
            values.push((key, value));
        }
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values.iter().filter(|(_, value)| *value != "-"))
            .finish();
        let reply = serve(&file.open(), &file.0, 7, &media.0, repositories,
            Some(body.as_bytes()), "operator", "").unwrap();
        (reply.status(), html(reply))
    }

    fn field<'a>(page: &'a str, name: &str) -> &'a str {
        let name = format!(r#"name="{name}""#);
        page.split('<')
            .find(|tag| (tag.starts_with("input") || tag.starts_with("select")) && tag.contains(&name))
            .expect("form field")
    }

    #[test]
    fn a_disk_without_serial_number_is_scheduled_with_its_identity() {
        let wwid = "NAA.60022480112233445566778899AABBCC";
        let bare = r#"{"name":"sda","size_bytes":137438953472}"#;
        let hyperv = format!(
            r#"{{"name":"sda","vendor":"Msft","model":"Virtual Disk","size_bytes":137438953472,
                 "identity":{{"kind":"wwid","value":"{wwid}","source":"sysfs-wwid"}}}}"#
        );
        let seed = |disks: &str| {
            format!("UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',json('[{disks}]'));")
        };
        for (disk, value, identity) in [
            (bare, "137438953472", "single"),
            (hyperv.as_str(), wwid, "wwid"),
        ] {
            let file = DatabaseFile::new(&format!("{SEED}{}", seed(disk)));
            let media = Media::new();
            let image = format!("rhel9-{}", "a".repeat(64));
            let target = format!("/dev/sda:{value}");
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("image", image.as_str()),
                    ("disk", target.as_str()),
                    ("hostname", "srv-demo"),
                    ("login", "exploitant"),
                    ("password", "phrase-de-demo"),
                    ("password_confirm", "phrase-de-demo"),
                    ("confirm", "yes"),
                ])
                .finish();
            let scheduled = schedule(
                &file.0,
                7,
                &media.0,
                &RhelRepositories::default(),
                body.as_bytes(),
                "operator",
            );
            assert!(scheduled.unwrap().is_ok(), "{identity}");
            let stored: String = file
                .open()
                .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
                .unwrap();
            let plan = &serde_json::from_str::<Value>(&stored).unwrap()["linux_deployment"];
            assert_eq!((&plan["identity"], &plan["serial"]), (&json!(identity), &json!(value)));
        }
        let (status, page) = install(
            &seed(&format!("{bare},{}", bare.replace("sda", "sdb"))),
            &[("disk", "/dev/sda:137438953472")],
        );
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
    }

    #[test]
    fn language_keyboard_and_time_zone_come_from_the_form_or_from_the_model() {
        let hash = preseed::hash_installation_password("phrase-de-demo").unwrap();
        let model = |advanced: &str| {
            format!(
                "INSERT INTO presets(id,name,distro,variant,admin_user_login,admin_user_pwhash,advanced_config_json)
                 VALUES(5,'RHEL','rhel','netboot','exploitant','{}',{advanced});",
                hash.as_str()
            )
        };
        let manual: &[(&str, &str)] = &[
            ("login", "exploitant"),
            ("password", "phrase-de-demo"),
            ("password_confirm", "phrase-de-demo"),
        ];
        let choices: &[(&str, &str)] = &[
            ("locale", "fr_FR.UTF-8"),
            ("keymap", "fr(latin9)"),
            ("zone", "Europe/Paris"),
        ];
        let french = json!({"locale": "fr_FR.UTF-8", "keymap": "fr(latin9)", "zone": "Europe/Paris"});
        let saved = r#"'{"localization":{"locale":"fr_FR.UTF-8","keymap":"fr(latin9)"},"timezone":{"zone":"Europe/Paris"}}'"#;
        for (case, seed, fields, expected) in [
            ("form", String::new(), [manual, choices].concat(), &french),
            ("older form", String::new(), manual.to_vec(), &Value::Null),
            ("model", model(saved), vec![("preset", "5")], &french),
            (
                "model override",
                model(saved),
                vec![
                    ("preset", "5"),
                    ("locale", "de_DE.UTF-8"),
                    ("keymap", ""),
                    ("zone", "  "),
                ],
                &json!({"locale": "de_DE.UTF-8", "keymap": "fr(latin9)", "zone": "Europe/Paris"}),
            ),
            (
                "older model",
                model("NULL"),
                vec![("preset", "5")],
                &Value::Null,
            ),
        ] {
            let file = DatabaseFile::new(&format!("{SEED}{seed}"));
            let media = Media::new();
            let image = format!("rhel9-{}", "a".repeat(64));
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("image", image.as_str()),
                    ("disk", "/dev/sda:DEMO-01"),
                    ("hostname", "srv-demo"),
                    ("confirm", "yes"),
                ])
                .extend_pairs(fields)
                .finish();
            let scheduled = schedule(
                &file.0,
                7,
                &media.0,
                &RhelRepositories::default(),
                body.as_bytes(),
                "operator",
            );
            assert!(scheduled.unwrap().is_ok(), "{case}");
            let stored: String = file
                .open()
                .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
                .unwrap();
            let plan = &serde_json::from_str::<Value>(&stored).unwrap()["linux_deployment"];
            assert_eq!(&plan["regional"], expected, "{case}");
        }
    }

    #[test]
    fn the_console_schedules_ansible_on_rpm_and_rolls_back_rejected_applications() {
        for (distro, version, with_app, authorized, attach_error, expected) in [
            ("fedora", "45", true, true, false, None),
            ("fedora", "45", true, true, true, Some("applications")),
            ("rocky", "9", true, true, false, Some("applications")),
            ("rocky", "9", false, false, false, Some("ansible_role")),
            ("rocky", "9", false, true, false, None),
        ] {
            let file = DatabaseFile::new(&format!(
                "{SEED} INSERT INTO os_images(distro,version,version_full,arch,enabled,status)
                   VALUES('{distro}','{version}','{version}','amd64',1,'downloaded');
                 INSERT INTO settings(key,value) VALUES ('ansible_enabled','on'),
                   ('ansible_ssh_pubkey','ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif');"
            ));
            let media = Media::new().rpm(distro, version, CERTIFICATE);
            let image = format!("{distro}-{version}");
            let form = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("image", image.as_str()),
                    ("disk", "/dev/sda:DEMO-01"),
                    ("hostname", "srv-demo"),
                    ("login", "operator"),
                    ("password", "phrase-de-demo"),
                    ("password_confirm", "phrase-de-demo"),
                    ("confirm", "yes"),
                    ("ansible_mode", if with_app { "" } else { "override" }),
                    ("ansible_role", if with_app { "" } else { "site" }),
                ])
                .finish();
            let mut attached = false;
            let result = schedule_with(
                &file.0,
                7,
                (&media.0, &RhelRepositories::default()),
                form.as_bytes(),
                "operator",
                Some((authorized, with_app)),
                |_, _| {
                    attached = with_app;
                    Ok(attach_error.then(|| Refusal::invalid("applications", "Réglage refusé.")))
                },
            )
            .unwrap();
            let db = file.open();
            if let Some(field) = expected {
                assert_eq!(result.err().unwrap().field, field, "{distro}");
                assert_eq!(
                    db.query_row("SELECT count(*) FROM actions", [], |row| row
                        .get::<_, i64>(0))
                        .unwrap(),
                    0
                );
                assert_eq!(attached, attach_error);
            } else {
                assert!(result.is_ok(), "{distro}");
                assert_eq!(attached, with_app);
                let config: String = db
                    .query_row(
                        "SELECT install_config_json FROM machines WHERE id=7",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let config: Value = serde_json::from_str(&config).unwrap();
                assert_eq!(config["ansible_role"], if with_app { Value::Null } else { json!("site") });
                assert_eq!(config["linux_deployment"]["ansible"]["user"], "ansible");
            }
        }
    }

    #[test]
    fn kickstart_schedules_keys_and_ansible_from_the_model_or_the_form() {
        let hash = preseed::hash_installation_password("phrase-de-demo").unwrap();
        let seed = format!(
            r#"
            INSERT INTO settings(key,value) VALUES ('ansible_enabled','on'),('ansible_ssh_pubkey','ssh-ed25519 CCCC');
            INSERT INTO presets(id,name,distro,variant,admin_user_login,admin_user_pwhash,admin_user_pubkeys,ansible_role)
              VALUES(5,'Serveur','rhel','netboot','exploitant','{hash}','ssh-ed25519 AAAA','serveur');"#
        );
        for (fields, allowed, expected_keys, expected_role) in [
            (
                vec![("admin_user_pubkeys", "")],
                false,
                "ssh-ed25519 AAAA",
                Some("serveur"),
            ),
            (
                vec![
                    ("admin_user_pubkeys", "ssh-rsa BBBB\r\nssh-ed25519 DDDD"),
                    ("ansible_mode", "off"),
                ],
                true,
                "ssh-rsa BBBB\nssh-ed25519 DDDD",
                None,
            ),
            (
                vec![
                    ("ansible_mode", "override"),
                    ("ansible_role", "autre"),
                    ("ansible_extra_vars", r#"{"role":"test"}"#),
                ],
                true,
                "ssh-ed25519 AAAA",
                Some("autre"),
            ),
            (vec![("ansible_mode", "off")], false, "", None),
            (
                vec![(
                    "admin_user_pubkeys",
                    "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA",
                )],
                true,
                "",
                None,
            ),
        ] {
            let file = DatabaseFile::new(&format!("{SEED}{seed}"));
            let db = file.open();
            let media = Media::new();
            let repositories = RhelRepositories::default();
            let device = Device::get(&db, 7).unwrap().unwrap();
            let options = options(&db, &media.0, &repositories, &device)
                .unwrap()
                .unwrap();
            assert_eq!(options["ansible_ready"], true);
            assert_eq!(
                options["models"][0]["admin_user_pubkeys"],
                "ssh-ed25519 AAAA"
            );
            assert_eq!(
                options["regional"]["locales"].as_array().unwrap().len(),
                LOCALES.len()
            );
            assert_eq!(
                options["regional"]["keymaps"].as_array().unwrap().len(),
                KEYMAPS.len()
            );
            let image = format!("rhel9-{}", "a".repeat(64));
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("preset", "5"),
                    ("image", &image),
                    ("disk", "/dev/sda:DEMO-01"),
                    ("hostname", "srv-demo"),
                    ("confirm", "yes"),
                ])
                .extend_pairs(fields.clone())
                .finish();
            let outcome = schedule_with(
                &file.0,
                7,
                (&media.0, &repositories),
                body.as_bytes(),
                "operator",
                Some((allowed, false)),
                |_, _| Ok(None),
            )
            .unwrap();
            if expected_keys.is_empty() {
                let refusal = outcome.err().unwrap();
                assert_eq!(
                    refusal.field,
                    if allowed {
                        "admin_user_pubkeys"
                    } else {
                        "ansible_role"
                    }
                );
                continue;
            }
            assert!(outcome.is_ok(), "{fields:?}");
            let stored: String = db
                .query_row(
                    "SELECT install_config_json FROM machines WHERE id=7",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let plan: Value = serde_json::from_str(&stored).unwrap();
            assert_eq!(
                plan["linux_deployment"]["admin_user_pubkeys"],
                expected_keys
            );
            assert_eq!(plan["ansible_role"], json!(expected_role));
            assert_eq!(
                plan["linux_deployment"]["ansible"]["key"],
                json!(expected_role.map(|_| "ssh-ed25519 CCCC"))
            );
            if expected_role == Some("autre") {
                assert_eq!(plan["ansible_extra_vars"], r#"{"role":"test"}"#);
            }
        }
    }

    #[test]
    fn a_refused_entry_comes_back_in_the_console_form() {
        let (status, page) = install("", &[("hostname", "Srv-Demo"), ("password_confirm", "autre-phrase-de-demo")]);

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains(r#"action="/admin/inventaire/7/install/linux""#));
        assert!(page.contains("Les deux mots de passe sont différents"));
        assert!(field(&page, "password_confirm").contains(r#"aria-invalid="true""#));
        assert!(page.contains(r#"name="hostname""#) && page.contains(r#"value="Srv-Demo""#));
        assert!(field(&page, "login").contains(r#"value="exploitant""#));
        assert!(page.contains(r#"<option value="/dev/sda:DEMO-01" selected>"#));
        assert!(page.contains(&format!(r#"<option value="rhel9-{}" selected"#, "a".repeat(64))));
        assert!(!page.contains("phrase-de-demo"));
        assert!(!field(&page, "confirm").contains("checked"));
    }

    #[test]
    fn each_refusal_points_to_its_field() {
        for (change, status, name) in [
            (("hostname", "Srv_Demo"), 422, "hostname"),
            (("disk", "/dev/sda:AUTRE"), 409, "disk"),
            (("disk", "-"), 422, "disk"),
            (("image", "rhel9-inconnue"), 409, "image"),
            (("login", "root"), 422, "login"),
            (("password", "courte"), 422, "password"),
            (("preset", "x"), 422, "preset"),
            (("confirm", "-"), 422, "confirm"),
            (("locale", "xx_YY.UTF-8"), 422, "locale"),
            (("keymap", "clavier"), 422, "keymap"),
            (("zone", "Europe/Paris\nreboot"), 422, "zone"),
        ] {
            let (found, page) = install("", &[change]);
            assert_eq!(found.as_u16(), status, "{change:?}");
            let tag = field(&page, name);
            assert!(tag.contains(r#"aria-invalid="true""#), "{change:?}: {tag}");
            assert!(page.contains(r#"<small class="field-error" id="form-problem">"#), "{change:?}");
        }
        assert_eq!(install("", &[]).0, StatusCode::SEE_OTHER);
    }

    #[test]
    fn a_device_outside_the_pxe_network_gets_the_reason_above_the_kept_form() {
        let (status, page) = install(
            "UPDATE machines SET inventory_json=json_set(inventory_json,'$.discovery_ip','198.51.100.7');",
            &[("hostname", "srv-autre")],
        );

        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains(r#"role="alert" tabindex="-1" autofocus>Relancez l’inventaire sur le sous-réseau PXE"#));
        assert!(page.contains(r#"value="srv-autre""#));
    }

    #[test]
    fn an_image_that_the_device_cannot_start_is_refused_before_scheduling() {
        let scheduled = |distro: &str, version: &str, signature: &str, hardware: &str| {
            let image = format!("{distro}-{version}");
            install_from(
                Media::new().rpm(distro, version, signature),
                &RhelRepositories::default(),
                &format!(
                    "INSERT INTO os_images(distro,version,version_full,arch,enabled,status)
                     VALUES('{distro}','{version}','{version}','amd64',1,'downloaded');
                     UPDATE machines SET inventory_json=json_patch(inventory_json,'{{\"inventory\":{hardware}}}');"
                ),
                &[("image", image.as_str())],
            )
        };
        for (version, signature, hardware, refusal) in [
            ("9", "", r#"{"secure_boot":true}"#, Some("Secure Boot est actif")),
            ("9", "ancien-certificat", r#"{"secure_boot":true}"#, Some("Secure Boot est actif")),
            ("9", CERTIFICATE, r#"{"secure_boot":true}"#, None),
            ("9", "", r#"{"secure_boot":false}"#, None),
            ("9", "ancien-certificat", r#"{"secure_boot":false}"#, None),
            ("10", CERTIFICATE, r#"{"cpu_level":2}"#, Some("demande un processeur x86-64-v3")),
            ("9", CERTIFICATE, r#"{"cpu_level":2}"#, None),
            ("10", CERTIFICATE, r#"{"cpu_level":3}"#, None),
            ("10", CERTIFICATE, "{}", None),
        ] {
            for distro in ["almalinux", "rocky"] {
                let (status, page) = scheduled(distro, version, signature, hardware);
                let case = format!("{distro} {version}, signature={signature:?}, {hardware}");
                let Some(refusal) = refusal else {
                    assert_eq!(status, StatusCode::SEE_OTHER, "{case}: {page}");
                    continue;
                };
                assert_eq!(status, StatusCode::CONFLICT, "{case}");
                assert!(page.contains(refusal), "{case}: {page}");
                assert!(field(&page, "image").contains(r#"aria-invalid="true""#), "{case}");
            }
        }
        // Fedora still runs on every 64-bit processor.
        assert_eq!(scheduled("fedora", "45", CERTIFICATE, r#"{"cpu_level":1}"#).0, StatusCode::SEE_OTHER);
    }

    #[test]
    fn oracle_x86_64_v3_is_required_for_version_10_on_amd64() {
        for (version, arch, level, refused) in [
            ("10.3", "amd64", 2, true),
            ("10.3", "amd64", 3, false),
            ("9.9", "amd64", 2, false),
            ("10.3", "arm64", 2, false),
        ] {
            let media = Media::new();
            let tree = media
                .0
                .join(format!("netboot/oracle/{version}/{arch}/oracle-install"));
            for name in [
                "linux",
                "initrd.gz",
                "boot/.treeinfo",
                "boot/images/install.img",
                "repo/.treeinfo",
                "repo/BaseOS/repodata/repomd.xml",
                "repo/AppStream/repodata/repomd.xml",
            ] {
                let file = tree.join(name);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, CERTIFICATE).unwrap();
            }
            let (status, page) = install_from(
                media,
                &RhelRepositories::default(),
                &format!(
                    "INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                     VALUES('oracle','{version}','{version}','{arch}','iso_extract',1,'downloaded');
                     UPDATE machines SET boot_arch='{arch}',
                       inventory_json=json_patch(inventory_json,'{{\"inventory\":{{\"cpu_level\":{level}}}}}');"
                ),
                &[("image", &format!("oracle-{version}"))],
            );
            if refused {
                assert_eq!(status, StatusCode::CONFLICT);
                assert!(page.contains("demande un processeur x86-64-v3"));
            } else {
                assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
            }
        }
    }

    #[test]
    fn rhel_10_requires_x86_64_v3_and_a_disk_identifier() {
        for (version, arch, cpu_level, single, refusal) in [
            (
                "10.3",
                "amd64",
                2,
                false,
                Some("demande un processeur x86-64-v3"),
            ),
            ("10.3", "amd64", 3, false, None),
            ("10.3", "amd64", 3, true, Some("numéro de série ou un WWID")),
            ("10.3", "amd64", 0, false, None),
            ("10.3", "arm64", 2, false, None),
            ("9.9", "amd64", 2, true, None),
        ] {
            let media = Media::new();
            let tree = media.0.join("media/rhel9").join("a".repeat(64));
            std::fs::write(
                tree.join(".pxe-media.json"),
                json!({"arch": arch, "version": version}).to_string(),
            )
            .unwrap();
            for name in linux_boot::RHEL_DVD_FILES {
                let path = tree.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, CERTIFICATE).unwrap();
            }
            let hardware = if cpu_level == 0 {
                json!({})
            } else {
                json!({"cpu_level": cpu_level})
            };
            let disk = if single {
                r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',
                     json('[{"name":"sda","size_bytes":137438953472}]'));"#
            } else {
                ""
            };
            let (status, page) = install_from(
                media,
                &RhelRepositories::default(),
                &format!(
                    "UPDATE machines SET boot_arch='{arch}',
                       inventory_json=json_patch(inventory_json,'{{\"inventory\":{hardware}}}');{disk}"
                ),
                &[("disk", if single { "/dev/sda:137438953472" } else { "/dev/sda:DEMO-01" })],
            );
            if let Some(message) = refusal {
                assert_eq!(status, StatusCode::CONFLICT);
                assert!(page.contains(message), "RHEL {version} {arch}: {message}");
            } else {
                assert_eq!(
                    status,
                    StatusCode::SEE_OTHER,
                    "RHEL {version} {arch}: {page}"
                );
            }
        }
    }

    #[test]
    fn xcp_ng_requires_amd64_uefi_and_an_identified_disk() {
        let install = |extra: &str, disk| {
            let media = Media::new();
            let folder = media.0.join("netboot/xcp-ng/8.3/amd64/xcp-ng-install");
            for name in [
                "boot/xen.gz",
                "boot/vmlinuz",
                "install.img",
                ".treeinfo",
                "repodata/repomd.xml",
            ] {
                let path = folder.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"fixture").unwrap();
            }
            install_from(
                media,
                &RhelRepositories::default(),
                &format!(
                    "INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                     VALUES('xcp-ng','8','8.3','amd64','iso_extract',1,'downloaded');{extra}"
                ),
                &[("system", "xcp-ng"), ("image", "xcp-ng-8.3"), ("disk", disk), ("login", "-")],
            )
        };
        let (status, page) = install(
            r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.inventory.secure_boot',json('true'));"#,
            "/dev/sda:DEMO-01",
        );
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("Secure Boot est actif. XCP-ng ne démarre pas dans ce cas. L’installation n’est pas lancée."), "{page}");
        let (status, page) = install(
            r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',json('[{"name":"sda","size_bytes":137438953472}]'));"#,
            "/dev/sda:137438953472",
        );
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("numéro de série ou un WWID"), "{page}");
        for extra in [
            "UPDATE machines SET boot_arch='arm64';",
            "UPDATE machines SET inventory_json=json_set(inventory_json,'$.inventory.boot_mode','BIOS');",
        ] {
            assert_ne!(install(extra, "/dev/sda:DEMO-01").0, StatusCode::SEE_OTHER);
        }
        assert_eq!(install("", "/dev/sda:DEMO-01").0, StatusCode::SEE_OTHER);
    }

    #[test]
    fn agama_refuse_secure_boot_actif_et_un_disque_sans_identifiant() {
        let install = |extra: &str, disk| {
            let media = Media::new();
            let folder = media.0.join("netboot/opensuse/16.1/amd64");
            std::fs::create_dir_all(&folder).unwrap();
            for name in ["linux", "initrd.gz", "source.iso"] {
                std::fs::write(folder.join(name), b"fixture").unwrap();
            }
            install_from(
                media,
                &RhelRepositories::default(),
                &format!(
                    "INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                     VALUES('opensuse','16','16.1','amd64','iso_extract',1,'downloaded');{extra}"
                ),
                &[("image", "opensuse-16.1"), ("disk", disk)],
            )
        };
        let (status, page) = install(
            r#"UPDATE machines SET inventory_json=json_patch(inventory_json,'{"inventory":{"secure_boot":true}}');"#,
            "/dev/sda:DEMO-01",
        );
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("Secure Boot est actif"), "{page}");
        let (status, page) = install(
            r#"UPDATE machines SET inventory_json=json_set(inventory_json,'$.disks',json('[{"name":"sda","size_bytes":137438953472}]'));"#,
            "/dev/sda:137438953472",
        );
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("numéro de série ou un WWID"), "{page}");
        assert_eq!(install("", "/dev/sda:DEMO-01").0, StatusCode::SEE_OTHER);
    }

    #[test]
    fn secure_boot_only_accepts_a_kernel_signed_by_this_server() {
        const SECURE_BOOT: &str = r#"
            INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
              VALUES('ubuntu','noble','24.04.4','amd64','iso_extract',1,'downloaded');
            UPDATE machines SET inventory_json=json_patch(inventory_json,'{"inventory":{"secure_boot":true}}');"#;
        let digest = "a".repeat(64);
        let rhel = format!("rhel9-{digest}");
        let rhel_kernel = format!("media/rhel9/{digest}/images/pxeboot/vmlinuz");
        let account: &[(&str, &str)] = &[];
        let root: &[(&str, &str)] = &[
            ("hostname", "pve-01.example.test"),
            ("login", "-"),
            ("proxmox_email", "admin@example.test"),
        ];
        for (image, kernel, fields, remedy) in [
            ("ubuntu-24.04.4", "netboot/ubuntu/24.04.4/amd64/linux", account, "Relancez son téléchargement"),
            ("proxmox-9.2-1", "netboot/proxmox/9.2-1/amd64/linux", root, "Sélectionnez de nouveau"),
            (rhel.as_str(), rhel_kernel.as_str(), account, "Préparez de nouveau ce DVD"),
        ] {
            for (signature, accepted) in [("", false), ("autre-certificat", false), (CERTIFICATE, true)] {
                let media = Media::new();
                let kernel = media.0.join(kernel);
                let folder = kernel.parent().unwrap();
                std::fs::create_dir_all(folder).unwrap();
                for name in ["initrd.gz", "source.iso", ".managed-answer"] {
                    std::fs::write(folder.join(name), b"fixture").unwrap();
                }
                std::fs::write(&kernel, format!("noyau {signature}")).unwrap();
                let fields = [&[("image", image)][..], fields].concat();
                let (status, page) = install_from(media, &RhelRepositories::default(), SECURE_BOOT, &fields);
                let case = format!("{image}, signature={signature:?}");
                if accepted {
                    assert_eq!(status, StatusCode::SEE_OTHER, "{case}: {page}");
                } else {
                    assert_eq!(status, StatusCode::CONFLICT, "{case}: {page}");
                    assert!(page.contains("Secure Boot est actif") && page.contains(remedy), "{case}: {page}");
                }
            }
        }
        let external = RhelRepositories {
            amd64: "http://192.0.2.99/rhel/9/".parse().ok(),
            arm64: None,
        };
        let scheduled = |seed| install_from(Media::new(), &external, seed, &[("image", "rhel9")]);
        let (status, page) = scheduled(SECURE_BOOT);
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains("Il vient d’un dépôt externe"), "{page}");
        assert_eq!(scheduled("").0, StatusCode::SEE_OTHER);
    }
}
