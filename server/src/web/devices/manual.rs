// SPDX-License-Identifier: AGPL-3.0-only

// Partitionnement saisi sur la fiche : une copie propre à cette installation, tirée d’un modèle
// ou de zéro. La vérification et la confirmation sont celles de l’installation avancée.

use super::{advanced, escape, network, overrides, readiness, Device, Draft, ErrorBox, Refusal, Reply};
use crate::web::{preset_ansible, ui};
use crate::{disk_identity, migrations, preseed, preset_import, pxe};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, fmt::Write};

const RECIPE: &str = "partition_recipe";
const WIPE_PREFIX: &str = "wipe_disk_";
// La même limite que la recette d’un modèle.
pub(super) const RECIPE_LIMIT: usize = 24 * 1024;

#[derive(Default)]
pub(super) struct Layout {
    recipe: Option<String>,
    // Champ du formulaire → « mode:chemin:série », vide quand le disque n’est pas effacé.
    wipes: BTreeMap<String, String>,
}

impl Layout {
    pub(super) fn accepts(name: &str) -> bool {
        name == RECIPE
            || name.strip_prefix(WIPE_PREFIX).is_some_and(|rank| {
                !rank.is_empty() && rank.len() <= 3 && rank.bytes().all(|byte| byte.is_ascii_digit())
            })
    }

    // False when the form carried the same field twice.
    pub(super) fn insert(&mut self, name: String, value: String) -> bool {
        if name == RECIPE {
            self.recipe.replace(value).is_none()
        } else {
            self.wipes.insert(name, value).is_none()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.recipe.is_none() && self.wipes.is_empty()
    }

    // Remplace la recette et le pré-effacement du modèle par ceux saisis sur la fiche.
    pub(super) fn apply(&self, device: &Device, snapshot: &mut Value) -> Result<(), Refusal> {
        let unreadable = || {
            Refusal::invalid(RECIPE, "Ajoutez au moins un disque et ses partitions, ou partez d’un modèle.")
        };
        let raw = self
            .recipe
            .as_deref()
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
            .ok_or_else(unreadable)?;
        if raw.len() > RECIPE_LIMIT {
            return Err(Refusal::invalid(RECIPE, "Ce partitionnement dépasse 24 Kio."));
        }
        let recipe = serde_json::from_str::<Value>(raw)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| Refusal::invalid(RECIPE, "La recette des disques n’est pas un objet JSON."))?;
        let constraints = constraint(device, &recipe, &snapshot["disk_target_constraints"])?;
        let plan = preset_import::validated_partition(&recipe, &device.inventory, &constraints)
            .map_err(|reason| Refusal::invalid(RECIPE, reason.to_string()))?;

        let mut wipes = Map::new();
        for choice in self.wipes.values().filter(|choice| !choice.is_empty()) {
            let shown = choice
                .split_once(':')
                .filter(|(mode, _)| matches!(*mode, "partial" | "full"))
                .and_then(|(mode, disk)| {
                    device
                        .disks()
                        .find(|(path, value, _)| disk == format!("{path}:{value}"))
                        .map(|(path, _, _)| (path, mode))
                });
            let refused = || {
                Refusal::conflict("", "Un disque à effacer n’est plus celui affiché. Choisissez de nouveau les disques.")
            };
            let (path, mode) = shown.ok_or_else(refused)?;
            if wipes.insert(path, json!(mode)).is_some() {
                return Err(refused());
            }
        }

        snapshot["partition_mode"] = json!("custom");
        snapshot["partition_custom_json"] = json!(plan.to_string());
        snapshot["disk_target_constraints"] = constraints;
        snapshot["pre_wipe_mode"] = json!("aucun");
        snapshot["pre_wipe_mode_json"] = if wipes.is_empty() {
            Value::Null
        } else {
            json!(Value::Object(wipes).to_string())
        };
        Ok(())
    }

