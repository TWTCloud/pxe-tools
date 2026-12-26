// SPDX-License-Identifier: LGPL-3.0-only

// Disques de l’appareil attribués à ceux qu’une recette RAID ou LVM désigne.

use super::{escape, saved, Device, Draft, ErrorBox, Refusal, Saved};
use crate::migrations;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
};

const PREFIX: &str = "recipe_disk_";

// Choix faits par rang de disque dans la recette. Vide : la recette garde ses chemins.
#[derive(Default)]
pub(super) struct Choices(BTreeMap<usize, String>);

impl Choices {
    // Le rang porté par le nom d’un champ, pour les champs de ce formulaire.
    pub(super) fn rank(name: &str) -> Option<usize> {
        name.strip_prefix(PREFIX)
            .and_then(|rank| rank.parse().ok())
            .filter(|rank| *rank < 32)
    }

    // Faux quand le formulaire porte deux fois le même rang.
    pub(super) fn insert(&mut self, rank: usize, value: String) -> bool {
        self.0.insert(rank, value).is_none()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.values().all(String::is_empty)
    }

    pub(super) fn hidden_fields(&self, html: &mut String) {
        for (rank, value) in &self.0 {
            html.push_str(&format!(
                r#"<input type="hidden" name="{PREFIX}{rank}" value=""#
            ));
            escape(html, value);
            html.push_str(r#"">"#);
        }
    }

    // Réécrit la recette : chaque disque désigné devient le disque choisi, avec sa contrainte
    // et son pré-effacement. Les identités sont relevées ensuite, sur les disques retenus.
    pub(super) fn apply(&self, device: &Device, snapshot: &mut Value) -> Result<(), Refusal> {
        if self.is_empty() {
            return Ok(());
        }
        let stale = || {
            Refusal::conflict(
                "preset",
                "Un disque choisi ne correspond plus à la recette ou à l’inventaire. Choisissez à nouveau les disques.",
            )
        };
        let Some(mut plan) = decoded(&snapshot["partition_custom_json"]) else {
            return Err(stale());
        };
        let targets = paths(snapshot);
        if self.0.keys().any(|rank| *rank >= targets.len()) {
            return Err(stale());
        }
        let mut renames = HashMap::new();
        let mut used = HashSet::new();
        for (rank, path) in targets.iter().enumerate() {
            let chosen = match self.0.get(&rank).filter(|value| !value.is_empty()) {
                None => path.clone(),
                Some(value) => device
                    .disks()
                    .find(|(disk, serial, _)| *value == format!("{disk}:{serial}"))
                    .map(|(disk, _, _)| disk)
                    .ok_or_else(stale)?,
            };
            if !used.insert(chosen.clone()) {
                return Err(Refusal::invalid(
                    "preset",
                    "Choisissez un disque différent pour chaque disque de la recette.",
                ));
            }
            renames.insert(path.clone(), chosen);
        }
        let renamed = |path: &str| {
            renames
                .get(path)
                .cloned()
                .unwrap_or_else(|| path.to_owned())
        };
        if let Some(targets) = plan["target_disks"].as_array_mut() {
            for target in targets {
                *target = json!(renamed(target.as_str().unwrap_or_default()));
            }
        }
        if let Some(disks) = plan["disks"].as_array_mut() {
            for disk in disks {
                disk["path"] = json!(renamed(disk["path"].as_str().unwrap_or_default()));
            }
        }
        snapshot["partition_custom_json"] = json!(plan.to_string());
        if let Some(constraints) = snapshot["disk_target_constraints"].as_object() {
            let moved: Map<_, _> = constraints
                .iter()
                .map(|(path, serial)| (renamed(path), serial.clone()))
                .collect();
            snapshot["disk_target_constraints"] = Value::Object(moved);
        }
        if let Some(modes) = decoded(&snapshot["pre_wipe_mode_json"]) {
            if let Some(modes) = modes.as_object() {
                let listed = |name: &str| {
                    if name == "*" || name.starts_with("/dev/") {
                        name.to_owned()
                    } else {
                        format!("/dev/{name}")
                    }
                };
                // The recipe's own disks are written last: their mode follows them.
                let (followed, kept): (Vec<_>, Vec<_>) = modes
                    .iter()
                    .map(|(name, mode)| (listed(name), mode.clone()))
                    .partition(|(path, _)| renames.contains_key(path));
                let mut moved: Map<_, _> = kept.into_iter().collect();
                moved.extend(
                    followed
                        .into_iter()
                        .map(|(path, mode)| (renamed(&path), mode)),
                );
                snapshot["pre_wipe_mode_json"] = json!(Value::Object(moved).to_string());
            }
        }
        Ok(())
    }
}

fn decoded(raw: &Value) -> Option<Value> {
    serde_json::from_str(raw.as_str()?).ok()
}

// Les disques que la recette d’une configuration désigne.
fn paths(snapshot: &Value) -> Vec<String> {
    decoded(&snapshot["partition_custom_json"])
        .and_then(|plan| {
            plan["target_disks"].as_array().map(|targets| {
                targets
                    .iter()
                    .filter_map(|path| path.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

// Un bloc par recette proposée ; seul celui du modèle choisi est actif et envoyé.
pub(super) fn fields(
    db: &Connection,
    html: &mut String,
    device: &Device,
    draft: &Draft,
    models: &str,
    saved: Option<&Saved>,
) -> Result<(), ErrorBox> {
    let chosen = draft.value("preset", "");
    if let Some(saved) = saved {
        block(
            html,
            device,
            draft,
            saved::CHOICE,
            chosen,
            &paths(&saved.config),
            |path| saved.recipe_disk(device, path),
        )?;
    }
    let mut query = db.prepare(&format!(
        "SELECT id FROM presets WHERE {models} AND partition_mode='custom' ORDER BY name,id"
    ))?;
    let recipes = query
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for preset in recipes {
        let Some(snapshot) = migrations::snapshot_for_preset(db, preset)? else {
            continue;
        };
        block(
            html,
            device,
            draft,
            preset,
            chosen,
            &paths(&snapshot),
            |path| {
                device
                    .disks()
                    .find(|(disk, _, _)| disk == path)
                    .map(|(disk, serial, _)| format!("{disk}:{serial}"))
            },
        )?;
    }
    Ok(())
}

fn block(
    html: &mut String,
    device: &Device,
    draft: &Draft,
    preset: i64,
    chosen: &str,
    paths: &[String],
    proposed: impl Fn(&str) -> Option<String>,
) -> std::fmt::Result {
    if paths.is_empty() {
        return Ok(());
    }
    let active = chosen == preset.to_string();
    let closed = if active { "" } else { " hidden disabled" };
    write!(
        html,
        r#"<fieldset class="form-stack" data-recipe="{preset}"{closed}><legend>Disques de la recette</legend>"#
    )?;
    for (rank, path) in paths.iter().enumerate() {
        let name = format!("{PREFIX}{rank}");
        let submitted = draft.value(&name, "");
        let current = if active && !submitted.is_empty() {
            Some(submitted.to_owned())
        } else {
            proposed(path)
        };
        write!(
            html,
            r#"<div class="field"><label for="recipe-{preset}-{rank}">Disque utilisé à la place de "#
        )?;
        escape(html, path);
        write!(
            html,
            r#"</label><select id="recipe-{preset}-{rank}" name="{name}" required><option value="">Sélectionner</option>"#
        )?;
        for (disk, serial, _) in device.disks() {
            let value = format!("{disk}:{serial}");
            html.push_str(r#"<option value=""#);
            escape(html, &value);
            html.push('"');
            if current.as_deref() == Some(value.as_str()) {
                html.push_str(" selected");
            }
            html.push('>');
            escape(html, &device.disk_label(&disk, &serial));
            html.push_str("</option>");
        }
        html.push_str("</select></div>");
    }
    html.push_str("</fieldset>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{DatabaseFile, INSTALLABLE};

    const TWO_DISKS: &str = r#"UPDATE machines SET inventory_json='{"disks":[
        {"name":"sdb","serial":"DEMO-02","identity":{"kind":"serial","value":"DEMO-02","status":"valid"}},
        {"name":"sdc","serial":"DEMO-03","identity":{"kind":"serial","value":"DEMO-03","status":"valid"}}]}' WHERE id=7;"#;

    fn apply(choices: &[(usize, &str)], snapshot: &mut Value) -> Result<(), Refusal> {
        let file = DatabaseFile::new(&format!("{INSTALLABLE}{TWO_DISKS}"));
        let device = Device::get(&file.open(), 7).unwrap().unwrap();
        let mut chosen = Choices::default();
        for (rank, value) in choices {
            chosen.insert(*rank, (*value).to_owned());
        }
        chosen.apply(&device, snapshot)
    }

    fn mirrored() -> Value {
        let recipe = json!({"target_disks":["/dev/sda","/dev/sdb"],
            "disks":[{"path":"/dev/sda"},{"path":"/dev/sdb"}]});
        json!({
            "partition_custom_json": recipe.to_string(),
            "disk_target_constraints": {"/dev/sda":"DEMO-02"},
            "pre_wipe_mode_json": r#"{"sda":"full","sdb":"partial"}"#,
        })
    }

    #[test]
    fn constraints_and_pre_erasure_follow_the_recipe_disks() {
        let mut snapshot = mirrored();

        apply(
            &[(0, "/dev/sdb:DEMO-02"), (1, "/dev/sdc:DEMO-03")],
            &mut snapshot,
        )
        .unwrap();

        let plan = decoded(&snapshot["partition_custom_json"]).unwrap();
        assert_eq!(plan["target_disks"], json!(["/dev/sdb", "/dev/sdc"]));
        assert_eq!(plan["disks"][1]["path"], "/dev/sdc");
        assert_eq!(
            snapshot["disk_target_constraints"],
            json!({"/dev/sdb":"DEMO-02"})
        );
        assert_eq!(
            decoded(&snapshot["pre_wipe_mode_json"]).unwrap(),
            json!({"/dev/sdb":"full","/dev/sdc":"partial"})
        );
    }

    #[test]
    fn two_recipe_disks_never_share_a_device_disk_or_take_an_unknown_one() {
        for choices in [
            &[(0, "/dev/sdb:DEMO-02"), (1, "/dev/sdb:DEMO-02")][..],
            &[(0, "/dev/sdb:DEMO-09")][..],
            &[(2, "/dev/sdb:DEMO-02")][..],
        ] {
            assert!(apply(choices, &mut mirrored()).is_err(), "{choices:?}");
        }
    }
}
