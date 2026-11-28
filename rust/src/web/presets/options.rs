// SPDX-License-Identifier: LGPL-3.0-only

use super::{enqueue, invalid, not_found, repository_configured, ROUTE};
use crate::web::{
    admin::escape,
    plain,
    setup::redirect,
    ui::{page, ConsoleSection},
    ErrorBox, Reply,
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{Map, Value};
use std::{collections::HashMap, fmt::Write, path::Path};

const PLAN_LIMIT: usize = 24 * 1024;

#[derive(Clone, Copy)]
enum Control {
    Text(&'static str),
    List(&'static str),
    Switch,
    Choice(&'static [(&'static str, &'static str)]),
}

use Control::*;

const GROUPS: &[(&str, &str, &[(&str, &str, Control)])] = &[
    (
        "localization",
        "Langue et clavier",
        &[
            ("locale", "Locale", Text("fr_FR.UTF-8")),
            ("language", "Langue", Text("fr")),
            ("country", "Pays", Text("FR")),
            ("keymap", "Disposition du clavier", Text("fr(latin9)")),
            (
                "keymap_toggle",
                "Raccourci de changement de disposition",
                Text(""),
            ),
            (
                "supported_locales",
                "Locales supplémentaires",
                List("en_US.UTF-8"),
            ),
            (
                "console_ask_detect",
                "Demander la détection du clavier",
                Switch,
            ),
        ],
    ),
    (
        "timezone",
        "Horloge",
        &[
            ("zone", "Fuseau horaire", Text("Europe/Paris")),
            ("utc", "Horloge matérielle en UTC", Switch),
            ("ntp", "Activer la synchronisation NTP", Switch),
            ("ntp_server", "Serveur NTP", Text("")),
        ],
    ),
    (
        "mirror",
        "Miroir Debian",
        &[
            ("hostname", "Hôte du miroir", Text("deb.debian.org")),
            ("directory", "Répertoire du miroir", Text("/debian")),
            (
                "proxy",
                "Proxy HTTP du miroir",
                Text("http://proxy.example:3128"),
            ),
        ],
    ),
    (
        "packages",
        "Paquets et mises à jour",
        &[
            (
                "tasksel",
                "Tâches Debian à installer",
                List("ssh-server, standard"),
            ),
            (
                "pkgsel_include",
                "Paquets supplémentaires",
                List("sudo openssh-server python3 ca-certificates curl"),
            ),
            (
                "install_recommends",
                "Installer les paquets recommandés",
                Switch,
            ),
            (
                "upgrade",
                "Mise à niveau pendant l’installation",
                Choice(&[
                    ("none", "Aucune"),
                    ("safe-upgrade", "Mise à niveau simple"),
                    ("full-upgrade", "Mise à niveau complète"),
                ]),
            ),
            (
                "update_policy",
                "Mises à jour automatiques",
                Choice(&[
                    ("none", "Désactivées"),
                    ("unattended-upgrades", "unattended-upgrades"),
                    ("landscape", "Landscape"),
                ]),
            ),
            ("popcon", "Participer à popularity-contest", Switch),
        ],
    ),
    (
        "apt",
        "Dépôts et microprogrammes",
        &[
            ("non_free_firmware", "Activer non-free-firmware", Switch),
            ("contrib", "Activer contrib", Switch),
            ("non_free", "Activer non-free", Switch),
            (
                "hw_detect_load_firmware",
                "Charger les microprogrammes détectés",
                Switch,
            ),
            ("services_select", "Services APT", List("security, updates")),
            (
                "security_host",
                "Hôte du dépôt de sécurité",
                Text("security.debian.org"),
            ),
        ],
    ),
    (
        "bootloader",
        "Chargeur GRUB",
        &[
            (
                "only_debian",
                "Installer GRUB si Debian est le seul système",
                Switch,
            ),
            (
                "with_other_os",
                "Autoriser GRUB en présence d’un autre système",
                Switch,
            ),
        ],
    ),
    (
        "finish",
        "Fin de l’installation",
        &[("eject_cdrom", "Éjecter le média d’installation", Switch)],
    ),
];

fn display(value: Option<&Value>, control: Control) -> String {
    match value {
        Some(value) if matches!(control, Switch) => crate::php_truthy(value).to_string(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        Some(Value::String(value)) => value.clone(),
        _ => String::new(),
    }
}

fn option(html: &mut String, current: &str, value: &str, label: &str) -> std::fmt::Result {
    let selected = if current == value { " selected" } else { "" };
    html.push_str(r#"<option value=""#);
    escape(html, value);
    write!(html, r#""{selected}>"#)?;
    escape(html, label);
    html.push_str("</option>");
    Ok(())
}

fn read(db: &Connection, id: i64) -> Result<Option<Map<String, Value>>, ErrorBox> {
    let raw: Option<Option<String>> = db.query_row(
        "SELECT advanced_config_json FROM presets WHERE id=?1 AND distro='debian' AND variant='debian'",
        [id], |row| row.get(0),
    ).optional()?;
    match raw {
        None => Ok(None),
        Some(None) => Ok(Some(Map::new())),
        Some(Some(raw)) if matches!(raw.trim(), "" | "[]" | "{}") => Ok(Some(Map::new())),
        Some(Some(raw)) => Ok(Some(serde_json::from_str(&raw)?)),
    }
}

fn plans(db: &Connection, id: i64) -> rusqlite::Result<(String, String, Value)> {
    db.query_row(
        "SELECT p.partition_mode,COALESCE(p.partition_custom_json,''),m.inventory_json
         FROM presets p LEFT JOIN machines m ON m.id=p.based_on_machine_id WHERE p.id=?1",
        [id],
        |row| {
            let inventory = row
                .get::<_, Option<String>>(2)?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            Ok((row.get(0)?, row.get(1)?, inventory))
        },
    )
}

fn plan_field(html: &mut String, name: &str, label: &str, current: &str) -> std::fmt::Result {
    write!(
        html,
        r#"<div class="field"><label for="option-{name}">{label}</label>
<textarea id="option-{name}" name="{name}" rows="8" maxlength="{PLAN_LIMIT}" spellcheck="false">"#
    )?;
    escape(html, current);
    html.push_str("</textarea></div>");
    Ok(())
}

fn plan_text(value: &Value) -> Result<String, serde_json::Error> {
    if value.is_null() {
        Ok(String::new())
    } else {
        serde_json::to_string_pretty(value)
    }
}

fn validation_error(message: &str) -> Reply {
    let mut reply = plain(StatusCode::UNPROCESSABLE_ENTITY, "");
    *reply.body_mut() = crate::web::bytes(format!("{message}\n"));
    reply
}

pub(super) fn serve(
    db: &Connection,
    path: &Path,
    id: i64,
    form: Option<&[u8]>,
) -> Result<Reply, ErrorBox> {
    let Some(form) = form else {
        let Some(config) = read(db, id)? else {
            return Ok(not_found());
        };
        let mut html = format!(
            r#"<nav class="page-links"><a href="{ROUTE}/{id}">Retour au modèle</a> · <a href="/settings/ansible">Dépôt Git et Ansible</a></nav>
<form class="form-stack" method="post" action="{ROUTE}/{id}/options">"#
        );
        for &(group, name, fields) in GROUPS {
            write!(
                html,
                r#"<fieldset class="panel"><legend>{name}</legend><div class="panel-grid">"#
            )?;
            for &(key, label, control) in fields {
                let current = display(config.get(group).and_then(|group| group.get(key)), control);
                write!(
                    html,
                    r#"<div class="field"><label for="option-{key}">{label}</label>"#
                )?;
                match control {
                    Text(default) | List(default) => {
                        write!(html, r#"<input id="option-{key}" name="{key}" value=""#)?;
                        escape(&mut html, &current);
                        html.push_str(r#"" placeholder=""#);
                        escape(&mut html, default);
                        html.push_str(r#"" maxlength="1024">"#);
                    }
                    Switch | Choice(_) => {
                        write!(html, r#"<select id="option-{key}" name="{key}">"#)?;
                        option(&mut html, &current, "", "Par défaut")?;
                        let choices = match control {
                            Switch => &[("true", "Oui"), ("false", "Non")][..],
                            Choice(choices) => choices,
                            _ => unreachable!(),
                        };
                        if !current.is_empty()
                            && !choices.iter().any(|(value, _)| *value == current)
                        {
                            option(&mut html, &current, &current, &current)?;
                        }
                        for &(value, label) in choices {
                            option(&mut html, &current, value, label)?;
                        }
                        html.push_str("</select>");
                    }
                }
                html.push_str("</div>");
            }
            html.push_str("</div></fieldset>");
        }
        let (partition_mode, recipe, _) = plans(db, id)?;
        let recipe = serde_json::from_str::<Value>(&recipe)
            .ok()
            .map(|plan| plan_text(&plan))
            .transpose()?
            .unwrap_or(recipe);
        let network = plan_text(config.get("network").unwrap_or(&Value::Null))?;
        write!(
            html,
            r#"<details class="panel"><summary>Partitionnement et réseau avancés</summary>
<p>Les modèles d’installation avancée peuvent reprendre les plans JSON exportés par PXE Tools. Vérifiez les disques et les interfaces dans l’inventaire lors de la programmation.</p>
<div class="field"><label for="option-partition-mode">Partitionnement</label>
<select id="option-partition-mode" name="partition_mode">"#
        )?;
        option(&mut html, &partition_mode, "default", "LVM guidé")?;
        option(
            &mut html,
            &partition_mode,
            "custom",
            "Recette personnalisée",
        )?;
        html.push_str("</select></div>");
        plan_field(
            &mut html,
            "partition_recipe",
            "Recette des disques (partition_custom_json)",
            &recipe,
        )?;
        plan_field(
            &mut html,
            "network_plan",
            "Plan d’interfaces (advanced_config_json.network)",
            &network,
        )?;
        html.push_str("</details>");
        write!(
            html,
            r#"<p class="muted">Un champ vide utilise le réglage par défaut.</p><div class="form-actions"><button>Enregistrer</button>
<a class="button button--quiet" href="{ROUTE}/{id}">Retour au modèle</a></div></form>"#
        )?;
        return Ok(page(
            ConsoleSection::Presets,
            "Réglages de déploiement Debian",
            &html,
        ));
    };
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(form) {
        if (!matches!(
            name.as_ref(),
            "partition_mode" | "partition_recipe" | "network_plan"
        ) && !GROUPS
            .iter()
            .any(|(_, _, choices)| choices.iter().any(|(key, _, _)| *key == name)))
            || fields.insert(name, value).is_some()
        {
            return Ok(invalid());
        }
    }
    if fields.is_empty() {
        return Ok(invalid());
    }
    let mut target = crate::connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(mut config) = read(&tx, id)? else {
        return Ok(not_found());
    };
    for &(group, _, choices) in GROUPS {
        for &(key, _, control) in choices {
            let Some(value) = fields.get(key).map(|value| value.trim()) else {
                continue;
            };
            if value.len() > 1024 || value.chars().any(char::is_control) {
                return Ok(invalid());
            }
            if display(
                config.get(group).and_then(|section| section.get(key)),
                control,
            ) == value
            {
                continue;
            }
            if value.is_empty() {
                if let Some(section) = config.get_mut(group).and_then(Value::as_object_mut) {
                    section.remove(key);
                    if section.is_empty() {
                        config.remove(group);
                    }
                }
                continue;
            }
            let value = match control {
                List(_) => {
                    let entries: Vec<_> = value
                        .split(|c: char| c == ',' || c.is_ascii_whitespace())
                        .filter(|part| !part.is_empty())
                        .collect();
                    if entries.is_empty()
                        || entries.iter().any(|entry| {
                            !entry
                                .as_bytes()
                                .first()
                                .is_some_and(u8::is_ascii_alphanumeric)
                                || !entry.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric() || b".+-_@".contains(&byte)
                                })
                        })
                    {
                        return Ok(invalid());
                    }
                    serde_json::json!(entries)
                }
                Switch => match value.parse::<bool>() {
                    Ok(value) => Value::Bool(value),
                    _ => return Ok(invalid()),
                },
                Choice(options) if !options.iter().any(|(key, _)| *key == value) => {
                    return Ok(invalid())
                }
                _ => {
                    if key == "directory"
                        && (!value.starts_with('/')
                            || !value.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || b"/._-".contains(&byte)
                            }))
                    {
                        return Ok(invalid());
                    }
                    Value::String(value.to_owned())
                }
            };
            let section = config
                .entry(group)
                .or_insert_with(|| Value::Object(Map::new()));
            let Some(section) = section.as_object_mut() else {
                return Ok(plain(
                    StatusCode::CONFLICT,
                    "Réglage historique incompatible avec ce formulaire\n",
                ));
            };
            section.insert(key.to_owned(), value);
        }
    }
    let mut partition = None;
    if fields.contains_key("partition_mode")
        || fields.contains_key("partition_recipe")
        || fields.contains_key("network_plan")
    {
        let (mode, raw_recipe, inventory) = plans(&tx, id)?;
        let new_mode = fields
            .get("partition_mode")
            .map_or(mode.as_str(), |value| value.as_ref());
        let read_plan = |key| -> Result<Option<Value>, &'static str> {
            fields
                .get(key)
                .map(|value| {
                    let value = value.trim();
                    if value.is_empty() {
                        return Ok(Value::Null);
                    }
                    if value.len() > PLAN_LIMIT {
                        return Err("Le plan JSON est trop volumineux.");
                    }
                    serde_json::from_str::<Value>(value)
                        .ok()
                        .and_then(|plan| match plan {
                            Value::Object(_) => Some(plan),
                            Value::Array(items) if items.is_empty() => Some(Value::Null),
                            _ => None,
                        })
                        .ok_or("Un plan JSON doit être un objet valide.")
                })
                .transpose()
        };
        let network = match read_plan("network_plan") {
            Ok(network) => network,
            Err(error) => return Ok(validation_error(error)),
        };
        let recipe = match read_plan("partition_recipe") {
            Ok(recipe) => recipe,
            Err(error) => return Ok(validation_error(error)),
        };
        let existing = serde_json::from_str::<Value>(&raw_recipe).unwrap_or_default();
        let candidate = recipe.as_ref().unwrap_or(&existing);
        if !matches!(new_mode, "default" | "custom") {
            return Ok(invalid());
        }
        if new_mode == "default" && mode == "custom" {
            if network
                .as_ref()
                .or_else(|| config.get("network"))
                .is_some_and(|plan| !plan.is_null())
            {
                return Ok(validation_error(
                    "Effacez le plan réseau avant de revenir au LVM guidé.",
                ));
            }
            config.remove("disk_target_constraints");
        }
        if let Some(changed) = network.filter(|new| {
            Some(new) != config.get("network")
                && !(new.is_null() && !config.contains_key("network"))
        }) {
            if changed.is_null() {
                config.remove("network");
            } else if new_mode != "custom" {
                return Ok(validation_error(
                    "Le plan d’interfaces s’applique à une recette de partitions personnalisée.",
                ));
            } else if let Err(error) = crate::preset_import::validate_network(&changed, &inventory)
            {
                return Ok(validation_error(&error.to_string()));
            } else {
                config.insert("network".to_owned(), changed);
            }
        }
        if new_mode != mode || candidate != &existing {
            let next = if new_mode == "custom" {
                match crate::preset_import::validated_partition(
                    candidate,
                    &inventory,
                    config
                        .get("disk_target_constraints")
                        .unwrap_or(&Value::Null),
                ) {
                    Ok(plan) => Some(serde_json::to_string(&plan)?),
                    Err(error) => return Ok(validation_error(&error.to_string())),
                }
            } else {
                None
            };
            partition = Some((new_mode.to_owned(), next));
        }
    }
    let json = Value::Object(config);
    if let Err(error) = crate::preset_import::validate_advanced(&json) {
        return Ok(validation_error(&error.to_string()));
    }
    tx.execute(
        "UPDATE presets SET advanced_config_json=NULLIF(?2,'{}'),updated_at=CURRENT_TIMESTAMP WHERE id=?1",
        params![id, serde_json::to_string(&json)?],
    )?;
    if let Some((mode, recipe)) = partition {
        tx.execute(
            "UPDATE presets SET partition_mode=?2,partition_custom_json=?3 WHERE id=?1",
            params![id, mode, recipe],
        )?;
    }
    if repository_configured(&tx)? {
        enqueue(
            &tx,
            &format!("preset:push_github:{id}"),
            "Synchronisation du modèle demandée",
        )?;
    }
    tx.commit()?;
    Ok(redirect(
        StatusCode::SEE_OTHER,
        format!("{ROUTE}/{id}/options"),
    ))
}
