// SPDX-License-Identifier: LGPL-3.0-only

// La dernière configuration Debian d’un appareil, reprise sans rien ressaisir.

use super::{escape, Device, Draft, ErrorBox, DEBIAN_IMAGES};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

// Valeur de la liste des modèles qui désigne la configuration enregistrée.
pub(super) const CHOICE: i64 = 0;

pub(super) const HELP: &str = r#"<small>La dernière configuration reprend les réglages de la précédente installation, même si le modèle a changé depuis. Un champ laissé vide la conserve ; choisissez un modèle pour repartir de zéro.</small>"#;

pub(super) struct Saved {
    // Le modèle de départ, sous lequel l’installation reste classée.
    pub(super) preset: i64,
    model: String,
    pub(super) config: Value,
}

impl Saved {
    // Absente sans modèle : une reprise ne fait pas revivre un modèle supprimé.
    pub(super) fn get(db: &Connection, id: i64) -> Result<Option<Self>, ErrorBox> {
        let row = db
            .query_row(
                "SELECT p.id,p.name,m.install_config_json,
                        (SELECT address FROM dhcp_reservations r WHERE r.machine_id=m.id)
                 FROM machines m JOIN presets p ON p.id=m.preset_id WHERE m.id=?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((preset, model, Some(raw), reservation)) = row else {
            return Ok(None);
        };
        let Ok(mut config) = serde_json::from_str::<Value>(&raw) else {
            return Ok(None);
        };
        if config["distro"] != "debian"
            || !matches!(config["variant"].as_str(), None | Some("debian"))
            || !matches!(
                config["partition_mode"].as_str(),
                Some("default" | "custom")
            )
            || config["codename"].as_str().is_none_or(str::is_empty)
            || !config["linux_deployment"].is_null()
        {
            return Ok(None);
        }
        let Some(entries) = config.as_object_mut() else {
            return Ok(None);
        };
        // Suivi de l’ancienne action et mot de passe root, redemandé à chaque installation.
        entries.retain(|key, _| {
            !key.starts_with('_')
                && !matches!(
                    key.as_str(),
                    "root_password_hash" | "root_password_cipher" | "review_boot_mode" | "wake_now"
                )
        });
        // Une réservation retirée depuis ferait refuser le preseed.
        if entries.get("dhcp_reserved_ip").and_then(Value::as_str) != reservation.as_deref() {
            entries.remove("dhcp_reserved_ip");
        }
        if let Some(plan) = entries
            .get("partition_custom_json")
            .filter(|plan| plan.is_object())
        {
            let plan = json!(plan.to_string());
            entries.insert("partition_custom_json".into(), plan);
        }
        Ok(Some(Self {
            preset,
            model,
            config,
        }))
    }

    // Le mode guidé n’applique ni recette ni pré-effacement.
    pub(super) fn guided(&self) -> bool {
        self.config["partition_mode"] == "default"
            && matches!(
                self.config["pre_wipe_mode"].as_str().unwrap_or_default(),
                "" | "aucun" | "none"
            )
            && self.config["pre_wipe_mode_json"]
                .as_str()
                .is_none_or(str::is_empty)
    }

    pub(super) fn series(&self) -> &str {
        self.config["codename"].as_str().unwrap_or_default()
    }

    // Première de la liste : reprendre est le geste courant d’une réinstallation.
    pub(super) fn option(&self) -> String {
        let mut html = format!(
            r#"<option value="{CHOICE}" data-saved data-system="debian" data-version="" data-series=""#
        );
        escape(&mut html, self.series());
        if self.opens_root() {
            html.push_str(r#"" data-root="yes"#);
        }
        html.push_str(r#"">Dernière configuration de cet appareil · "#);
        escape(&mut html, &self.model);
        html.push_str("</option>");
        html
    }

    fn opens_root(&self) -> bool {
        self.config["root_login_mode"] != "disabled"
    }

    // Le disque est reconnu à son identité, pas à son chemin.
    fn disk(&self, device: &Device) -> Option<String> {
        disk_with(device, &self.config["system_disk_identity"])
    }

    // Ce que la nouvelle console propose de reprendre, avec les préremplissages des pages.
    pub(super) fn described(
        &self,
        db: &Connection,
        device: &Device,
        arch: &str,
    ) -> Result<Value, ErrorBox> {
        Ok(json!({
            "model": self.model,
            "series": self.series(),
            "account": self.config["admin_user_login"].as_str().unwrap_or_default(),
            "root_login": self.opens_root(),
            "image": self.image(db, arch)?.map(|image| image.to_string()),
            "disk": self.disk(device),
        }))
    }

    // Choix proposés à la première ouverture.
    pub(super) fn prefill(
        &self,
        db: &Connection,
        device: &Device,
        arch: &str,
    ) -> Result<Draft, ErrorBox> {
        let mut values = vec![("preset", CHOICE.to_string())];
        if let Some(image) = self.image(db, arch)? {
            values.push(("image", image.to_string()));
        }
        if let Some(disk) = self.disk(device) {
            values.push(("disk", disk));
        }
        Ok(Draft::prefill(values))
    }

    // Le disque de l’appareil qui tenait ce chemin de la recette, où qu’il soit maintenant.
    pub(super) fn recipe_disk(&self, device: &Device, path: &str) -> Option<String> {
        disk_with(device, &self.plan()["target_disk_identities"][path])
    }

    fn plan(&self) -> Value {
        self.config["partition_custom_json"]
            .as_str()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default()
    }

    // La même version si elle est encore prête, sinon la plus récente de la série.
    fn image(&self, db: &Connection, arch: &str) -> Result<Option<i64>, ErrorBox> {
        let mut query = db.prepare(&format!(
            "SELECT id FROM os_images WHERE arch=?1 AND codename=?2 AND {DEBIAN_IMAGES}
             ORDER BY version_full=?3 DESC,id DESC"
        ))?;
        let images = query.query_map(
            params![arch, self.series(), self.config["version_full"].as_str()],
            |row| row.get::<_, i64>(0),
        )?;
        for image in images {
            let image = image?;
            if crate::images::downloaded_assets_ready(db, image)? {
                return Ok(Some(image));
            }
        }
        Ok(None)
    }

    // La recette reprise vise des disques précis : un chemin passé à un autre disque serait effacé.
    pub(super) fn same_disks(&self, bound: &Value) -> bool {
        let saved = self.plan();
        bound["target_disk_identities"]
            .as_object()
            .is_some_and(|targets| {
                targets.iter().all(|(path, identity)| {
                    same_identity(identity, &saved["target_disk_identities"][path.as_str()])
                })
            })
    }
}

fn disk_with(device: &Device, proof: &Value) -> Option<String> {
    device
        .disks()
        .find(|(_, _, identity)| same_identity(identity, proof))
        .map(|(path, serial, _)| format!("{path}:{serial}"))
}

fn same_identity(first: &Value, second: &Value) -> bool {
    first["value"].is_string()
        && first["value"] == second["value"]
        && first["kind"] == second["kind"]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{DatabaseFile, INSTALLABLE};

    fn stored(config: Value, preset: &str) -> Option<Saved> {
        let file = DatabaseFile::new(&format!(
            "{INSTALLABLE} UPDATE machines SET preset_id={preset},install_config_json='{config}' WHERE id=7;"
        ));
        Saved::get(&file.open(), 7).unwrap()
    }

    fn debian() -> Value {
        json!({"distro":"debian","partition_mode":"default","codename":"trixie"})
    }

    #[test]
    fn the_copy_leaves_behind_the_root_password_and_the_tracking_of_its_action() {
        let mut config = debian();
        for (key, value) in [
            ("root_password_hash", "$6$demo"),
            ("_pending_action_id", "4"),
            ("review_boot_mode", "UEFI"),
            ("dhcp_reserved_ip", "192.0.2.50"),
        ] {
            config[key] = json!(value);
        }

        let saved = stored(config, "1").expect("saved configuration");

        assert_eq!(saved.config, debian());
    }

    #[test]
    fn nothing_is_taken_back_without_its_model_or_from_another_system() {
        assert!(stored(debian(), "NULL").is_none());
        for (key, value) in [
            ("distro", json!("ubuntu")),
            ("linux_deployment", json!({})),
            ("codename", json!("")),
        ] {
            let mut config = debian();
            config[key] = value;
            assert!(stored(config, "1").is_none(), "{key}");
        }
    }

    #[test]
    fn a_recipe_path_passed_to_another_disk_is_refused() {
        let identities = |value: &str| json!({"target_disk_identities":{"/dev/sda":{"kind":"serial","value":value}}});
        let saved = Saved {
            preset: 1,
            model: "Debian 13".into(),
            config: json!({"partition_custom_json": identities("DEMO-01").to_string()}),
        };

        assert!(saved.same_disks(&identities("DEMO-01")));
        assert!(!saved.same_disks(&identities("DEMO-02")));
        assert!(!saved.same_disks(&json!({})));
    }
}