    pub(super) fn hidden_fields(&self, html: &mut String) -> std::fmt::Result {
        let recipe = self.recipe.iter().map(|value| (RECIPE, value));
        let wipes = self
            .wipes
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (name.as_str(), value));
        for (name, value) in recipe.chain(wipes) {
            write!(html, r#"<input type="hidden" name="{name}" value=""#)?;
            escape(html, value);
            html.push_str(r#"">"#);
        }
        Ok(())
    }
}

// Un modèle qui exige un numéro de série reste lié à ce disque, où qu’il soit branché.
fn constraint(device: &Device, recipe: &Value, required: &Value) -> Result<Value, Refusal> {
    let Some(required) = pxe::array_values(required).next() else {
        return Ok(json!([]));
    };
    let serial = disk_identity::serial(required).unwrap_or_default();
    let refused = || {
        Refusal::conflict(
            RECIPE,
            format!("Ce modèle exige le disque de numéro de série {serial} : partitionnez ce seul disque, ou partez de zéro."),
        )
    };
    let targets = recipe["target_disks"].as_array().ok_or_else(refused)?;
    let [target] = targets.as_slice() else {
        return Err(refused());
    };
    let target = target.as_str().ok_or_else(refused)?;
    if !device
        .serial_disks()
        .any(|(path, found)| path == target && found == serial)
    {
        return Err(refused());
    }
    Ok(json!({target: serial}))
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
    let mut blockers = readiness::device(db, id, device, None)?;
    let mut images = String::new();
    super::image_options(db, &mut images, arch)?;
    draft.select(&mut images, "image");
    if images.is_empty() {
        blockers.push(readiness::debian_image(arch));
    }
    let mut models = String::new();
    super::debian_model_options(db, &mut models, advanced::MODELS, |preset, html| {
        model_layout(db, preset, html)
    })?;
    draft.select(&mut models, "preset");

    let mut html = String::new();
    readiness::notice(&mut html, &blockers)?;
    draft.notice(&mut html);
    write!(
        html,
        r#"<form class="panel form-stack panel--form" method="post" action="/admin/inventaire/{id}/install-preview" data-debian-configurator data-device>
<input type="hidden" name="manual" value="yes">
<p>Ce partitionnement ne concerne que cette installation. Aucun modèle n’est modifié.</p>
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
        r#"</div><div class="field"><label for="review-preset">Partir de</label><select id="review-preset" name="preset" data-deploy-preset{}><option value="">De zéro, sans modèle</option>{models}</select>"#,
        draft.attributes("preset", "review-preset-help")
    )?;
    draft.problem(&mut html, "preset");
    html.push_str(r#"<small id="review-preset-help">Un modèle apporte son partitionnement, son compte, son réseau et ses réglages. Sans modèle : réglages Debian par défaut et réseau en DHCP.</small></div>"#);
    super::image_recovery(&mut html, "debian")?;

    storage(&mut html, device, draft)?;
    wipes(&mut html, device, draft)?;
    network::fields(db, &mut html, device, draft, "Celui du modèle, ou DHCP sans modèle")?;
    overrides::fields(&mut html, draft, false, true)?;
    if can_ansible {
        preset_ansible::deployment(db, &mut html, |field| draft.value(field, ""))?;
    }
    write!(
        html,
        r#"<div class="form-actions"><button{}>Vérifier l’installation</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#,
        readiness::disabled(&blockers)
    )?;
    let mut reply = ui::device_configurator("Partitionner à la main", &html);
    *reply.status_mut() = draft.status();
    Ok(reply)
}

// Ce que l’éditeur reprend d’un modèle choisi : sa recette et son pré-effacement.
pub(super) fn proposal(db: &Connection, preset: i64) -> Result<(Option<String>, Option<Value>), ErrorBox> {
    let Some(snapshot) = migrations::snapshot_for_preset(db, preset)? else {
        return Ok((None, None));
    };
    let plan = snapshot["partition_custom_json"].as_str().map(str::to_owned);
    let modern = snapshot["pre_wipe_mode_json"].as_str().unwrap_or_default().trim();
    let spec = if modern.is_empty() {
        snapshot["pre_wipe_mode"].as_str().unwrap_or_default().trim()
    } else {
        modern
    };
    let wipes = match spec {
        "full" | "partial" => Some(json!({"*": spec})),
        raw => serde_json::from_str::<Value>(raw).ok().filter(Value::is_object),
    };
    Ok((plan, wipes))
}

fn model_layout(db: &Connection, preset: i64, html: &mut String) -> Result<(), ErrorBox> {
    let (plan, wipes) = proposal(db, preset)?;
    if let Some(plan) = plan {
        html.push_str(r#"" data-plan=""#);
        escape(html, &plan);
    }
    if let Some(wipes) = wipes {
        html.push_str(r#"" data-wipes=""#);
        escape(html, &wipes.to_string());
    }
    Ok(())
}

// L’éditeur des modèles, limité aux disques découverts dont l’identité est vérifiable.
fn storage(html: &mut String, device: &Device, draft: &Draft) -> std::fmt::Result {
    let disks: Vec<_> = device
        .disks()
        .map(|(path, serial, _)| {
            let size = report(device, &path).map(|disk| disk["size_bytes"].clone());
            json!({"name": path, "size_bytes": size, "label": device.disk_label(&path, &serial)})
        })
        .collect();
    let inventory = json!({"disks": disks, "boot_mode": device.inventory["inventory"]["boot_mode"]});
    html.push_str(r#"<fieldset class="form-stack"><legend>Partitionnement</legend><template>"#);
    escape(html, &inventory.to_string());
    html.push_str("</template><div data-debian-storage></div>");
    draft.problem(html, RECIPE);
    let open = if draft.attributes(RECIPE, "").is_empty() {
        ""
    } else {
        " open"
    };
    write!(
        html,
        r#"<details{open}><summary>Partitionnement au format JSON</summary><div class="field"><label for="manual-recipe">Recette des disques</label><textarea id="manual-recipe" name="{RECIPE}" rows="8" maxlength="{RECIPE_LIMIT}" spellcheck="false"{}>"#,
        draft.attributes(RECIPE, "")
    )?;
    escape(html, draft.value(RECIPE, ""));
    html.push_str("</textarea></div></details></fieldset>");
    Ok(())
}

// Tous les disques découverts, partitionnés ou non : « aucun effacement » tant que rien n’est choisi.
fn wipes(html: &mut String, device: &Device, draft: &Draft) -> std::fmt::Result {
    html.push_str(r#"<fieldset class="form-stack"><legend>Disques découverts et effacement avant installation</legend>"#);
    let identified: Vec<_> = device.disks().collect();
    for (rank, disk) in pxe::array_values(&device.inventory["disks"]).enumerate() {
        let Some(name) = disk["name"].as_str() else {
            continue;
        };
        let path = format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name));
        if !preseed::whole_disk(&path) {
            continue;
        }
        if let Some((_, serial, _)) = identified.iter().find(|(found, _, _)| *found == path) {
            let field = format!("{WIPE_PREFIX}{rank}");
            write!(html, r#"<div class="field"><label for="{field}">"#)?;
            escape(html, &device.disk_label(&path, serial));
            write!(html, r#"</label><select id="{field}" name="{field}" data-wipe=""#)?;
            escape(html, &path);
            html.push_str(r#"">"#);
            let mut options = String::from(r#"<option value="">Aucun effacement préalable</option>"#);
            for (mode, label) in [("partial", "Effacement partiel"), ("full", "Effacement complet")] {
                options.push_str(r#"<option value=""#);
                escape(&mut options, &format!("{mode}:{path}:{serial}"));
                write!(options, r#"">{label}</option>"#)?;
            }
            draft.select(&mut options, &field);
            html.push_str(&options);
            html.push_str("</select></div>");
        } else {
            html.push_str("<p>");
            escape(html, &path);
            html.push_str(" : identité non vérifiable (ni numéro de série ni WWID unique, et ce n’est pas le seul disque), ni partitionnable ni effaçable.</p>");
        }
    }
    html.push_str("</fieldset>");
    Ok(())
}

fn report<'a>(device: &'a Device, path: &str) -> Option<&'a Value> {
    pxe::array_values(&device.inventory["disks"]).find(|disk| {
        disk["name"]
            .as_str()
            .is_some_and(|name| name == path || path.strip_prefix("/dev/") == Some(name))
    })
}

// Le détail d’une recette, ligne par ligne, et les disques que rien ne touche.
pub(super) struct Summary {
    pub(super) partitions: Vec<String>,
    pub(super) preserved: Vec<String>,
    // Absent : le programme d’installation choisit.
    pub(super) bootloader: Option<String>,
}

pub(super) fn summary(device: &Device, snapshot: &Value, erased: &[String]) -> Summary {
    let plan: Value = snapshot["partition_custom_json"]
        .as_str()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let list = |value: &Value| {
        pxe::array_values(value)
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let volume = |entry: &Value| {
        let size = entry["size_mb"].as_i64().unwrap_or_default();
        let mut parts = vec![text(&entry["fs"]), text(&entry["mount"])];
        parts.push(if entry["fill"] == true {
            format!("espace restant (au moins {size} Mo)")
        } else {
            format!("{size} Mo")
        });
        parts.push(list(&entry["mount_options"]));
        parts.retain(|part| !part.is_empty());
        parts.join(" · ")
    };
    let mut lines = Vec::new();
    for disk in pxe::array_values(&plan["disks"]) {
        for part in pxe::array_values(&disk["partitions"]) {
            lines.push(format!("{} · {} · {}", text(&disk["path"]), text(&part["id"]), volume(part)));
        }
    }
    for array in pxe::array_values(&plan["raid_arrays"]) {
        let mut line = format!("{} · RAID {} · {}", text(&array["name"]), array["level"], list(&array["members"]));
        let spares = list(&array["spares"]);
        if !spares.is_empty() {
            line = format!("{line} · secours {spares}");
        }
        lines.push(line);
    }
    for group in pxe::array_values(&plan["vgs"]) {
        lines.push(format!("Groupe {} · {}", text(&group["name"]), list(&group["pvs"])));
    }
    for entry in pxe::array_values(&plan["logical_volumes"]) {
        lines.push(format!("{}/{} · {}", text(&entry["vg"]), text(&entry["name"]), volume(entry)));
    }

    let targets: Vec<_> = pxe::array_values(&plan["target_disks"])
        .filter_map(Value::as_str)
        .collect();
    let preserved = pxe::array_values(&device.inventory["disks"])
        .filter_map(|disk| disk["name"].as_str())
        .map(|name| format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name)))
        .filter(|path| {
            preseed::whole_disk(path) && !targets.contains(&path.as_str()) && !erased.contains(path)
        })
        .collect();
    let mirrored = pxe::array_values(&plan["raid_arrays"]).next().is_some();
    // En UEFI, chaque disque d’une grappe reçoit sa partition EFI, quel que soit le choix.
    let efi = pxe::array_values(&plan["disks"])
        .any(|disk| pxe::array_values(&disk["partitions"]).any(|part| part["fs"] == "efi"));
    let bootloader = snapshot["advanced"]["bootloader"]["bootdev"]
        .as_str()
        .filter(|disk| !disk.is_empty() && *disk != "default" && !(mirrored && efi))
        .or(mirrored.then_some("tous les disques de la grappe"))
        .map(str::to_owned);
    Summary { partitions: lines, preserved, bootloader }
}

// Le même détail sur la page de vérification.
pub(super) fn review(
    html: &mut String,
    device: &Device,
    snapshot: &Value,
    erased: &[String],
) -> std::fmt::Result {
    let Summary { partitions, preserved, bootloader } = summary(device, snapshot, erased);
    html.push_str("<h2>Partitionnement</h2><ul>");
    for line in partitions {
        html.push_str("<li>");
        escape(html, &line);
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    if !preserved.is_empty() {
        html.push_str("<p>Disques conservés, ni partitionnés ni effacés : ");
        escape(html, &preserved.join(", "));
        html.push_str("</p>");
    }
    html.push_str("<p>Disque d’amorçage (GRUB) : ");
    match bootloader {
        Some(disk) => escape(html, &disk),
        None => html.push_str("choisi par le programme d’installation"),
    }
    html.push_str("</p>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{debian_media, html, DatabaseFile, INSTALLABLE};
    use hyper::StatusCode;

    // L’appareil de `INSTALLABLE`, avec un firmware, un second disque et un disque sans identité.
    const DISKS: &str = r#"UPDATE machines SET inventory_json='{"inventory":{"boot_mode":"BIOS"},"disks":[
        {"name":"sda","serial":"DEMO-01","size_bytes":64000000000,"identity":{"kind":"serial","value":"DEMO-01","status":"valid"}},
        {"name":"sdb","serial":"DEMO-02","size_bytes":32000000000,"identity":{"kind":"serial","value":"DEMO-02","status":"valid"}},
        {"name":"sdc","size_bytes":16000000000}]}' WHERE id=7;"#;

    const RECIPE_SDA: &str = r#"{"target_disks":["/dev/sda"],"disks":[{"path":"/dev/sda","partitions":[
        {"id":"bios","fs":"biosgrub","size_mb":1},
        {"id":"boot","fs":"ext4","mount":"/boot","size_mb":768},
        {"id":"root","fs":"ext4","mount":"/","fill":true}]}]}"#;

    const FROM_ZERO: &[(&str, &str)] = &[
        ("manual", "yes"),
        ("hostname", "srv-demo"),
        ("image", "1"),
        ("preset", ""),
        ("partition_recipe", RECIPE_SDA),
        ("admin_user_login", "exploitant"),
    ];
    const PASSWORD: &[(&str, &str)] = &[
        ("admin_user_password", "phrase-de-compte-demo"),
        ("admin_user_password_confirm", "phrase-de-compte-demo"),
    ];

    fn database(seed: &str) -> DatabaseFile {
        debian_media();
        DatabaseFile::new(&format!("{INSTALLABLE}{DISKS}{seed}"))
    }

    // `changes` remplace les champs de `FROM_ZERO` qui portent le même nom.
    fn post(file: &DatabaseFile, route: advanced::Route, changes: &[(&str, &str)]) -> (StatusCode, String) {
        let mut values = FROM_ZERO.to_vec();
        for (key, value) in changes {
            values.retain(|(name, _)| name != key);
            values.push((key, value));
        }
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values)
            .finish();
        let reply = advanced::submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap();
        (reply.status(), html(reply))
    }

    fn fingerprint(review: &str) -> String {
        review
            .split(r#"name="review" value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("review fingerprint")
            .to_owned()
    }

    // Vérifie puis confirme, comme les deux pages ; renvoie la page de vérification et la réponse.
    fn confirm(file: &DatabaseFile, plan: &[(&str, &str)], extra: &[(&str, &str)]) -> (String, StatusCode, String) {
        let (status, review) = post(file, advanced::Route::Review, plan);
        assert_eq!(status, StatusCode::OK, "{review}");
        let print = fingerprint(&review);
        let fields = [plan, &[("review", print.as_str())], extra].concat();
        let (status, page) = post(file, advanced::Route::Form, &fields);
        (review, status, page)
    }

    fn actions(file: &DatabaseFile) -> i64 {
        file.open()
            .query_row("SELECT COUNT(*) FROM actions", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn without_a_model_the_typed_plan_is_installed_on_the_disks_it_names() {
        let file = database("");

        let (review, status, page) = confirm(&file, &[], &[PASSWORD, &[("confirm", "yes")]].concat());

        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        assert!(review.contains("/dev/sda · boot · ext4 · /boot · 768 Mo"), "{review}");
        assert!(review.contains("/dev/sda · root · ext4 · / · espace restant"));
        assert!(review.contains("Disques conservés, ni partitionnés ni effacés : /dev/sdb, /dev/sdc"));
        assert!(review.contains("de /dev/sda</span>"));
        // « Non » par défaut : la case n’est jamais cochée d’avance.
        assert!(review.contains(r#"name="confirm" value="yes" required>"#));
        assert!(!review.contains("Disques à effacer"));
        let (preset, raw, menus): (Option<i64>, String, i64) = file
            .open()
            .query_row(
                "SELECT preset_id,install_config_json,
                        (SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'action:render_postboot:%')
                 FROM machines WHERE id=7",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((preset, menus), (None, 1));
        let snapshot: Value = serde_json::from_str(&raw).unwrap();
        let plan: Value = serde_json::from_str(snapshot["partition_custom_json"].as_str().unwrap()).unwrap();
        assert_eq!(plan["target_disk_identities"]["/dev/sda"]["value"], "DEMO-01");
        assert_eq!(snapshot["admin_user_login"], "exploitant");
        assert!(snapshot["admin_user_pwhash"].as_str().unwrap().starts_with("$6$"));
        assert_eq!(snapshot["pre_wipe_mode_json"], Value::Null);
        assert!(!raw.contains("phrase-de-compte"));
    }

    #[test]
    fn a_uefi_array_is_reviewed_with_grub_on_every_one_of_its_disks() {
        const MIRROR: &str = r#"{"target_disks":["/dev/sda","/dev/sdb"],"disks":[
            {"path":"/dev/sda","partitions":[
                {"id":"a1","fs":"efi","mount":"/boot/efi","size_mb":512},
                {"id":"a2","fs":"raid-member","fill":true}]},
            {"path":"/dev/sdb","partitions":[
                {"id":"b1","fs":"efi","mount":"/boot/efi","size_mb":512},
                {"id":"b2","fs":"raid-member","fill":true}]}],
            "raid_arrays":[{"name":"md0","level":1,"members":["a2","b2"]}]}"#;
        let file = database(
            r#"UPDATE machines SET inventory_json=replace(inventory_json,'"BIOS"','"UEFI"') WHERE id=7;"#,
        );

        let (status, review) = post(
            &file,
            advanced::Route::Review,
            &[("partition_recipe", MIRROR)],
        );

        assert_eq!(status, StatusCode::OK, "{review}");
        assert!(
            review.contains("/dev/sdb · b1 · efi · /boot/efi · 512 Mo"),
            "{review}"
        );
        assert!(review.contains("Disque d’amorçage (GRUB) : tous les disques de la grappe"));
    }

    #[test]
    fn every_erased_disk_is_named_and_needs_the_typed_word() {
        let file = database("");
        let plan = [("wipe_disk_0", ""), ("wipe_disk_1", "full:/dev/sdb:DEMO-02")];
        let confirmed = [PASSWORD, &[("confirm", "yes")]].concat();

        let (review, status, _) = confirm(&file, &plan, &confirmed);

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(actions(&file), 0);
        assert!(review.contains("sdb · DEMO-02 · effacement complet"), "{review}");
        assert!(review.contains("de /dev/sda, /dev/sdb</span>"));
        assert!(review.contains(r#"<input type="hidden" name="wipe_disk_1" value="full:/dev/sdb:DEMO-02">"#));

        let (_, status, page) = confirm(&file, &plan, &[&confirmed[..], &[("erase", "EFFACER")]].concat());

        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let (kind, chained): (String, String) = file
            .open()
            .query_row(
                "SELECT a.type,w.chain_install_config_json FROM actions a JOIN wipes w ON w.action_id=a.id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(kind, "reinstall");
        assert!(chained.contains("target_disk_identities"));
    }

    #[test]
    fn a_virtual_disk_is_erased_before_its_partitioning() {
        const WWID: &str = "NAA.00112233445566778899AABBCCDDEEFF";
        let wwid = format!(
            r#"{{"name":"sda","vendor":"Msft","model":"Virtual Disk","size_bytes":64000000000,
                "identity":{{"kind":"wwid","value":"{WWID}","source":"sysfs-wwid","status":"valid"}}}}"#
        );
        let sole = r#"{"name":"sda","size_bytes":64000000000}"#;
        for (disk, value, shown) in [
            (wwid.as_str(), WWID, WWID),
            (sole, "64000000000", "sans identifiant, seul disque de la machine"),
        ] {
            let file = database(&format!(
                r#"UPDATE machines SET inventory_json='{{"inventory":{{"boot_mode":"BIOS"}},"disks":[{disk}]}}' WHERE id=7;"#
            ));
            let choice = format!("partial:/dev/sda:{value}");
            let device = Device::get(&file.open(), 7).unwrap().unwrap();
            let page = html(form(&file.open(), 7, &device, false, &Draft::default()).unwrap());
            assert!(page.contains(&format!(r#"<option value="{choice}">"#)), "{page}");

            let confirmed = [PASSWORD, &[("confirm", "yes"), ("erase", "EFFACER")]].concat();
            let (review, status, page) = confirm(&file, &[("wipe_disk_0", choice.as_str())], &confirmed);

            assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
            assert!(review.contains(&format!("sda · {shown} · effacement partiel")), "{review}");
            let erased: String = file
                .open()
                .query_row("SELECT json_extract(disks_json,'$[0].identity.value') FROM wipes", [], |row| row.get(0))
                .unwrap();
            assert_eq!(erased, value);
        }
    }

    #[test]
    fn a_confirmation_without_consent_or_password_schedules_nothing() {
        let file = database("");

        for (extra, field) in [
            (PASSWORD.to_vec(), "confirm"),
            (vec![("confirm", "yes")], "admin_user_password"),
        ] {
            let (_, status, page) = confirm(&file, &[], &extra);

            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}");
            let tag = page
                .split('<')
                .find(|tag| tag.starts_with("input") && tag.contains(&format!(r#"name="{field}""#)))
                .unwrap();
            assert!(tag.contains(r#"aria-invalid="true""#), "{field}");
            assert!(!page.contains("phrase-de-compte"), "{field}");
        }
        assert_eq!(actions(&file), 0);
    }

    #[test]
    fn an_impossible_or_unverified_plan_is_refused_before_the_review() {
        let file = database("");
        let absent = RECIPE_SDA.replace("/dev/sda", "/dev/sdz");
        let unidentified = RECIPE_SDA.replace("/dev/sda", "/dev/sdc");
        let too_large = RECIPE_SDA.replace("\"size_mb\":768", "\"size_mb\":90000");
        for (change, expected) in [
            (("partition_recipe", ""), 422),
            (("partition_recipe", "{"), 422),
            (("partition_recipe", absent.as_str()), 422),
            (("partition_recipe", unidentified.as_str()), 409),
            (("partition_recipe", too_large.as_str()), 422),
            (("wipe_disk_1", "full:/dev/sdb:AUTRE"), 409),
            (("wipe_disk_1", "tout:/dev/sdb:DEMO-02"), 409),
            (("wipe_disk_1", "full:/dev/sdc:"), 409),
            (("admin_user_login", ""), 422),
            (("disk", "/dev/sda:DEMO-01"), 422),
            (("recipe_disk_0", "/dev/sda:DEMO-01"), 422),
            (("preset", "0"), 422),
        ] {
            let (status, page) = post(&file, advanced::Route::Review, &[change]);

            assert_eq!(status.as_u16(), expected, "{change:?}: {page}");
            assert!(page.contains(r#"<input type="hidden" name="manual" value="yes">"#), "{change:?}");
            assert!(!page.contains("Programmer l’installation"), "{change:?}");
        }
        // Le formulaire avancé n’accepte pas les champs du partitionnement manuel.
        let (status, _) = post(&file, advanced::Route::Review, &[("manual", ""), ("preset", "1")]);
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(actions(&file), 0);
    }

    #[test]
    fn a_disk_replaced_after_the_review_stops_the_confirmation() {
        for (plan, serial) in [
            (&[][..], "DEMO-01"),
            (&[("wipe_disk_1", "partial:/dev/sdb:DEMO-02")][..], "DEMO-02"),
        ] {
            let file = database("");
            let (_, review) = post(&file, advanced::Route::Review, plan);
            let print = fingerprint(&review);
            file.open()
                .execute("UPDATE machines SET inventory_json=replace(inventory_json,?1,'REMPLACE') WHERE id=7", [serial])
                .unwrap();

            let extra = [("review", print.as_str()), ("confirm", "yes"), ("erase", "EFFACER")];
            let (status, page) = post(&file, advanced::Route::Form, &[plan, PASSWORD, &extra].concat());

            assert_eq!(status, StatusCode::CONFLICT, "{serial}: {page}");
            assert_eq!(actions(&file), 0, "{serial}");
        }
    }

    #[test]
    fn a_model_that_requires_a_serial_number_stays_bound_to_that_disk() {
        let file = database(
            r#"UPDATE presets SET advanced_config_json='{"disk_target_constraints":{"/dev/sda":"DEMO-02"}}' WHERE id=1;"#,
        );

        let (status, page) = post(&file, advanced::Route::Review, &[("preset", "1")]);

        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("numéro de série DEMO-02"), "{page}");
        let moved = RECIPE_SDA.replace("/dev/sda", "/dev/sdb");
        let (status, page) = post(&file, advanced::Route::Review, &[("preset", "1"), ("partition_recipe", &moved)]);
        assert_eq!(status, StatusCode::OK, "{page}");
    }

    #[test]
    fn a_model_brings_its_account_while_the_typed_plan_stays_a_copy() {
        // The model's own pre-wipe is only a proposal of the form: nothing is chosen here.
        let file = database("UPDATE presets SET pre_wipe_mode='full' WHERE id=1;");
        let plan = [("preset", "1"), ("admin_user_login", "")];

        let (review, status, page) = confirm(&file, &plan, &[("confirm", "yes")]);

        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        assert!(!review.contains("Disques à effacer"));
        let (preset, login, mode, model): (i64, String, String, String) = file
            .open()
            .query_row(
                "SELECT m.preset_id,json_extract(m.install_config_json,'$.admin_user_login'),
                        json_extract(m.install_config_json,'$.partition_mode'),p.partition_mode
                 FROM machines m JOIN presets p ON p.id=m.preset_id WHERE m.id=7",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!((preset, login.as_str(), mode.as_str(), model.as_str()), (1, "technique", "custom", "default"));
    }

    #[test]
    fn the_form_offers_discovered_disks_with_no_erasure_by_default() {
        let file = database(&format!(
            "UPDATE presets SET partition_mode='custom',pre_wipe_mode='partial',partition_custom_json='{RECIPE_SDA}' WHERE id=1;"
        ));
        let db = file.open();
        let device = Device::get(&db, 7).unwrap().unwrap();

        let page = html(form(&db, 7, &device, false, &Draft::default()).unwrap());

        assert!(page.contains("data-debian-configurator data-device"));
        assert!(page.contains(r#"<option value="">De zéro, sans modèle</option>"#));
        assert!(page.contains(r#"data-plan="{&quot;"#));
        assert!(page.contains(r#"data-wipes="{&quot;*&quot;:&quot;partial&quot;}""#));
        for disk in ["sda:DEMO-01", "sdb:DEMO-02"] {
            assert!(page.contains(r#"<option value="">Aucun effacement préalable</option>"#));
            assert!(page.contains(&format!(r#"<option value="full:/dev/{disk}">"#)), "{disk}");
        }
        assert!(page.contains("/dev/sdc : identité non vérifiable"));
        assert!(!page.contains("full:/dev/sdc"));
    }
}
