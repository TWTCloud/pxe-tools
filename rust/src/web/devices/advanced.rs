// SPDX-License-Identifier: LGPL-3.0-only

use super::{escape, page, readiness, record_plan, redirect, Device, ErrorBox, Reply};
use crate::web::{preset_ansible, ui::ConsoleSection};
use crate::{connect, install, migrations, preseed, pxe};
use hyper::StatusCode;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    net::Ipv4Addr,
    path::Path,
};

pub(super) enum Route {
    Form,
    Review,
}

const MODELS: &str =
    "distro='debian' AND variant='debian' AND partition_mode IN ('custom','default')
    AND (COALESCE(admin_user_pwhash,'')<>'' OR COALESCE(admin_user_pubkeys,'')<>'')";

#[derive(serde::Deserialize)]
struct Selection {
    preset: i64,
    image: i64,
    hostname: String,
    #[serde(default)]
    disk: String,
    #[serde(flatten)]
    ansible: preset_ansible::Override,
    #[serde(default)]
    review: String,
    #[serde(default)]
    confirm: String,
    #[serde(default)]
    replace_image: String,
    #[serde(default)]
    erase: String,
}

pub(super) fn form(
    db: &Connection,
    id: i64,
    device: &Device,
    can_ansible: bool,
) -> Result<Reply, ErrorBox> {
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(readiness::refused(id, &[readiness::architecture(id)])?);
    };
    let mut blockers = readiness::device(db, id, device, None)?;
    let mut images = String::new();
    super::image_options(db, &mut images, arch)?;
    if images.is_empty() {
        blockers.push(readiness::debian_image(arch));
    }
    let mut models = String::new();
    super::debian_model_options(db, &mut models, MODELS)?;
    if models.is_empty() {
        blockers.push(readiness::debian_model(false));
    }
    let mut html = String::new();
    readiness::notice(&mut html, &blockers)?;
    write!(
        html,
        r#"<form class="panel form-stack panel--form" method="post" action="/admin/inventaire/{id}/install-preview">
<div class="field"><label for="review-hostname">Nom d’hôte</label><input id="review-hostname" name="hostname" required maxlength="63" value=""#
    )?;
    escape(&mut html, &device.hostname);
    html.push_str(
        r#""></div>
<div class="field"><label for="review-image">Image Debian</label><select id="review-image" name="image" data-deploy-image required><option value="">Sélectionner</option>"#,
    );
    html.push_str(&images);
    html.push_str(r#"</select></div><div class="field"><label for="review-preset">Modèle Debian</label><select id="review-preset" name="preset" data-deploy-preset required><option value="">Sélectionner</option>"#);
    html.push_str(&models);
    html.push_str("</select></div>");
    super::image_recovery(&mut html, "debian")?;
    html.push_str(r#"<div class="field"><label for="review-disk">Disque pour le LVM guidé</label>
<select id="review-disk" name="disk"><option value="">Utiliser les disques de la recette</option>"#);
    for (path, serial, _) in device.disks() {
        write!(html, r#"<option value=""#)?;
        escape(&mut html, &format!("{path}:{serial}"));
        html.push_str(r#"">"#);
        escape(&mut html, &format!("{path} · {serial}"));
        html.push_str("</option>");
    }
    html.push_str("</select><small>Sélectionnez un disque pour un modèle en LVM guidé. Une recette personnalisée fixe ses propres disques.</small></div>");
    if can_ansible {
        preset_ansible::deployment(db, &mut html, |_| "")?;
    }
    write!(
        html,
        "<button{}>Vérifier l’installation</button></form>",
        readiness::disabled(&blockers)
    )?;
    Ok(page(
        ConsoleSection::Devices,
        "Installation Debian avancée",
        &html,
    ))
}

pub(super) fn submit(
    route: &Route,
    path: &Path,
    id: i64,
    data: &[u8],
    username: &str,
    can_ansible: bool,
) -> Result<Reply, ErrorBox> {
    let Some(selection) = selection(data) else {
        return Ok(rejected(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Formulaire de partition invalide",
        ));
    };
    let hostname = selection.hostname.trim().to_ascii_lowercase();
    if !super::valid_hostname(&hostname)
        || matches!(route, Route::Form)
            && (selection.confirm != "yes" || selection.review.len() != 64)
        || matches!(route, Route::Review)
            && (!selection.confirm.is_empty()
                || !selection.review.is_empty()
                || !selection.erase.is_empty())
    {
        return Ok(rejected(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Nom d’hôte ou confirmation invalide",
        ));
    }

    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(rejected(StatusCode::NOT_FOUND, "Appareil introuvable"));
    };
    let blockers = readiness::device(&tx, id, &device, None)?;
    if !blockers.is_empty() {
        return Ok(readiness::refused(id, &blockers)?);
    }
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(readiness::refused(id, &[readiness::architecture(id)])?);
    };
    let Some((series, version)) = super::image_version(&tx, selection.image, arch)? else {
        return super::missing_image("debian", "L’image sélectionnée n’est plus disponible pour cet appareil.");
    };
    if !super::debian_model_matches(&tx, selection.preset, MODELS, &series, &version, arch, selection.replace_image == "yes")? {
        return super::missing_image("debian", "Le modèle ne correspond pas à cette image. Récupérez son image ou choisissez une image de remplacement lorsque celle du modèle est indisponible.");
    }
    let Some(mut snapshot) = migrations::snapshot_for_preset(&tx, selection.preset)? else {
        return Ok(rejected(StatusCode::NOT_FOUND, "Modèle introuvable"));
    };
    let review = if snapshot["partition_mode"] == "custom" {
        let Ok((plan, review)) = bind(&device, &snapshot) else {
            return Ok(rejected(
                StatusCode::CONFLICT,
                "Les disques, leur capacité ou le firmware ne correspondent pas au modèle",
            ));
        };
        snapshot["partition_custom_json"] = json!(plan.to_string());
        review
    } else {
        let Some((disk, serial, identity)) = device
            .disks()
            .find(|(path, serial, _)| selection.disk == format!("{path}:{serial}"))
        else {
            return Ok(rejected(
                StatusCode::CONFLICT,
                "Sélectionnez un disque vérifié pour le LVM guidé",
            ));
        };
        let capacity = pxe::array_values(&device.inventory["disks"])
            .find_map(|entry| {
                let name = entry["name"].as_str()?;
                (disk.trim_start_matches("/dev/") == name.trim_start_matches("/dev/")).then(|| {
                    migrations::integer(&entry["size_bytes"]).unwrap_or_default() / 1_000_000
                })
            })
            .unwrap_or_default();
        snapshot["system_disk_path"] = json!(disk);
        snapshot["system_disk_identity"] = identity;
        vec![(disk, serial, capacity)]
    };
    if !bind_network(&tx, &device, &mut snapshot["network"])? {
        return Ok(rejected(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Vérifiez le plan IPv4 et la correspondance des interfaces réseau du modèle",
        ));
    }
    if !super::valid_install_account(&snapshot) {
        return Ok(rejected(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Compte d’installation du modèle invalide",
        ));
    }
    if let Err(reason) = selection.ansible.apply(&tx, &mut snapshot, can_ansible) {
        return Ok(rejected(
            StatusCode::UNPROCESSABLE_ENTITY,
            &reason.to_string(),
        ));
    }
    let Some(wipe) = wipe_targets(&device, &snapshot) else {
        return Ok(rejected(
            StatusCode::CONFLICT,
            "Les disques à effacer ou leurs identités ne correspondent pas au modèle",
        ));
    };
    let candidate = install::machine(&tx, &device.mac, false)?.ok_or("Missing device for plan")?;
    if snapshot["root_login_mode"] != "disabled"
        && !candidate
            .root_hash
            .as_deref()
            .is_some_and(|hash| hash.starts_with('$') && preseed::sanitized_hash(hash).is_some())
    {
        return Ok(rejected(StatusCode::UNPROCESSABLE_ENTITY, "Ce modèle autorise root, mais aucun mot de passe root n’est enregistré pour cet appareil. Désactivez l’accès root dans le modèle pour installer avec le compte administrateur."));
    }
    snapshot["hostname"] = json!(hostname);
    snapshot["codename"] = json!(series);
    snapshot["version_full"] = json!(version);
    snapshot["review_boot_mode"] = device.inventory["inventory"]["boot_mode"].clone();
    if let Err(reason) = preseed::validate_plan(&tx, &candidate, &snapshot)? {
        return Ok(rejected(StatusCode::UNPROCESSABLE_ENTITY, reason));
    }
    let source_digest = match super::approved_sources::selected(&tx, &snapshot) {
        Ok(source) => source.as_deref().map(super::approved_sources::fingerprint),
        Err(_) => return Ok(rejected(StatusCode::CONFLICT, "Reçu des sources Ansible indisponible ou invalide.")),
    };
    let mut review_plan = json!({
        "machine":id,"model":selection.preset,"image":selection.image,"snapshot":snapshot,
        "targets":review,"erase":wipe,
    });
    if let Some(digest) = &source_digest {
        review_plan["ansible_source"] = json!(digest);
    }
    let fingerprint = super::review_fingerprint(review_plan)?;
    match route {
        Route::Review => {
            let mut html = String::from(
                r#"<section class="panel"><h2>Système à installer</h2><dl class="wizard-summary"><dt>Média</dt><dd>Debian "#,
            );
            escape(&mut html, &version);
            html.push_str(" · ");
            escape(&mut html, &series);
            write!(html, " · {arch}</dd><dt>Nom d’hôte</dt><dd>")?;
            escape(&mut html, &hostname);
            html.push_str("</dd><dt>Compte installé</dt><dd>");
            escape(
                &mut html,
                snapshot["admin_user_login"].as_str().unwrap_or_default(),
            );
            html.push_str("</dd></dl></section><h2>Disques cibles</h2><p>Toutes les données de ces disques seront effacées au prochain démarrage PXE.</p><ul>");
            for (disk, serial, capacity) in review {
                html.push_str("<li>");
                escape(&mut html, &disk);
                html.push_str(" · ");
                escape(&mut html, &serial);
                write!(html, " · {capacity} Mo</li>")?;
            }
            html.push_str("</ul>");
            network_review(&snapshot["network"], &mut html);
            if let Some(role) = snapshot["ansible_role"]
                .as_str()
                .filter(|role| !role.is_empty())
            {
                html.push_str("<h2>Provisionnement Ansible</h2><p>Playbook · ");
                escape(&mut html, role);
                html.push_str("</p>");
            }

            if let Some(digest) = &source_digest {
                write!(html, "<p>Sources Ansible approuvées · SHA-256 <code>{digest}</code></p>")?;
            }

            if !wipe.is_empty() {
                html.push_str("<h2>Disques à effacer avant l’installation</h2><ul>");
                for target in &wipe {
                    html.push_str("<li>");
                    escape(&mut html, target["name"].as_str().unwrap_or_default());
                    html.push_str(" · ");
                    escape(
                        &mut html,
                        target["identity"]["value"].as_str().unwrap_or_default(),
                    );
                    html.push_str(if target["mode"] == "full" {
                        " · effacement complet</li>"
                    } else {
                        " · effacement partiel</li>"
                    });
                }
                html.push_str("</ul>");
            }
            let preset = selection.preset;
            let image = selection.image;
            write!(
                html,
                r#"<form class="form-stack" method="post" action="/admin/inventaire/{id}/install/advanced">
<input type="hidden" name="preset" value="{preset}"><input type="hidden" name="image" value="{image}">
<input type="hidden" name="review" value="{fingerprint}"><input type="hidden" name="hostname" value="{hostname}">"#
            )?;
            super::erasure_consent(&mut html, &device, "des disques indiqués", &super::Draft::default());
            if selection.replace_image == "yes" {
                html.push_str(r#"<input type="hidden" name="replace_image" value="yes">"#);
            }
            if !selection.disk.is_empty() {
                html.push_str(r#"<input type="hidden" name="disk" value=""#);
                escape(&mut html, &selection.disk);
                html.push_str(r#"">"#);
            }
            selection.ansible.hidden_fields(&mut html)?;
            if !wipe.is_empty() {
                html.push_str(r#"<p><label>Saisissez EFFACER pour confirmer le pré-effacement <input name="erase" autocomplete="off" required></label></p>"#);
            }
            write!(
                html,
                r#"<div class="form-actions"><button class="button--danger">Programmer l’installation</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#
            )?;
            Ok(page(
                ConsoleSection::Devices,
                "Vérifier la partition Debian",
                &html,
            ))
        }
        Route::Form => {
            if selection.review != fingerprint {
                return Ok(rejected(
                    StatusCode::CONFLICT,
                    "Le modèle, l’image ou l’inventaire a changé depuis la vérification",
                ));
            }
            let action = if wipe.is_empty() {
                record_plan(&tx, id, username, Some(selection.preset), snapshot, None)?
            } else {
                if selection.erase != "EFFACER" {
                    return Ok(rejected(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "Confirmez l’effacement des disques affichés",
                    ));
                }
                super::record_reinstall(
                    &tx,
                    id,
                    username,
                    selection.preset,
                    snapshot,
                    &device.status,
                    &wipe,
                )?
            };
            tx.commit()?;
            Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}")))
        }
    }
}

fn selection(data: &[u8]) -> Option<Selection> {
    let mut fields = Map::new();
    for (name, value) in form_urlencoded::parse(data) {
        let value = match name.as_ref() {
            "preset" | "image" => json!(value.parse::<i64>().ok().filter(|id| *id > 0)?),
            "hostname" | "review" | "confirm" | "erase" | "disk" | "replace_image" => json!(value),
            key if preset_ansible::Override::accepts(key) => json!(value),
            _ => return None,
        };
        if fields.insert(name.into_owned(), value).is_some() {
            return None;
        }
    }
    serde_json::from_value(Value::Object(fields)).ok()
}

pub(super) type VerifiedDisks = Vec<(String, String, i64)>;

pub(super) fn bind(device: &Device, snapshot: &Value) -> Result<(Value, VerifiedDisks), ErrorBox> {
    if !matches!(
        device.inventory["inventory"]["boot_mode"].as_str(),
        Some("BIOS" | "UEFI")
    ) {
        return Err("Unknown client firmware".into());
    }
    let mut plan: Value = serde_json::from_str(
        snapshot["partition_custom_json"]
            .as_str()
            .ok_or("Missing recipe")?,
    )?;
    let targets = plan["target_disks"]
        .as_array()
        .filter(|paths| !paths.is_empty())
        .ok_or("Missing target disks")?;
    let inventory: Vec<_> = device.disks().collect();
    let mut identities = Map::new();
    let mut review = Vec::new();
    for path in targets {
        let path = path.as_str().ok_or("Invalid target disk")?;
        let mut matches = inventory.iter().filter(|(name, _, _)| name == path);
        let (_, serial, identity) = matches.next().ok_or("Missing target identity")?;
        let mut disks = pxe::array_values(&device.inventory["disks"]).filter(|disk| {
            disk["name"]
                .as_str()
                .is_some_and(|name| name == path || path.strip_prefix("/dev/") == Some(name))
        });
        let disk = disks.next().ok_or("Missing target capacity")?;
        if matches.next().is_some() || disks.next().is_some() {
            return Err("Ambiguous target disk".into());
        }
        let capacity = migrations::integer(&disk["size_bytes"])
            .filter(|bytes| *bytes > 0)
            .ok_or("Unknown target capacity")?
            / 1_000_000;
        let recipe = pxe::array_values(&plan["disks"])
            .find(|disk| disk["path"] == path)
            .ok_or("Missing disk recipe")?;
        let reserved = pxe::array_values(&recipe["partitions"])
            .try_fold(0_i64, |total, part| {
                if crate::php_truthy(&part["fill"]) {
                    Some(total)
                } else {
                    total.checked_add(migrations::integer(&part["size_mb"])?)
                }
            })
            .ok_or("Invalid partition capacity")?;
        if capacity <= reserved
            || identities
                .insert(path.to_owned(), identity.clone())
                .is_some()
        {
            return Err("Insufficient capacity or ambiguous disk".into());
        }
        review.push((path.to_owned(), serial.clone(), capacity));
    }
    plan["target_disk_identities"] = Value::Object(identities);
    Ok((plan, review))
}

pub(super) fn wipe_targets(device: &Device, snapshot: &Value) -> Option<Vec<Value>> {
    let legacy = snapshot["pre_wipe_mode"]
        .as_str()
        .unwrap_or_default()
        .trim();
    let modern = snapshot["pre_wipe_mode_json"]
        .as_str()
        .unwrap_or_default()
        .trim();
    let spec = if modern.is_empty() { legacy } else { modern };
    let configured: HashMap<String, String> = match spec {
        "" | "none" | "aucun" | "[]" | "{}" => return Some(Vec::new()),
        "full" | "partial" => HashMap::from([("*".to_owned(), spec.to_owned())]),
        raw => serde_json::from_str(raw).ok()?,
    };
    let choices: Vec<_> = device.disks().collect();
    let mut modes = HashMap::new();
    for (name, mode) in configured {
        if !matches!(mode.as_str(), "full" | "partial" | "none" | "aucun") {
            return None;
        }
        let path = if name == "*" || name.starts_with("/dev/") {
            name
        } else {
            format!("/dev/{name}")
        };
        if !matches!(mode.as_str(), "none" | "aucun")
            && path != "*"
            && !choices.iter().any(|(present, _, _)| present == &path)
        {
            return None;
        }
        if modes.insert(path, mode).is_some() {
            return None;
        }
    }
    let fallback = modes.get("*").map(String::as_str).unwrap_or("aucun");
    let constraints = &snapshot["disk_target_constraints"];
    let required = pxe::array_values(constraints).next();
    let mut targets = Vec::new();
    for inventory in pxe::array_values(&device.inventory["disks"]) {
        let name = inventory["name"].as_str()?;
        let path = if name.starts_with("/dev/") {
            name.to_owned()
        } else {
            format!("/dev/{name}")
        };
        let mode = modes.get(&path).map(String::as_str).unwrap_or(fallback);
        if !matches!(mode, "partial" | "full") {
            continue;
        }
        let (_, value, _) = choices
            .iter()
            .find(|(candidate, _, _)| candidate == &path)?;
        let (name, proof) = device.serial_target(&format!("{path}:{value}"))?;
        if required.is_some_and(|entry| {
            crate::disk_identity::serial(entry).as_deref() != Some(value.as_str())
        }) {
            return None;
        }
        targets.push(json!({"name":name,"mode":mode,"identity":proof}));
    }
    Some(targets)
}

pub(super) fn bind_network(
    db: &Connection,
    device: &Device,
    plan: &mut Value,
) -> rusqlite::Result<bool> {
    let Some(primary) = plan["primary"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
    else {
        return Ok(false);
    };
    let Some(interfaces) = plan["interfaces"].as_array_mut() else {
        return Ok(false);
    };
    if primary >= interfaces.len()
        || !matches!(
            interfaces[primary]["mode"].as_str(),
            Some("dhcp" | "static")
        )
    {
        return Ok(false);
    }
    let inventory: Vec<_> = pxe::array_values(&device.inventory["interfaces"])
        .map(|nic| nic["mac"].as_str().and_then(pxe::normalize_mac))
        .collect();
    let boot_mac = device.inventory["boot_mac"]
        .as_str()
        .and_then(pxe::normalize_mac)
        .unwrap_or_else(|| device.mac.clone());
    let bond = &interfaces[primary]["bond"];
    let installer = if let Some(group) = bond["name"].as_str() {
        let Some(master) = interfaces
            .iter()
            .position(|iface| iface["bond"]["name"] == group && iface["bond"]["role"] == "master")
        else {
            return Ok(false);
        };
        master
    } else {
        primary
    };
    let mut addresses = HashSet::new();
    for (index, interface) in interfaces.iter_mut().enumerate() {
        if interface["mode"] == "disabled" && interface["bond"].is_null() {
            continue;
        }
        if interface["mode"] == "static" {
            let settings = &interface["static"];
            let Some((address, cidr, gateway)) = static_network(settings) else {
                return Ok(false);
            };
            if !addresses.insert(address)
                || index == installer
                    && !super::static_pxe_address(db, address, cidr, Some(gateway))?
            {
                return Ok(false);
            }
        }
        let expected = match interface["match_by"].as_str() {
            Some("primary") if index == primary => {
                // Legacy DHCP profiles without interface inventory allow d-i auto selection.
                if inventory.is_empty()
                    && interface["mode"] == "dhcp"
                    && interface["bond"].is_null()
                {
                    continue;
                }
                Some(boot_mac.clone())
            }
            Some("mac") => interface["match"]["mac"]
                .as_str()
                .and_then(pxe::normalize_mac),
            Some("index") => interface["index"]
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .and_then(|index| inventory.get(index))
                .cloned()
                .flatten(),
            _ => return Ok(false),
        };
        let Some(mac) = expected.filter(|mac| {
            inventory
                .iter()
                .flatten()
                .filter(|known| *known == mac)
                .count()
                == 1
        }) else {
            return Ok(false);
        };
        interface["match_by"] = json!("mac");
        interface["match"] = json!({"mac":mac});
    }
    Ok(true)
}

fn static_network(settings: &Value) -> Option<(Ipv4Addr, u8, Ipv4Addr)> {
    let address = settings["ip"].as_str()?.parse().ok()?;
    let prefix = migrations::integer(&settings["cidr"])
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| (1..=32).contains(value))?;
    let gateway = settings["gateway"].as_str()?.parse().ok()?;
    let dns = migrations::dns_list(&settings["dns"]);
    if !super::static_ipv4_host(address, address, prefix)
        || gateway == address
        || !super::static_ipv4_host(gateway, address, prefix)
        || dns.is_empty()
        || dns.iter().any(|value| value.parse::<Ipv4Addr>().is_err())
    {
        return None;
    }
    Some((address, prefix, gateway))
}

pub(super) fn network_review(plan: &Value, html: &mut String) {
    html.push_str("<h2>Réseau de l’appareil</h2><ul>");
    for interface in pxe::array_values(&plan["interfaces"]) {
        html.push_str("<li>");
        let nic = interface["match"]["mac"]
            .as_str()
            .unwrap_or("Interface PXE");
        escape(html, nic);
        html.push_str(" · ");
        match interface["mode"].as_str() {
            Some("static") => {
                if let Some((address, prefix, gateway)) = static_network(&interface["static"]) {
                    escape(html, &format!("{address}/{prefix} · Passerelle {gateway}"));
                }
            }
            Some("disabled") => html.push_str("Désactivée"),
            _ => html.push_str("DHCP"),
        }
        if let Some(vlan) = interface["vlan"]["id"].as_u64() {
            let _ = write!(html, " · VLAN {vlan}");
        }
        html.push_str("</li>");
    }
    html.push_str("</ul>");
}

pub(super) fn rejected(status: StatusCode, message: &str) -> Reply {
    let mut html = String::from(r#"<section class="panel" role="alert"><p>"#);
    escape(&mut html, message);
    html.push_str("</p><p>Revenez au formulaire avec le bouton Précédent pour reprendre votre saisie.</p></section>");
    let mut response = page(
        ConsoleSection::Devices,
        "Installation Debian à vérifier",
        &html,
    );
    *response.status_mut() = status;
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_comes_from_the_model_and_belongs_to_the_review() {
        let baseline = "preset=1&image=1&hostname=srv-demo";
        assert!(selection(baseline.as_bytes()).is_some());
        for field in ["admin_user_login", "admin_user_pwhash", "admin_user_pubkeys"] {
            let form = format!("{baseline}&{field}=demo");
            assert!(selection(form.as_bytes()).is_none(), "{field}");
        }
        let fingerprint = |machine: i64, login: &str| {
            crate::web::devices::review_fingerprint(json!({
                "machine": machine, "model": 1, "snapshot": {"admin_user_login": login}
            }))
            .unwrap()
        };
        assert_ne!(fingerprint(7, "technique"), fingerprint(8, "technique"));
        assert_ne!(fingerprint(7, "technique"), fingerprint(7, "exploitant"));
    }
}
