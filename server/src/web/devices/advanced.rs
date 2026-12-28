// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    escape, manual, network, overrides, page, plain, readiness, recipe, record_plan, redirect,
    save_domain, saved, Device, Draft, ErrorBox, Overrides, Refusal, Reply, Saved, CONSENT,
    HOSTNAME_RULE,
};
use crate::web::{
    preset_ansible,
    ui::{copy_word, ConsoleSection},
};
use crate::{connect, install, migrations, preseed, pxe};
use hyper::StatusCode;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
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

// Un modèle sans mot de passe ni clé SSH convient : le mot de passe est alors demandé à la confirmation.
pub(super) const MODELS: &str =
    "distro='debian' AND variant='debian' AND partition_mode IN ('custom','default')";

#[derive(serde::Deserialize)]
struct Selection {
    // Absent : un partitionnement manuel parti de zéro.
    preset: Option<i64>,
    #[serde(default)]
    manual: String,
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
    #[serde(default)]
    start_now: String,
    #[serde(default)]
    root_password: String,
    #[serde(default)]
    root_password_confirm: String,
    #[serde(skip)]
    overrides: Overrides,
    #[serde(skip)]
    recipe: recipe::Choices,
    #[serde(skip)]
    layout: manual::Layout,
    #[serde(skip)]
    cards: network::Cards,
}

