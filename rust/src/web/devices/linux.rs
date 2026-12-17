// SPDX-License-Identifier: LGPL-3.0-only

use super::{readiness, record_plan, Device};
use crate::{
    connect, deployment_model,
    linux_install::{Plan, Source},
    preseed, pxe,
    web::{
        admin::escape,
        linux_boot::{self, Entry, RhelRepositories},
        plain,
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

fn serial_disks(device: &Device) -> impl Iterator<Item = (String, String)> {
    device.disks().filter_map(|(path, serial, identity)| {
        (identity["kind"] == "serial"
            && serial
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
        .then_some((path, serial))
    })
}

fn selector(entry: &Entry) -> String {
    match &entry.source {
        Source::Ubuntu(version) => format!("ubuntu-{version}"),
        Source::Proxmox(version) => format!("proxmox-{version}"),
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

pub(super) fn identity(entry: &Entry) -> (&str, &str) {
    let system = match &entry.source {
        Source::Ubuntu(_) => "ubuntu",
        Source::Proxmox(_) => "proxmox",
        Source::Rpm { distro, .. } => distro,
        Source::Rhel9(_) => "rhel",
    };
    (system, &entry.version)
}

fn compatible(entry: &Entry, system: &str, version: &str) -> bool {
    let (entry_system, entry_version) = identity(entry);
    entry_system == system && (version.is_empty() || version == entry_version)
}

fn form(
    db: &Connection,
    root: &Path,
    repositories: &RhelRepositories,
    id: i64,
    device: &Device,
    system: &str,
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
    entries.retain(|entry| system.is_empty() || compatible(entry, system, ""));
    let disks: Vec<_> = serial_disks(device).collect();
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
    write!(
        html,
        r#"
<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/install/linux">
<input type="hidden" name="system" value="{system}">
<label>Modèle d’installation <select name="preset" data-deploy-preset><option value="">Saisir les paramètres pour cette cible</option>"#
    )?;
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
                html,
                r#"<option value="{}" data-system=""#,
                row.get::<_, i64>(0)?
            )?;
            escape(&mut html, &model_system);
            html.push_str(r#"" data-version=""#);
            escape(&mut html, &version);
            html.push_str(r#"">"#);
            escape(&mut html, &row.get::<_, String>(1)?);
            html.push_str("</option>");
        }
    }
    html.push_str(r#"</select></label>
<label>Image <select name="image" data-deploy-image required><option value="" selected disabled>Choisir</option>"#);
    for entry in entries {
        let (entry_system, entry_version) = identity(&entry);
        write!(
            html,
            r#"<option value="{}" data-system=""#,
            selector(&entry)
        )?;
        escape(&mut html, entry_system);
        html.push_str(r#"" data-version=""#);
        escape(&mut html, entry_version);
        html.push_str(r#"">"#);
        escape(&mut html, &entry.title);
        html.push_str("</option>");
    }
    html.push_str("</select></label>");
    super::image_recovery(&mut html, system)?;
    html.push_str(r#"<label>Disque cible <select name="disk" data-erase-disk required><option value="" selected disabled>Choisir</option>"#);
    for (path, serial) in disks {
        html.push_str("<option value=\"");
        escape(&mut html, &format!("{path}:{serial}"));
        html.push_str("\">");
        escape(&mut html, &format!("{path} · {serial}"));
        html.push_str("</option>");
    }
    html.push_str(r#"</select></label><label>Nom d’hôte <input name="hostname" required maxlength="253" value=""#);
    escape(&mut html, &device.hostname);
    html.push_str(
        r#""></label><fieldset data-deploy-manual><legend>Paramètres sans modèle</legend>"#,
    );
    if system != "proxmox" {
        html.push_str(
            r#"<label>Compte administrateur Linux <input name="login" maxlength="32"></label>"#,
        );
    }
    if matches!(system, "" | "proxmox") {
        html.push_str(r#"<p>Pour Proxmox VE, indiquez un nom DNS complet. Le compte est root.</p>
<label>Adresse e-mail Proxmox VE <input name="proxmox_email" type="email" maxlength="254"></label>"#);
    }
    html.push_str(r#"<label>Mot de passe <input name="password" type="password" autocomplete="new-password" minlength="12" maxlength="128"></label>
<label>Confirmer le mot de passe <input name="password_confirm" type="password" autocomplete="new-password"></label></fieldset>"#);
    super::erasure_consent(&mut html, device, "du disque cible", &super::Draft::default());
    write!(
        html,
        r#"<div class="form-actions"><button class="button--danger"{}>Programmer l’installation</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#,
        readiness::disabled(&blockers)
    )?;
    Ok(page(ConsoleSection::Devices, &title, &html))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(default)]
    system: String,
    #[serde(default)]
    preset: String,
    image: String,
    disk: String,
    hostname: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    proxmox_email: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    password_confirm: String,
    confirm: String,
    #[serde(default)]
    replace_image: String,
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
    let missing = || plain(StatusCode::NOT_FOUND, "Appareil introuvable\n");
    let unavailable = || {
        plain(
            StatusCode::CONFLICT,
            "Inventaire UEFI, disque ou image Linux indisponibles\n",
        )
    };
    let invalid = || {
        plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Nom, compte ou confirmation invalide\n",
        )
    };
    let Some(device) = Device::get(read, id)? else {
        return Ok(missing());
    };
    if !supports(&device) {
        return Ok(unavailable());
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
            return Ok(unavailable());
        }
        return form(read, root, repositories, id, &device, system);
    };
    let Some(input) = selection(input) else {
        return Ok(invalid());
    };
    let hostname = input.hostname.trim().to_ascii_lowercase();
    if input.confirm != "yes" {
        return Ok(invalid());
    }
    let preset = if input.preset.is_empty() {
        None
    } else if let Ok(id) = input.preset.parse::<i64>() {
        Some(id)
    } else {
        return Ok(invalid());
    };
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(missing());
    };
    if !supports(&device) {
        return Ok(unavailable());
    }
    let blockers = readiness::device(&tx, id, &device, None)?;
    if !blockers.is_empty() {
        return Ok(readiness::refused(id, &blockers)?);
    }
    let arch = device.arch.as_deref().unwrap_or_default();
    let Some(boot_mac) = device.inventory["boot_mac"]
        .as_str()
        .and_then(pxe::normalize_mac)
    else {
        return Ok(unavailable());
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
        return Ok(plain(
            StatusCode::CONFLICT,
            "Relancez l’inventaire sur le sous-réseau PXE avant de programmer l’installation.\n",
        ));
    };
    let Some((disk, serial)) =
        serial_disks(&device).find(|(path, serial)| input.disk == format!("{path}:{serial}"))
    else {
        return Ok(unavailable());
    };
    let available = linux_boot::available(&tx, root, repositories, arch, "127.0.0.1")?;
    let Some(entry) = available.iter().find(|entry| selector(entry) == input.image) else {
        return super::missing_image(&input.system, "Le média sélectionné n’est plus disponible. Récupérez-le ou choisissez un autre média prêt.");
    };
    let (distro, version) = identity(entry);
    if !input.system.is_empty() && input.system != distro {
        return Ok(invalid());
    }
    let (login, hash, email) = if let Some(preset) = preset {
        let record = tx.query_row(
            "SELECT distro,COALESCE(version_full,''),admin_user_login,COALESCE(admin_user_pwhash,''),advanced_config_json
             FROM presets WHERE id=?1 AND variant=?2",
            params![preset, deployment_model::VARIANT],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?)),
        ).optional()?;
        let Some((system, version, login, hash, config)) = record else {
            return Ok(unavailable());
        };
        let advanced = config
            .and_then(|config| serde_json::from_str::<Value>(&config).ok())
            .unwrap_or_default();
        let replacement = input.replace_image == "yes"
            && system == distro
            && !available.iter().any(|candidate| compatible(candidate, &system, &version));
        if (!compatible(entry, &system, &version) && !replacement)
            || !deployment_model::valid(&system, &login, &hash, &version, &advanced)
        {
            return super::missing_image(&system, "Le modèle ne correspond pas au média sélectionné. Récupérez son image ou choisissez explicitement une image de remplacement.");

        }
        (
            login,
            hash,
            advanced["deployment"]["proxmox_email"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    } else {
        if !(12..=128).contains(&input.password.len())
            || input.password.chars().any(char::is_control)
            || input.password != input.password_confirm
        {
            return Ok(invalid());
        }
        let login = if distro == "proxmox" {
            "root".into()
        } else {
            input.login
        };
        let hash = preseed::hash_installation_password(&input.password)?;
        (login, hash, input.proxmox_email.trim().to_ascii_lowercase())
    };
    let plan = Plan {
        source: entry.source.clone(),
        arch: arch.into(),
        boot_mac,
        client,
        disk,
        serial,
        hostname,
        login,
        password_hash: hash,
        proxmox_email: email,
    };
    if !plan.valid() {
        return Ok(invalid());
    }
    let snapshot = json!({"distro": distro, "version_full": version, "hostname": plan.hostname,
                          "network_mode": "dhcp", "linux_deployment": plan});
    let action = record_plan(&tx, id, username, preset, snapshot, None)?;
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}")))
}