pub(super) fn form(
    db: &Connection,
    id: i64,
    device: &Device,
    can_ansible: bool,
    draft: &Draft,
) -> Result<Reply, ErrorBox> {
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(readiness::refused(id, &[readiness::architecture(id)])?);
    };
    let saved = Saved::get(db, id)?;
    let prefilled;
    let draft = match &saved {
        Some(saved) if draft.first_opening() => {
            prefilled = saved.prefill(db, device, arch)?;
            &prefilled
        }
        _ => draft,
    };
    let mut blockers = readiness::device(db, id, device, None)?;
    let mut images = String::new();
    super::image_options(db, &mut images, arch)?;
    draft.select(&mut images, "image");
    if images.is_empty() {
        blockers.push(readiness::debian_image(arch));
    }
    let mut models = saved.as_ref().map(Saved::option).unwrap_or_default();
    super::debian_model_options(db, &mut models, MODELS, |_, _| Ok(()))?;
    draft.select(&mut models, "preset");
    if models.is_empty() {
        blockers.push(readiness::debian_model(false));
    }
    let mut html = String::new();
    readiness::notice(&mut html, &blockers)?;
    draft.notice(&mut html);
    write!(
        html,
        r#"<p><a href="/admin/inventaire/{id}/install/partition">Partitionner à la main, avec ou sans modèle</a></p>"#
    )?;
    write!(
        html,
        r#"<form class="panel form-stack panel--form" method="post" action="/admin/inventaire/{id}/install-preview">
<div class="field"><label for="review-hostname">Nom d’hôte</label><input id="review-hostname" name="hostname" required maxlength="63" autocapitalize="none" spellcheck="false"{} value=""#,
        draft.attributes("hostname", "review-hostname-help")
    )?;
    escape(&mut html, draft.value("hostname", &device.hostname));
    html.push_str(r#"">"#);
    draft.problem(&mut html, "hostname");
    html.push_str(r#"<small id="review-hostname-help">Lettres sans accent, chiffres et tirets. Exemple : srv-web-01</small></div>"#);
    overrides::domain_field(&mut html, draft, device.domain.as_deref().unwrap_or_default())?;
    write!(
        html,
        r#"
<div class="field"><label for="review-image">Image Debian</label><select id="review-image" name="image" data-deploy-image{} required><option value="">Sélectionner</option>{images}</select>"#,
        draft.attributes("image", "")
    )?;
    draft.problem(&mut html, "image");
    write!(
        html,
        r#"</div><div class="field"><label for="review-preset">Modèle Debian</label><select id="review-preset" name="preset" data-deploy-preset{} required><option value="">Sélectionner</option>{models}</select>"#,
        draft.attributes("preset", "")
    )?;
    draft.problem(&mut html, "preset");
    if saved.is_some() {
        html.push_str(saved::HELP);
    }
    html.push_str("</div>");
    super::image_recovery(&mut html, "debian")?;
    write!(
        html,
        r#"<div class="field"><label for="review-disk">Disque pour le LVM guidé</label>
<select id="review-disk" name="disk"{}><option value="">Utiliser les disques de la recette</option>"#,
        draft.attributes("disk", "review-disk-help")
    )?;
    let mut disks = String::new();
    for (path, serial, _) in device.disks() {
        write!(disks, r#"<option value=""#)?;
        escape(&mut disks, &format!("{path}:{serial}"));
        disks.push_str(r#"">"#);
        escape(&mut disks, &device.disk_label(&path, &serial));
        disks.push_str("</option>");
    }
    draft.select(&mut disks, "disk");
    html.push_str(&disks);
    html.push_str("</select>");
    draft.problem(&mut html, "disk");
    html.push_str(r#"<small id="review-disk-help">Sélectionnez un disque pour un modèle en LVM guidé. Une recette RAID ou LVM désigne ses propres disques, proposés ci-dessous.</small></div>"#);
    recipe::fields(db, &mut html, device, draft, MODELS, saved.as_ref())?;
    network::fields(db, &mut html, device, draft, "Celui du modèle ou de la dernière configuration")?;
    overrides::fields(&mut html, draft, false, false)?;
    if can_ansible {
        preset_ansible::deployment(db, &mut html, |field| draft.value(field, ""))?;
    }
    write!(
        html,
        "<button{}>Vérifier l’installation</button></form>",
        readiness::disabled(&blockers)
    )?;
    let mut reply = page(
        ConsoleSection::Devices,
        "Installation Debian avancée",
        &html,
    );
    *reply.status_mut() = draft.status();
    Ok(reply)
}

fn unreadable(data: &[u8]) -> Refusal {
    let values: HashMap<_, _> = form_urlencoded::parse(data).collect();
    let manual = values.get("manual").is_some_and(|value| value == "yes");
    for (field, message) in [
        ("hostname", "Indiquez le nom d’hôte."),
        ("image", "Choisissez une image Debian."),
        ("preset", "Choisissez un modèle Debian."),
    ] {
        let value = values.get(field).map(|value| value.trim()).unwrap_or_default();
        if manual && field == "preset" && value.is_empty() {
            continue;
        }
        let lowest = match field {
            "image" => Some(1),
            "preset" => Some(saved::CHOICE),
            _ => None,
        };
        if value.is_empty() || lowest.is_some_and(|lowest| !value.parse::<i64>().is_ok_and(|id| id >= lowest)) {
            return Refusal::invalid(field, message);
        }
    }
    Refusal::invalid("", "Le formulaire n’a pas pu être lu. Vérifiez votre saisie.")
}

// Ce que la vérification établit avant tout écrit, pour les pages comme pour la console.
pub(super) struct Examined {
    selection: Selection,
    pub(super) hostname: String,
    pub(super) series: String,
    pub(super) version: String,
    pub(super) architecture: &'static str,
    preset: Option<i64>,
    pub(super) snapshot: Value,
    pub(super) targets: VerifiedDisks,
    pub(super) wipe: Vec<Value>,
    // Les disques qui perdent leurs données, nommés sur la confirmation.
    pub(super) erased: Vec<String>,
    pub(super) password_due: bool,
    // La carte principale n’est pas celle du démarrage PXE.
    other_primary: bool,
    // La réservation DHCP de l’appareil sera supprimée.
    releases: bool,
    pub(super) source: Option<String>,
    pub(super) fingerprint: String,
}

impl Examined {
    // Ce que le réglage des cartes change et que la liste du réseau ne dit pas.
    pub(super) fn network_notes(&self) -> Vec<&'static str> {
        [
            (self.selection.cards.per_card(), "Les cartes qui n’y figurent pas ne sont pas configurées."),
            (self.other_primary, "La carte principale n’est pas celle du démarrage PXE. L’installation passe par la carte de démarrage ; sa réservation DHCP, s’il y en a une, est conservée."),
            (self.releases, "La réservation DHCP de cet appareil sera supprimée : la carte de démarrage reçoit une adresse fixe."),
        ]
        .into_iter()
        .filter_map(|(applies, note)| applies.then_some(note))
        .collect()
    }

    // Une confirmation ne vaut que pour la vérification affichée.
    pub(super) fn stale(&self) -> Option<Refusal> {
        (self.selection.review != self.fingerprint).then(|| {
            Refusal::conflict(
                "",
                "Le modèle, l’image ou l’inventaire a changé depuis la vérification. Vérifiez de nouveau l’installation.",
            )
        })
    }
}

pub(super) fn is_manual(data: &[u8]) -> bool {
    form_urlencoded::parse(data).any(|(name, value)| name == "manual" && value == "yes")
}

pub(super) fn examine(
    route: &Route,
    tx: &Transaction<'_>,
    id: i64,
    device: &Device,
    data: &[u8],
    can_ansible: bool,
) -> Result<Result<Examined, Refusal>, ErrorBox> {
    let manual = is_manual(data);
    let Some(selection) = selection(data) else {
        return Ok(Err(unreadable(data)));
    };
    // Chaque formulaire n’envoie que ses champs.
    let foreign = if manual {
        !selection.disk.is_empty()
            || !selection.recipe.is_empty()
            || selection.preset == Some(saved::CHOICE)
    } else {
        !selection.layout.is_empty() || !selection.manual.is_empty()
    };
    if foreign || !manual && selection.preset.is_none() {
        return Ok(Err(unreadable(data)));
    }
    let hostname = selection.hostname.trim().to_ascii_lowercase();
    if !super::valid_hostname(&hostname) {
        return Ok(Err(Refusal::invalid("hostname", HOSTNAME_RULE)));
    }
    if crate::ansible_hosts::names_other_hosts(tx, &hostname)? {
        return Ok(Err(Refusal::invalid("hostname", crate::ansible_hosts::RULE)));
    }
    if matches!(route, Route::Form) && selection.review.len() != 64
        || matches!(route, Route::Review)
            && (!selection.confirm.is_empty()
                || !selection.review.is_empty()
                || !selection.erase.is_empty()
                || !selection.start_now.is_empty()
                || !selection.root_password.is_empty()
                || !selection.root_password_confirm.is_empty()
                || selection.overrides.has_password())
    {
        return Ok(Err(Refusal::invalid("", "Le formulaire n’a pas pu être lu. Vérifiez de nouveau l’installation.")));
    }
    if !readiness::device(tx, id, device, None)?.is_empty() {
        return Ok(Err(Refusal::conflict("", "")));
    }
    let arch = match device.arch.as_deref() {
        Some("amd64") => "amd64",
        Some("arm64") => "arm64",
        _ => return Ok(Err(Refusal::conflict("", readiness::architecture(id).reason))),
    };
    let Some((series, version)) = super::image_version(tx, selection.image, arch)? else {
        return Ok(Err(Refusal::conflict("image", "Cette image n’est plus disponible pour cet appareil. Choisissez une autre image.")));
    };
    let replace = selection.replace_image == "yes";
    let saved = if selection.preset == Some(saved::CHOICE) {
        let Some(saved) = Saved::get(tx, id)? else {
            return Ok(Err(Refusal::conflict("preset", "La dernière configuration de cet appareil ne peut plus être reprise. Choisissez un modèle.")));
        };
        Some(saved)
    } else {
        None
    };
    let matches = match (&saved, selection.preset) {
        (Some(saved), _) => super::image_matches(tx, (saved.series(), ""), (&series, &version), arch, replace)?,
        (None, Some(preset)) => super::debian_model_matches(tx, preset, MODELS, &series, &version, arch, replace)?,
        // Sans modèle, toute image Debian prête convient.
        (None, None) => true,
    };
    if !matches {
        return Ok(Err(Refusal::conflict("preset", "Ce modèle ne correspond pas à l’image choisie. Récupérez son image ou choisissez une image de remplacement lorsque celle du modèle est indisponible.")));
    }
    let preset = saved.as_ref().map(|saved| saved.preset).or(selection.preset);
    let snapshot = match (&saved, preset) {
        (Some(saved), _) => Some(saved.config.clone()),
        (None, Some(preset)) => migrations::snapshot_for_preset(tx, preset)?,
        (None, None) => Some(migrations::snapshot_without_preset()?),
    };
    let Some(mut snapshot) = snapshot else {
        return Ok(Err(Refusal::conflict("preset", "Ce modèle n’est plus disponible. Choisissez un autre modèle.")));
    };
    if let Err(refusal) = selection.overrides.apply(&mut snapshot, device.domain.as_deref()) {
        return Ok(Err(refusal));
    }
    if manual {
        if let Err(refusal) = selection.layout.apply(device, &mut snapshot) {
            return Ok(Err(refusal));
        }
    }
    let review = if snapshot["partition_mode"] == "custom" {
        if let Err(refusal) = selection.recipe.apply(device, &mut snapshot) {
            return Ok(Err(refusal));
        }
        let Ok((plan, review)) = bind(device, &snapshot) else {
            return Ok(Err(if manual {
                Refusal::conflict("partition_recipe", "Les disques, leur capacité ou le firmware de l’appareil ne permettent pas ce partitionnement.")
            } else {
                Refusal::conflict("preset", "Les disques, leur capacité ou le firmware de l’appareil ne correspondent pas à la recette de ce modèle.")
            }));
        };
        // Disks chosen here are an explicit decision, reviewed before anything is written.
        if selection.recipe.is_empty() && saved.as_ref().is_some_and(|saved| !saved.same_disks(&plan)) {
            return Ok(Err(Refusal::conflict("preset", "Les disques de l’appareil ne sont plus ceux de la dernière configuration. Choisissez un modèle.")));
        }
        snapshot["partition_custom_json"] = json!(plan.to_string());
        review
    } else {
        let Some((disk, serial, identity)) = device
            .disks()
            .find(|(path, serial, _)| selection.disk == format!("{path}:{serial}"))
        else {
            return Ok(Err(Refusal::conflict("disk", "Ce modèle utilise le LVM guidé. Choisissez le disque cible dans la liste.")));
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
        vec![(disk, device.identity_label(&serial).to_owned(), capacity)]
    };
    let other_primary = match selection.cards.apply(device, &mut snapshot) {
        Ok(other) => other,
        Err(refusal) => return Ok(Err(refusal)),
    };
    // Le réglage DHCP d’une seule carte, repris de la dernière configuration, n’a pas de plan à lier.
    let single_dhcp = snapshot["network"].is_null() && snapshot["network_mode"] == "dhcp";
    if !single_dhcp && !bind_network(tx, device, &mut snapshot["network"])? {
        return Ok(Err(if selection.cards.per_card() {
            Refusal::invalid("network_scope", "Une adresse fixe sur la carte de démarrage, quand elle est la principale, doit appartenir au réseau PXE, avec une autre adresse que le serveur. Chaque adresse fixe doit être différente.")
        } else {
            Refusal::invalid("preset", "Le plan IPv4 de ce modèle ou la correspondance de ses interfaces réseau ne convient pas à cet appareil.")
        }));
    }
    let releases = selection.cards.releases_reservation(&snapshot)
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM dhcp_reservations WHERE machine_id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )?;
    // Sans mot de passe enregistré ni clé SSH, le mot de passe n’arrive qu’avec la confirmation.
    let blank = |key: &str| snapshot[key].as_str().unwrap_or_default().trim().is_empty();
    let password_due = blank("admin_user_pwhash") && blank("admin_user_pubkeys");
    let named = preseed::technical_account(snapshot["admin_user_login"].as_str().unwrap_or_default());
    if preset.is_none() && !named {
        return Ok(Err(Refusal::invalid("admin_user_login", "Sans modèle, indiquez l’identifiant du compte à créer.")));
    }
    let account = if password_due { named } else { super::valid_install_account(&snapshot) };
    if !account {
        return Ok(Err(Refusal::invalid("preset", "Le compte d’installation de ce modèle est invalide. Corrigez le modèle ou choisissez-en un autre.")));
    }
    if let Err(reason) = selection.ansible.apply(tx, &mut snapshot, can_ansible) {
        return Ok(Err(Refusal::invalid("", reason.to_string())));
    }
    let Some(wipe) = wipe_targets(device, &snapshot) else {
        return Ok(Err(Refusal::conflict("preset", "Les disques à effacer de ce modèle ou leurs identités ne correspondent pas à l’appareil.")));
    };
    let erased: Vec<String> = wipe
        .iter()
        .filter_map(|target| target["name"].as_str())
        .map(|name| format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name)))
        .collect();
    let candidate = install::machine(tx, &device.mac, false)?.ok_or("Missing device for plan")?;
    // Root stays closed in the reviewed plan until the confirmation brings its password.
    if snapshot["root_login_mode"] != "disabled" {
        snapshot["root_password_hash"] = Value::Null;
    }
    snapshot["hostname"] = json!(hostname);
    snapshot["codename"] = json!(series);
    snapshot["version_full"] = json!(version);
    snapshot["review_boot_mode"] = device.inventory["inventory"]["boot_mode"].clone();
    if let Err(reason) = preseed::validate_plan(tx, &candidate, &snapshot)? {
        return Ok(Err(Refusal::invalid("", reason)));
    }
    if !super::approved_sources::variables_approved(tx, &snapshot)? {
        return Ok(Err(Refusal::conflict("", super::approved_sources::VARIABLES_REFUSED)));
    }
    let source_digest = match super::approved_sources::selected(tx, &snapshot) {
        Ok(source) => source.as_deref().map(super::approved_sources::fingerprint),
        Err(_) => return Ok(Err(Refusal::conflict("", "Reçu des sources Ansible indisponible ou invalide."))),
    };
    let mut review_plan = json!({
        "machine":id,"model":selection.preset,"image":selection.image,"snapshot":snapshot,
        "targets":review,"erase":wipe,
    });
    if let Some(digest) = &source_digest {
        review_plan["ansible_source"] = json!(digest);
    }
    if releases {
        review_plan["releases_reservation"] = json!(true);
    }
    let fingerprint = super::review_fingerprint(review_plan)?;
    Ok(Ok(Examined {
        selection,
        hostname,
        series,
        version,
        architecture: arch,
        preset,
        snapshot,
        targets: review,
        wipe,
        erased,
        password_due,
        other_primary,
        releases,
        source: source_digest,
        fingerprint,
    }))
}

fn summary(id: i64, device: &Device, examined: &Examined, draft: &Draft) -> Result<Reply, ErrorBox> {
    let Examined {
        selection,
        hostname,
        series,
        version,
        architecture: arch,
        snapshot,
        targets: review,
        wipe,
        erased,
        source: source_digest,
        fingerprint,
        ..
    } = examined;
    let password_due = examined.password_due;
    let manual = selection.manual == "yes";
    let mut html = String::new();
    draft.notice(&mut html);
    html.push_str(
        r#"<section class="panel"><h2>Système à installer</h2><dl class="wizard-summary"><dt>Média</dt><dd>Debian "#,
    );
    escape(&mut html, version);
    html.push_str(" · ");
    escape(&mut html, series);
    write!(html, " · {arch}</dd><dt>Nom d’hôte</dt><dd>")?;
    escape(&mut html, hostname);
    html.push_str("</dd><dt>Compte installé</dt><dd>");
    escape(
        &mut html,
        snapshot["admin_user_login"].as_str().unwrap_or_default(),
    );
    html.push_str("</dd></dl></section>");
    selection.overrides.summary(&mut html)?;
    html.push_str("<h2>Disques cibles</h2><p>Toutes les données de ces disques seront effacées au prochain démarrage PXE.</p><ul>");
    for (disk, serial, capacity) in review {
        html.push_str("<li>");
        escape(&mut html, disk);
        html.push_str(" · ");
        escape(&mut html, serial);
        write!(html, " · {capacity} Mo</li>")?;
    }
    html.push_str("</ul>");
    if snapshot["partition_mode"] == "custom" {
        manual::review(&mut html, device, snapshot, erased)?;
    }
    network_review(&snapshot["network"], &mut html);
    for note in examined.network_notes() {
        write!(html, "<p>{note}</p>")?;
    }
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
        for target in wipe {
            html.push_str("<li>");
            escape(&mut html, target["name"].as_str().unwrap_or_default());
            html.push_str(" · ");
            escape(
                &mut html,
                device.identity_label(target["identity"]["value"].as_str().unwrap_or_default()),
            );
            html.push_str(if target["mode"] == "full" {
                " · effacement complet</li>"
            } else {
                " · effacement partiel</li>"
            });
        }
        html.push_str("</ul>");
    }
    let preset = selection.preset.map(|preset| preset.to_string()).unwrap_or_default();
    let image = selection.image;
    write!(
        html,
        r#"<form class="form-stack" method="post" action="/admin/inventaire/{id}/install/advanced">
<input type="hidden" name="preset" value="{preset}"><input type="hidden" name="image" value="{image}">
<input type="hidden" name="review" value="{fingerprint}"><input type="hidden" name="hostname" value="{hostname}">"#
    )?;
    if snapshot["root_login_mode"] != "disabled" {
        super::root_password_fields(&mut html, draft, true)?;
    }
    overrides::password_fields(&mut html, draft, password_due)?;
    super::start_now_choice(&mut html, draft, "Démarrer maintenant : redémarrer l’appareil, ou le réveiller par le réseau");
    if manual {
        html.push_str(r#"<input type="hidden" name="manual" value="yes">"#);
        selection.layout.hidden_fields(&mut html)?;
        let mut names: Vec<_> = review.iter().map(|(disk, _, _)| disk.clone()).collect();
        names.extend(erased.iter().cloned());
        names.sort();
        names.dedup();
        let mut target = String::from("de ");
        escape(&mut target, &names.join(", "));
        super::erasure_consent(&mut html, device, &target, draft);
    } else {
        super::erasure_consent(&mut html, device, "des disques indiqués", draft);
    }
    if selection.replace_image == "yes" {
        html.push_str(r#"<input type="hidden" name="replace_image" value="yes">"#);
    }
    if !selection.disk.is_empty() {
        html.push_str(r#"<input type="hidden" name="disk" value=""#);
        escape(&mut html, &selection.disk);
        html.push_str(r#"">"#);
    }
    selection.ansible.hidden_fields(&mut html)?;
    selection.overrides.hidden_fields(&mut html)?;
    selection.recipe.hidden_fields(&mut html);
    selection.cards.hidden_fields(&mut html)?;
    if !wipe.is_empty() {
        write!(
            html,
            r#"<div class="field"><label for="review-erase">Saisissez {} pour confirmer le pré-effacement</label><input id="review-erase" name="erase" autocomplete="off" spellcheck="false"{} required>"#,
            copy_word("EFFACER"),
            draft.attributes("erase", "")
        )?;
        draft.problem(&mut html, "erase");
        html.push_str("</div>");
    }
    write!(
        html,
        r#"<div class="form-actions"><button class="button--danger">Programmer l’installation</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#
    )?;
    let mut reply = page(
        ConsoleSection::Devices,
        "Vérifier la partition Debian",
        &html,
    );
    *reply.status_mut() = draft.status();
    Ok(reply)
}

// Le consentement et les mots de passe, puis l’écriture : rien n’est gardé sans `commit`.
pub(super) fn record(
    tx: &Transaction<'_>,
    id: i64,
    device: &Device,
    username: &str,
    examined: &Examined,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let Examined { selection, preset, wipe, .. } = examined;
    let preset = *preset;
    if selection.confirm != "yes" {
        return Ok(Err(Refusal::invalid("confirm", CONSENT)));
    }
    if !wipe.is_empty() && selection.erase != "EFFACER" {
        return Ok(Err(Refusal::invalid(
            "erase",
            "Saisissez EFFACER en majuscules pour confirmer le pré-effacement des disques affichés.",
        )));
    }
    if examined.password_due && !selection.overrides.has_password() {
        return Ok(Err(Refusal::invalid(
            "admin_user_password",
            "Sans clé SSH, saisissez le mot de passe du compte.",
        )));
    }
    let mut snapshot = examined.snapshot.clone();
    match super::root_password_hash(&snapshot, &selection.root_password, &selection.root_password_confirm)? {
        Ok(Some(hash)) => snapshot["root_password_hash"] = json!(hash),
        Ok(None) => {}
        Err(refusal) => return Ok(Err(refusal)),
    }
    if let Err(refusal) = selection.overrides.set_password(&mut snapshot)? {
        return Ok(Err(refusal));
    }
    let start_now = selection.start_now == "yes";
    let action = if wipe.is_empty() {
        record_plan(tx, id, username, preset, snapshot, None, start_now)?
    } else {
        let action = super::record_reinstall(tx, id, username, preset, snapshot, &device.status, wipe)?;
        if start_now {
            super::request_start(tx, id, action)?;
        }
        action
    };
    save_domain(tx, id, &selection.overrides)?;
    if examined.releases {
        tx.execute("DELETE FROM dhcp_reservations WHERE machine_id=?1", [id])?;
    }
    Ok(Ok(action))
}

pub(super) fn submit(
    route: &Route,
    path: &Path,
    id: i64,
    data: &[u8],
    username: &str,
    can_ansible: bool,
) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    };
    let refuse = |refusal| {
        let draft = Draft::new(data, refusal);
        if is_manual(data) {
            manual::form(&tx, id, &device, can_ansible, &draft)
        } else {
            form(&tx, id, &device, can_ansible, &draft)
        }
    };
    let examined = match examine(route, &tx, id, &device, data, can_ansible)? {
        Ok(examined) => examined,
        Err(refusal) => return refuse(refusal),
    };
    match route {
        Route::Review => summary(id, &device, &examined, &Draft::default()),
        Route::Form => {
            if let Some(refusal) = examined.stale() {
                return refuse(refusal);
            }
            match record(&tx, id, &device, username, &examined)? {
                Ok(action) => {
                    tx.commit()?;
                    Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}")))
                }
                Err(refusal) => summary(id, &device, &examined, &Draft::new(data, refusal)),
            }
        }
    }
}

fn selection(data: &[u8]) -> Option<Selection> {
    let mut fields = Map::new();
    let mut overrides = Overrides::default();
    let mut recipe = recipe::Choices::default();
    let mut layout = manual::Layout::default();
    let mut cards = network::Cards::default();
    for (name, value) in form_urlencoded::parse(data) {
        if network::Cards::accepts(&name) {
            if !cards.insert(name.into_owned(), value.into_owned()) {
                return None;
            }
            continue;
        }
        if manual::Layout::accepts(&name) {
            if !layout.insert(name.into_owned(), value.into_owned()) {
                return None;
            }
            continue;
        }
        if let Some(rank) = recipe::Choices::rank(&name) {
            if !recipe.insert(rank, value.into_owned()) {
                return None;
            }
            continue;
        }
        if Overrides::accepts(&name) {
            if !overrides.insert(name.into_owned(), value.into_owned()) {
                return None;
            }
            continue;
        }
        let value = match name.as_ref() {
            "image" => json!(value.parse::<i64>().ok().filter(|id| *id > 0)?),
            "preset" if value.is_empty() => Value::Null,
            "preset" => json!(value.parse::<i64>().ok().filter(|id| *id >= saved::CHOICE)?),
            "hostname" | "review" | "confirm" | "erase" | "disk" | "replace_image" | "start_now"
            | "root_password" | "root_password_confirm" | "manual" => json!(value),
            key if preset_ansible::Override::accepts(key) => json!(value),
            _ => return None,
        };
        if fields.insert(name.into_owned(), value).is_some() {
            return None;
        }
    }
    let mut selection: Selection = serde_json::from_value(Value::Object(fields)).ok()?;
    selection.overrides = overrides;
    selection.recipe = recipe;
    selection.layout = layout;
    selection.cards = cards;
    Some(selection)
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
        review.push((path.to_owned(), device.identity_label(serial).to_owned(), capacity));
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
        let (name, proof) = device.target(&format!("{path}:{value}"))?;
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
    // Une principale hors de la carte de démarrage, et de son agrégat, peut être sur un autre réseau.
    let is_boot = |nic: &Value| {
        nic["match"]["mac"].as_str().and_then(pxe::normalize_mac).as_ref() == Some(&boot_mac)
    };
    let main = &interfaces[primary];
    let elsewhere = main["match_by"] == "mac"
        && !is_boot(main)
        && !main["bond"]["name"].as_str().is_some_and(|group| {
            interfaces.iter().any(|nic| nic["bond"]["name"] == group && is_boot(nic))
        });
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
                    && (gateway.is_none()
                        || !elsewhere && !super::static_pxe_address(db, address, cidr, gateway)?)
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

// La passerelle manque sur les cartes qui ne portent pas la route par défaut.
pub(super) fn static_network(settings: &Value) -> Option<(Ipv4Addr, u8, Option<Ipv4Addr>)> {
    let address = settings["ip"].as_str()?.parse().ok()?;
    let prefix = migrations::integer(&settings["cidr"])
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| (1..=32).contains(value))?;
    let gateway = if settings["gateway"].is_null() || settings["gateway"] == "" {
        None
    } else {
        Some(settings["gateway"].as_str()?.parse::<Ipv4Addr>().ok()?)
    };
    let dns = migrations::dns_list(&settings["dns"]);
    if !super::static_ipv4_host(address, address, prefix)
        || gateway.is_some_and(|gateway| {
            gateway == address || !super::static_ipv4_host(gateway, address, prefix)
        })
        || dns.is_empty()
        || dns.iter().any(|value| value.parse::<Ipv4Addr>().is_err())
    {
        return None;
    }
    Some((address, prefix, gateway))
}

pub(super) fn network_lines(plan: &Value) -> Vec<String> {
    let interfaces: Vec<_> = pxe::array_values(&plan["interfaces"]).collect();
    if interfaces.is_empty() {
        return vec!["Interface PXE · DHCP".to_owned()];
    }
    let primary = plan["primary"].as_u64();
    let main = usize::try_from(primary.unwrap_or_default()).unwrap_or_default();
    let main_group = interfaces.get(main).and_then(|nic| nic["bond"]["name"].as_str());
    interfaces
        .iter()
        .enumerate()
        .map(|(index, interface)| {
            let mut line = interface["match"]["mac"]
                .as_str()
                .unwrap_or("Interface PXE")
                .to_owned();
            let bond = &interface["bond"];
            // Un membre d’agrégat n’a pas d’adresse à lui.
            if bond["role"] != "slave" {
                line.push_str(" · ");
                match interface["mode"].as_str() {
                    Some("static") => {
                        let settings = &interface["static"];
                        if let Some((address, prefix, gateway)) = static_network(settings) {
                            let dns = migrations::dns_list(&settings["dns"]).join(" ");
                            // Les autres cartes ne posent pas de route par défaut.
                            let routed = index == main
                                || bond["role"] == "master"
                                    && main_group.is_some()
                                    && bond["name"].as_str() == main_group;
                            let gateway = gateway
                                .filter(|_| routed)
                                .map(|gateway| format!(" · Passerelle {gateway}"))
                                .unwrap_or_default();
                            let _ = write!(line, "{address}/{prefix}{gateway} · DNS {dns}");
                        }
                    }
                    Some("disabled") => line.push_str("Désactivée"),
                    _ => line.push_str("DHCP"),
                }
            }
            if let Some(vlan) = interface["vlan"]["id"].as_u64() {
                let _ = write!(line, " · VLAN {vlan}");
            }
            if let Some(group) = bond["name"].as_str() {
                line.push_str(" · agrégat ");
                line.push_str(group);
                if bond["role"] == "slave" {
                    line.push_str(" (membre)");
                } else {
                    let mode = bond["mode"].as_str().unwrap_or("active-backup");
                    let _ = write!(line, " (maître, {mode})");
                }
            }
            if interfaces.len() > 1 && primary == Some(index as u64) {
                line.push_str(" · principale");
            }
            line
        })
        .collect()
}

pub(super) fn network_review(plan: &Value, html: &mut String) {
    html.push_str("<h2>Réseau de l’appareil</h2><ul>");
    for line in network_lines(plan) {
        html.push_str("<li>");
        escape(html, &line);
        html.push_str("</li>");
    }
    html.push_str("</ul>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{debian_media, html, DatabaseFile, INSTALLABLE};
    use sha_crypt::{PasswordVerifier, ShaCrypt};

    const SEED: &str = r#"
        INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
        INSERT INTO presets(id,name,distro,codename,network_mode,partition_mode,root_login_mode,admin_user_login,admin_user_pwhash)
          VALUES(1,'Debian 13','debian','trixie','dhcp','default','disabled','technique','$6$demo');
        INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64',
          '{"disks":[{"name":"sda","serial":"DEMO-01","identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#;

    fn send(route: Route, seed: &str, fields: &[(&str, &str)]) -> (StatusCode, String) {
        let file = DatabaseFile::new(&format!("{SEED}{seed}"));
        let mut values = vec![
            ("hostname", "srv-demo"),
            ("image", "1"),
            ("preset", "1"),
            ("disk", "/dev/sda:DEMO-01"),
        ];
        for (key, value) in fields {
            values.retain(|(name, _)| name != key);
            values.push((key, value));
        }
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values)
            .finish();
        let reply = submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap();
        (reply.status(), html(reply))
    }

    fn field<'a>(page: &'a str, name: &str) -> &'a str {
        let name = format!(r#"name="{name}""#);
        page.split('<')
            .find(|tag| (tag.starts_with("input") || tag.starts_with("select")) && tag.contains(&name))
            .expect("form field")
    }

    #[test]
    fn a_refused_hostname_comes_back_in_the_form_instead_of_asking_to_go_back() {
        let (status, page) = send(Route::Review, "", &[("hostname", "Srv_Demo")]);

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains(r#"action="/admin/inventaire/7/install-preview""#));
        assert!(!page.contains("Précédent"));
        assert!(page.contains("lettres sans accent, des chiffres et des tirets"));
        let hostname = field(&page, "hostname");
        assert!(hostname.contains(r#"value="Srv_Demo""#));
        assert!(hostname.contains(r#"aria-invalid="true" aria-describedby="form-problem review-hostname-help""#));
        assert!(page.contains(r#"<option value="1" selected data-system="debian""#));
        assert!(page.contains(r#"<option value="/dev/sda:DEMO-01" selected>"#));
    }

    #[test]
    fn each_refusal_reopens_the_form_at_its_cause() {
        for (route, seed, change, status, name) in [
            (Route::Review, "", ("image", "99"), 409, Some("image")),
            (Route::Review, "", ("image", ""), 422, Some("image")),
            (Route::Form, "", ("review", "court"), 422, None),
            (Route::Review, "UPDATE settings SET value='off' WHERE key='pxe_enabled';", ("hostname", "srv-demo"), 409, None),
        ] {
            let (found, page) = send(route, seed, &[change]);
            assert_eq!(found.as_u16(), status, "{change:?}");
            assert!(page.contains(r#"action="/admin/inventaire/7/install-preview""#), "{change:?}");
            match name {
                Some(name) => assert!(field(&page, name).contains(r#"aria-invalid="true""#), "{change:?}"),
                None => assert!(!page.contains(r#"aria-invalid="true""#), "{change:?}"),
            }
        }
    }

    #[test]
    fn a_name_ansible_reads_as_other_hosts_is_refused_before_the_review() {
        for (seed, name) in [
            ("", "all"),
            ("INSERT INTO settings(key,value) VALUES('ansible_enabled','on'),('ansible_inventory_groups','[\"serveurs-web\"]');", "Serveurs-Web"),
        ] {
            let (status, page) = send(Route::Review, seed, &[("hostname", name)]);

            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
            assert!(field(&page, "hostname").contains(r#"aria-invalid="true""#), "{name}");
            assert!(page.contains(crate::ansible_hosts::RULE), "{name}");
        }
    }

    // Reviews the plan then confirms it, as the two pages do.
    fn confirm(seed: &str, extra: &[(&str, &str)]) -> (DatabaseFile, String) {
        debian_media();
        let file = DatabaseFile::new(&format!("{INSTALLABLE}{seed}"));
        let base = [("hostname", "srv-demo"), ("image", "1"), ("preset", "1"), ("disk", "/dev/sda:DEMO-01")];
        let post = |route: Route, fields: &[(&str, &str)]| {
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs(base.iter().chain(fields))
                .finish();
            submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap()
        };
        let review = html(post(Route::Review, &[]));
        let fingerprint = field(&review, "review")
            .split(r#"value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let mut fields = vec![("review", fingerprint.as_str()), ("confirm", "yes")];
        fields.extend_from_slice(extra);
        let reply = post(Route::Form, &fields);
        assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{}", html(reply));
        (file, review)
    }

    // A recipe that names /dev/sda, on a device whose only disk is /dev/sdb.
    const MOVED_DISK: &str = r#"UPDATE presets SET partition_mode='custom',partition_custom_json=
          '{"target_disks":["/dev/sda"],"disks":[{"path":"/dev/sda","partitions":[{"id":"root","fs":"ext4","mount":"/","fill":true}]}]}'
          WHERE id=1;
        UPDATE machines SET inventory_json=
          '{"inventory":{"boot_mode":"BIOS"},"disks":[{"name":"sdb","serial":"DEMO-02","size_bytes":64000000000,"identity":{"kind":"serial","value":"DEMO-02","status":"valid"}}]}'
          WHERE id=7;"#;

    #[test]
    fn a_recipe_is_installed_on_the_disk_chosen_for_it() {
        debian_media();
        let file = DatabaseFile::new(&format!("{INSTALLABLE}{MOVED_DISK}"));
        let post = |route: Route, extra: &[(&str, &str)]| {
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([("hostname", "srv-demo"), ("image", "1"), ("preset", "1")])
                .extend_pairs(extra)
                .finish();
            let reply = submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap();
            (reply.status(), html(reply))
        };
        // The recipe's own path is absent from this device.
        assert_eq!(post(Route::Review, &[]).0, StatusCode::CONFLICT);

        let chosen = ("recipe_disk_0", "/dev/sdb:DEMO-02");
        let (status, review) = post(Route::Review, &[chosen]);
        assert_eq!(status, StatusCode::OK, "{review}");
        assert!(review.contains(r#"<input type="hidden" name="recipe_disk_0" value="/dev/sdb:DEMO-02">"#));
        let fingerprint = field(&review, "review")
            .split(r#"value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let (status, page) = post(Route::Form, &[chosen, ("review", &fingerprint), ("confirm", "yes")]);

        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let plan: String = file
            .open()
            .query_row(
                "SELECT json_extract(install_config_json,'$.partition_custom_json') FROM machines WHERE id=7",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let plan: Value = serde_json::from_str(&plan).unwrap();
        assert_eq!(plan["target_disks"], json!(["/dev/sdb"]));
        assert_eq!(plan["target_disk_identities"]["/dev/sdb"]["value"], "DEMO-02");
    }

    #[test]
    fn the_confirmation_starts_now_by_default() {
        let (_, review) = confirm("", &[]);

        assert!(review.contains(r#"<input type="checkbox" name="start_now" value="yes" checked>"#));
    }

    #[test]
    fn a_confirmed_installation_starts_now_only_when_asked() {
        // With a disk to wipe first, the plan is recorded as a reinstallation.
        for seed in ["", "UPDATE presets SET pre_wipe_mode='partial' WHERE id=1;"] {
            for (extra, started) in [(&[("start_now", "yes")][..], true), (&[][..], false)] {
                let erase: &[(&str, &str)] = if seed.is_empty() { &[] } else { &[("erase", "EFFACER")] };
                let (file, _) = confirm(seed, &[extra, erase].concat());

                let found: (Option<String>, i64) = file
                    .open()
                    .query_row(
                        "SELECT next_action,(SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'action:reboot:%')
                         FROM machines WHERE id=7",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap();

                let expected = if started { (Some("reboot".to_owned()), 1) } else { (None, 0) };
                assert_eq!(found, expected, "{seed} {extra:?}");
            }
        }
    }

    #[test]
    fn the_root_password_is_typed_on_the_confirmation_page_and_stored_hashed() {
        // A hash inherited by the device never stands in for the password of this installation.
        const ROOT_MODEL: &str = "UPDATE presets SET root_login_mode='enabled' WHERE id=1;
            UPDATE machines SET root_password_hash='$6$heritee$empreinteheritee' WHERE id=7;";
        let typed = [("root_password", "phrase-root-de-demo"), ("root_password_confirm", "phrase-root-de-demo")];

        // With a disk to wipe first, the plan travels with the wipe.
        for (seed, extra, plan) in [
            ("", &[][..], "SELECT json_extract(install_config_json,'$.root_password_hash') FROM machines WHERE id=7"),
            (
                "UPDATE presets SET pre_wipe_mode='partial' WHERE id=1;",
                &[("erase", "EFFACER")][..],
                "SELECT json_extract(chain_install_config_json,'$.install_config.root_password_hash') FROM wipes",
            ),
        ] {
            let (file, review) = confirm(&format!("{ROOT_MODEL}{seed}"), &[&typed[..], extra].concat());

            assert!(field(&review, "root_password").contains(r#"type="password""#));
            assert!(field(&review, "root_password_confirm").contains(r#"type="password""#));
            assert!(!review.contains("empreinteheritee"));
            let hash: String = file.open().query_row(plan, [], |row| row.get(0)).unwrap();
            ShaCrypt::SHA512.verify_password(b"phrase-root-de-demo", hash.as_str()).unwrap();
        }
    }

    #[test]
    fn a_confirmation_without_the_root_password_is_refused_without_echoing_it() {
        debian_media();
        let file = DatabaseFile::new(&format!(
            "{INSTALLABLE} UPDATE presets SET root_login_mode='enabled' WHERE id=1;
             UPDATE machines SET root_password_hash='$6$heritee$empreinteheritee' WHERE id=7;"
        ));
        let base = [("hostname", "srv-demo"), ("image", "1"), ("preset", "1"), ("disk", "/dev/sda:DEMO-01")];
        let post = |route: Route, fields: &[(&str, &str)]| {
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs(base.iter().chain(fields))
                .finish();
            let reply = submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap();
            (reply.status(), html(reply))
        };
        let review = post(Route::Review, &[]).1;
        let fingerprint = field(&review, "review")
            .split(r#"value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let confirmation = [("review", fingerprint.as_str()), ("confirm", "yes")];

        for (typed, name) in [
            (&[][..], "root_password"),
            (&[("root_password", "phrase-root-de-demo")][..], "root_password_confirm"),
        ] {
            let (status, page) = post(Route::Form, &[&confirmation[..], typed].concat());

            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
            assert!(field(&page, name).contains(r#"aria-invalid="true""#), "{name}");
            assert!(!page.contains("phrase-root"), "{name}");
        }
        // The review page asks for nothing yet, so the first step refuses a password.
        let (status, page) = post(Route::Review, &[("root_password", "phrase-root-de-demo")]);
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!page.contains("phrase-root"));
        let actions: i64 = file.open().query_row("SELECT COUNT(*) FROM actions", [], |row| row.get(0)).unwrap();
        assert_eq!(actions, 0);
    }

    #[test]
    fn reviewed_overrides_are_confirmed_and_a_changed_one_asks_for_a_new_review() {
        debian_media();
        const PASSWORD: &str = "phrase-de-compte-demo";
        let file = DatabaseFile::new(INSTALLABLE);
        let base = [
            ("hostname", "srv-demo"),
            ("image", "1"),
            ("preset", "1"),
            ("disk", "/dev/sda:DEMO-01"),
            ("domain", "atelier.example"),
            ("admin_user_login", "exploitant"),
            ("admin_user_pubkeys", "ssh-ed25519 AAAA un\r\nssh-ed25519 BBBB deux"),
            ("opt_ntp", "false"),
        ];
        let post = |route: Route, fields: &[(&str, &str)]| {
            let mut values = base.to_vec();
            for (key, value) in fields {
                values.retain(|(name, _)| name != key);
                values.push((key, value));
            }
            let body = form_urlencoded::Serializer::new(String::new())
                .extend_pairs(values)
                .finish();
            submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap()
        };

        let review = html(post(Route::Review, &[]));

        assert!(review.contains("Réglages propres à cette installation"));
        assert!(review.contains(r#"<input type="hidden" name="admin_user_login" value="exploitant">"#));
        assert!(field(&review, "admin_user_password").contains(r#"type="password""#));
        let fingerprint = field(&review, "review")
            .split(r#"value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap()
            .to_owned();
        let confirmation = [
            ("review", fingerprint.as_str()),
            ("confirm", "yes"),
            ("admin_user_password", PASSWORD),
            ("admin_user_password_confirm", PASSWORD),
        ];
        let changed = post(Route::Form, &[&confirmation[..], &[("admin_user_login", "autre")]].concat());
        assert_eq!(changed.status(), StatusCode::CONFLICT);
        assert!(!html(changed).contains(PASSWORD));

        let reply = post(Route::Form, &confirmation);

        assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{}", html(reply));
        let plan: String = file
            .open()
            .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
            .unwrap();
        let plan: Value = serde_json::from_str(&plan).unwrap();
        assert_eq!(plan["domain"], "atelier.example");
        assert_eq!(plan["admin_user_login"], "exploitant");
        assert_eq!(plan["admin_user_pubkeys"], "ssh-ed25519 AAAA un\nssh-ed25519 BBBB deux");
        assert_eq!(plan["advanced"]["timezone"]["ntp"], false);
        ShaCrypt::SHA512
            .verify_password(PASSWORD.as_bytes(), plan["admin_user_pwhash"].as_str().unwrap())
            .unwrap();
    }

    #[test]
    fn the_account_belongs_to_the_review_and_never_comes_as_a_hash() {
        let baseline = "preset=1&image=1&hostname=srv-demo";
        assert!(selection(baseline.as_bytes()).is_some());
        for field in ["admin_user_pwhash", "admin_user_password_cipher", "root_password_hash"] {
            let form = format!("{baseline}&{field}=demo");
            assert!(selection(form.as_bytes()).is_none(), "{field}");
        }
        for field in ["admin_user_login", "admin_user_pubkeys"] {
            let form = format!("{baseline}&{field}=demo");
            assert!(selection(form.as_bytes()).is_some(), "{field}");
            assert!(selection(format!("{form}&{field}=autre").as_bytes()).is_none(), "{field}");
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
