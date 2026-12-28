// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    correction_notice, forbidden, not_found, push_job, repository_configured, unknown_model, unprocessable, Outcome,
    ROUTE,
};
use crate::web::{admin::escape, devices::Refusal, setup::redirect, ui::debian_configurator, ErrorBox, Reply};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::{borrow::Cow, collections::HashMap, fmt::Write, path::Path};

pub(in crate::web) type Fields<'a> = HashMap<Cow<'a, str>, Cow<'a, str>>;

const INSTALLER_CHOICE: &str = "choix de l’installateur";
const PLAN_LIMIT: usize = 24 * 1024;
const REMOTE_KEYS_HELP: &str =
    "Une URL par ligne, suivie d’un libellé facultatif. Exemple : https://example.net/keys.pub Contact technique";

#[derive(Clone, Copy)]
pub(in crate::web) enum Control {
    // The text is an example, for the settings without a default value.
    Text(&'static str),
    List(&'static str),
    Switch,
    Choice(&'static [(&'static str, &'static str)]),
    RemoteKeys,
}

use Control::*;

pub(in crate::web) const GROUPS: &[(&str, &str, &[(&str, &str, Control)])] = &[
    (
        "localization",
        "Langue et clavier",
        &[
            ("locale", "Locale", Text("")),
            ("language", "Langue", Text("fr")),
            ("country", "Pays", Text("FR")),
            ("keymap", "Disposition du clavier", Text("")),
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
            ("zone", "Fuseau horaire", Text("")),
            ("utc", "Horloge matérielle en UTC", Switch),
            ("ntp", "Activer la synchronisation NTP", Switch),
            ("ntp_server", "Serveur NTP", Text("")),
        ],
    ),
    (
        "mirror",
        "Miroir Debian",
        &[
            ("mirror_country", "Pays du miroir", Text("")),
            ("hostname", "Hôte du miroir", Text("")),
            ("directory", "Répertoire du miroir", Text("")),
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
                List(""),
            ),
            (
                "pkgsel_include",
                "Paquets supplémentaires",
                List(""),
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
            ("popcon", "Envoyer des statistiques d’usage à Debian (popularity-contest)", Switch),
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
            (
                "services_select",
                "Dépôts Debian complémentaires (services APT)",
                List("security, updates"),
            ),
            (
                "disable_services",
                "Désactiver les dépôts Debian complémentaires",
                Switch,
            ),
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
            ("bootdev", "Disque de destination de GRUB", Text("")),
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
        &[
            ("eject_cdrom", "Éjecter le média d’installation", Switch),
            (
                "reboot",
                "Une fois l’installation terminée",
                Choice(&[
                    ("note", "Redémarrer automatiquement"),
                    ("prompt", "Afficher le message avant de redémarrer"),
                    ("none", "Arrêter après l’installation"),
                ]),
            ),
        ],
    ),
    (
        "post_install",
        "Clés SSH après installation",
        &[(
            "remote_pubkey_urls",
            "URL HTTPS des clés publiques",
            RemoteKeys,
        )],
    ),
];

fn help(key: &str, default: &str, example: &str) -> String {
    let empty = match key {
        "language" | "country" => "valeur déduite de la locale",
        "supported_locales" => "aucune",
        "mirror_country" => "manual, pour utiliser l’hôte indiqué",
        "proxy" => "aucun proxy",
        "bootdev" => "default, le disque choisi par l’installateur ou tous ceux d’une grappe RAID",
        _ if default.is_empty() => INSTALLER_CHOICE,
        _ => default,
    };
    let example = match example {
        "" => String::new(),
        example => format!("Exemple : {example}. "),
    };
    format!("{example}Si vide : {empty}.")
}

fn lower_first(label: &str) -> String {
    let mut letters = label.chars();
    letters
        .next()
        .map_or_else(String::new, |first| first.to_lowercase().chain(letters).collect())
}

fn display(value: Option<&Value>, control: Control) -> String {
    match value {
        Some(value) if matches!(control, Switch) => crate::php_truthy(value).to_string(),
        Some(value) if matches!(control, RemoteKeys) => crate::pxe::array_values(value)
            .filter_map(|key| {
                key.as_str().or_else(|| key["url"].as_str()).map(|url| {
                    key["label"]
                        .as_str()
                        .filter(|label| !label.is_empty())
                        .map_or_else(|| url.to_owned(), |label| format!("{url} {label}"))
                })
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        Some(Value::String(value)) => value.clone(),
        _ => String::new(),
    }
}

// The installation keeps the empty values of three settings instead of the default ones.
fn applied_default(defaults: &Value, group: &str, key: &str, control: Control, stored: Option<&Value>) -> String {
    match stored {
        Some(_) if display(stored, control).is_empty() && matches!(key, "tasksel" | "pkgsel_include" | "upgrade") => {
            String::new()
        }
        _ => display(
            defaults[group]
                .get(config_key(key))
                .filter(|value| !value.is_null()),
            control,
        ),
    }
}

// The entries of a list to choose from: first what leaving it empty applies, then an unknown saved value.
fn listed(key: &str, control: Control, default: &str, current: &str) -> Vec<(String, String)> {
    let choices = match control {
        Switch => &[("true", "Oui"), ("false", "Non")][..],
        Choice(choices) => choices,
        _ => return Vec::new(),
    };
    let applied = choices
        .iter()
        .find(|(value, _)| *value == default)
        .map_or_else(
            || match key {
                "disable_services" => "non".to_owned(),
                _ => INSTALLER_CHOICE.to_owned(),
            },
            |(_, label)| lower_first(label),
        );
    let mut entries = vec![(String::new(), format!("Par défaut ({applied})"))];
    if !current.is_empty() && !choices.iter().any(|(value, _)| *value == current) {
        entries.push((current.to_owned(), current.to_owned()));
    }
    entries.extend(choices.iter().map(|&(value, label)| (value.to_owned(), label.to_owned())));
    entries
}

pub(in crate::web) fn option(
    html: &mut String,
    current: &str,
    value: &str,
    label: &str,
) -> std::fmt::Result {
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

fn plans(db: &Connection, id: i64) -> rusqlite::Result<(String, String, String, Value)> {
    db.query_row(
        "SELECT p.partition_mode,COALESCE(p.partition_custom_json,''),
                COALESCE(NULLIF(p.pre_wipe_mode_json,''),p.pre_wipe_mode,'aucun'),m.inventory_json
         FROM presets p LEFT JOIN machines m ON m.id=p.based_on_machine_id WHERE p.id=?1",
        [id],
        |row| {
            let inventory = row
                .get::<_, Option<String>>(3)?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, inventory))
        },
    )
}

// The four plans as the forms show them, with the inventory of the reference device.
struct Storage {
    mode: String,
    recipe: String,
    network: String,
    constraints: String,
    wipe: String,
    inventory: Value,
}

fn storage(db: &Connection, id: i64, config: &Map<String, Value>) -> Result<Storage, ErrorBox> {
    let (mode, recipe, pre_wipe, inventory) = plans(db, id)?;
    let recipe = serde_json::from_str::<Value>(&recipe)
        .ok()
        .map(|plan| plan_text(&plan))
        .transpose()?
        .unwrap_or(recipe);
    Ok(Storage {
        mode,
        recipe,
        network: plan_text(config.get("network").unwrap_or(&Value::Null))?,
        constraints: plan_text(config.get("disk_target_constraints").unwrap_or(&Value::Null))?,
        wipe: wipe_json(&pre_wipe)?,
        inventory,
    })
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

fn reenter_field(name: &str) -> bool {
    matches!(
        name,
        "proxy"
            | "remote_pubkey_urls"
            | "admin_user_pubkeys"
            | "partition_recipe"
            | "network_plan"
            | "disk_constraints"
            | "wipe_plan"
    )
}

pub(in crate::web) fn config_key(key: &str) -> &str {
    if key == "mirror_country" {
        "country"
    } else {
        key
    }
}

fn wipe_json(raw: &str) -> Result<String, serde_json::Error> {
    match raw.trim() {
        "" | "aucun" | "none" | "[]" | "{}" => Ok(String::new()),
        mode @ ("partial" | "full") => plan_text(&serde_json::json!({"*":mode})),
        raw => serde_json::from_str(raw)
            .and_then(|value| plan_text(&value))
            .or_else(|_| Ok(raw.to_owned())),
    }
}

fn remote_keys(input: &str) -> Option<Value> {
    let mut keys = Vec::new();
    for line in input.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (url, label) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let uri = url.parse::<hyper::Uri>().ok()?;
        if uri.scheme_str() != Some("https")
            || !uri
                .authority()
                .is_some_and(|host| !host.as_str().contains('@'))
            || uri.path() == "/"
            || !url
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._~/:?=&-+%".contains(&byte))
            || label.trim().chars().any(char::is_control)
            || keys.len() >= 16
        {
            return None;
        }
        keys.push(serde_json::json!({"url":url, "label":label.trim()}));
    }
    Some(Value::Array(keys))
}

// Bounds shared by the model form and by the settings of one installation.
pub(in crate::web) fn within_limits(control: Control, value: &str) -> bool {
    let wide = matches!(control, RemoteKeys);
    value.len() <= if wide { 8192 } else { 1024 }
        && !value
            .chars()
            .any(|ch| ch.is_control() && !(wide && matches!(ch, '\r' | '\n')))
}

// What the advanced configuration records for a setting that is not empty.
pub(in crate::web) fn parsed_setting(
    control: Control,
    key: &str,
    value: &str,
) -> Result<Value, &'static str> {
    const UNREADABLE: &str = "Vérifiez les champs du formulaire.";
    Ok(match control {
        RemoteKeys => remote_keys(value)
            .ok_or("Renseignez des URL HTTPS de clés publiques valides, une par ligne.")?,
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
                return Err(UNREADABLE);
            }
            serde_json::json!(entries)
        }
        Switch => Value::Bool(value.parse().map_err(|_| UNREADABLE)?),
        Choice(options) if !options.iter().any(|(choice, _)| *choice == value) => {
            return Err(UNREADABLE)
        }
        _ => {
            if key == "directory"
                && (!value.starts_with('/')
                    || !value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte)))
            {
                return Err(UNREADABLE);
            }
            Value::String(value.to_owned())
        }
    })
}

fn render(
    db: &Connection,
    id: i64,
    can_use_inventory: bool,
    correction: Option<(&Fields<'_>, &str)>,
) -> Result<Reply, ErrorBox> {
    let Some(config) = read(db, id)? else {
        return Ok(not_found());
    };
    let correcting = correction.is_some();
    let draft = |key| {
        correction
            .and_then(|(fields, _)| fields.get(key))
            .map(|value| value.as_ref())
    };
    let mut html = correction.map_or_else(String::new, |(_, message)| correction_notice(message));
    write!(
        html,
        r#"<nav class="page-links"><a href="{ROUTE}/{id}">Retour au modèle</a> · <a href="/settings/ansible">Dépôt Git et Ansible</a></nav>
<form class="form-stack" method="post" action="{ROUTE}/{id}/options">"#
    )?;
    if correcting {
        html.push_str(r#"<input type="hidden" name="retry" value="yes">
<p>Ressaisissez les clés, le proxy ou les données JSON à modifier. Laissez ces champs vides pour conserver leurs valeurs enregistrées.</p>"#);
    }
    super::debian_fields::render(db, id, &mut html, correction.map(|(fields, _)| fields))?;
    let defaults = crate::migrations::advanced_defaults();
    for (index, &(group, name, fields)) in GROUPS.iter().enumerate() {
        let folded = index > 0;
        let mut section = String::new();
        let mut changed = 0;
        for &(key, label, control) in fields {
            let html = &mut section;
            let stored = config
                .get(group)
                .and_then(|group| group.get(config_key(key)));
            let saved = display(stored, control);
            let default = applied_default(&defaults, group, key, control, stored);
            changed += usize::from(!saved.is_empty() && saved != default);
            let current = if correcting && reenter_field(key) {
                ""
            } else {
                draft(key)
                    .filter(|value| {
                        value.len() <= 1024
                            && !value.chars().any(char::is_control)
                            && (!matches!(key, "hostname" | "security_host" | "ntp_server")
                                || value.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric() || b".-_: ".contains(&byte)
                                }))
                    })
                    .unwrap_or(&saved)
            };
            write!(
                html,
                r#"<div class="field"><label for="option-{key}">{label}</label>"#
            )?;
            match control {
                RemoteKeys => {
                    write!(
                        html,
                        r#"<textarea id="option-{key}" name="{key}" rows="4" maxlength="8192" aria-describedby="help-{key}">"#
                    )?;
                    escape(html, current);
                    write!(html, r#"</textarea><small id="help-{key}">{REMOTE_KEYS_HELP}</small>"#)?;
                }
                Text(example) | List(example) => {
                    write!(html, r#"<input id="option-{key}" name="{key}" value=""#)?;
                    escape(html, current);
                    write!(html, r#"" maxlength="1024" aria-describedby="help-{key}"><small id="help-{key}">"#)?;
                    escape(html, &help(key, &default, example));
                    html.push_str("</small>");
                }
                Switch | Choice(_) => {
                    write!(html, r#"<select id="option-{key}" name="{key}">"#)?;
                    for (value, label) in listed(key, control, &default, current) {
                        option(html, current, &value, &label)?;
                    }
                    html.push_str("</select>");
                }
            }
            html.push_str("</div>");
        }
        if folded {
            let open = if correcting { " open" } else { "" };
            let changed = match changed {
                0 => String::new(),
                1 => r#" <span class="record-meta">1 réglage modifié</span>"#.to_owned(),
                _ => format!(r#" <span class="record-meta">{changed} réglages modifiés</span>"#),
            };
            write!(html, r#"<details class="panel option-section"{open}><summary>{name}{changed}</summary><div class="panel-grid">{section}</div></details>"#)?;
        } else {
            write!(html, r#"<fieldset class="panel"><legend>{name}</legend><div class="panel-grid">{section}</div></fieldset>"#)?;
        }
    }
    let Storage { mode: partition_mode, recipe, network, constraints, wipe, inventory } = storage(db, id, &config)?;
    let mode = draft("partition_mode")
        .filter(|mode| matches!(*mode, "default" | "custom"))
        .unwrap_or(&partition_mode);
    if can_use_inventory {
        inventory_field(db, id, draft("based_on_machine_id"), &mut html)?;
    }
    html.push_str(r#"<div class="panel form-stack" data-debian-configurator"#);
    if correcting {
        html.push_str(" data-correction");
    }
    html.push_str(
        r#"><h2>Stockage et interfaces</h2>
<div class="field"><label for="option-partition-mode">Partitionnement</label>
<select id="option-partition-mode" name="partition_mode">"#,
    );
    option(&mut html, mode, "default", "LVM guidé")?;
    option(&mut html, mode, "custom", "Recette personnalisée")?;
    html.push_str("</select></div><template>");
    let suggestions = if can_use_inventory && !correcting {
        serde_json::json!({"disks": inventory["disks"], "interfaces": inventory["interfaces"],
            "boot_mode": inventory["inventory"]["boot_mode"]})
    } else {
        serde_json::json!({})
    };
    escape(&mut html, &suggestions.to_string());
    html.push_str(
        r#"</template><div data-debian-storage></div><div data-debian-network></div><details"#,
    );
    if correcting {
        html.push_str(" open");
    }
    html.push_str(r#"><summary>Données JSON du modèle</summary><div class="form-stack">"#);
    plan_field(
        &mut html,
        "partition_recipe",
        "Recette des disques",
        if correcting { "" } else { &recipe },
    )?;
    plan_field(
        &mut html,
        "network_plan",
        "Plan d’interfaces",
        if correcting { "" } else { &network },
    )?;
    plan_field(
        &mut html,
        "disk_constraints",
        "Numéro de série imposé",
        if correcting { "" } else { &constraints },
    )?;
    plan_field(
        &mut html,
        "wipe_plan",
        "Effacement par disque",
        if correcting { "" } else { &wipe },
    )?;
    html.push_str("</div></details></div>");
    write!(
        html,
        r#"<div class="form-actions option-submit"><button>Enregistrer le modèle</button>
<a class="button button--quiet" href="{ROUTE}/{id}">Annuler</a></div></form>"#
    )?;
    let reply = debian_configurator("Réglages de déploiement Debian", &html);
    Ok(if correcting {
        unprocessable(reply)
    } else {
        reply
    })
}

/// Un champ que les réglages de déploiement savent enregistrer.
pub(in crate::web) fn accepts(name: &str) -> bool {
    matches!(
        name,
        "partition_mode" | "partition_recipe" | "network_plan" | "disk_constraints" | "wipe_plan" | "based_on_machine_id"
    ) || super::debian_fields::accepts(name)
        || GROUPS
            .iter()
            .any(|(_, _, choices)| choices.iter().any(|(key, _, _)| *key == name))
}

pub(super) fn serve(
    db: &Connection,
    path: &Path,
    id: i64,
    form: Option<&[u8]>,
    can_use_inventory: bool,
) -> Result<Reply, ErrorBox> {
    let Some(form) = form else {
        return render(db, id, can_use_inventory, None);
    };
    let unreadable = || {
        render(
            db,
            id,
            can_use_inventory,
            Some((&Fields::new(), "Vérifiez les champs du formulaire.")),
        )
    };
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(form) {
        if (name != "retry" && !accepts(&name)) || fields.insert(name, value).is_some() {
            return unreadable();
        }
    }
    if let Some(retry) = fields.remove("retry") {
        if retry != "yes" {
            return unreadable();
        }
        // Blank values on a correction page keep the previous sensitive settings.
        fields.retain(|name, value| !reenter_field(name) || !value.trim().is_empty());
    }
    match apply(path, id, &fields, can_use_inventory)? {
        Ok(()) => Ok(redirect(
            StatusCode::SEE_OTHER,
            format!("{ROUTE}/{id}/options"),
        )),
        Err(refusal) if refusal.status == StatusCode::NOT_FOUND => Ok(not_found()),
        Err(refusal) if refusal.status == StatusCode::FORBIDDEN => {
            Ok(super::plain_refusal(refusal))
        }
        Err(refusal) => {
            let mut reply = render(db, id, can_use_inventory, Some((&fields, &refusal.message)))?;
            if refusal.status == StatusCode::CONFLICT {
                *reply.status_mut() = StatusCode::CONFLICT;
            }
            Ok(reply)
        }
    }
}

fn refuse(field: &'static str, message: impl Into<Cow<'static, str>>) -> Outcome<()> {
    Ok(Err(Refusal::invalid(field, message)))
}

/// Enregistre les seuls réglages présents dans `fields` ; les autres ne changent pas.
pub(in crate::web) fn apply(path: &Path, id: i64, fields: &Fields<'_>, can_use_inventory: bool) -> Outcome<()> {
    const UNREADABLE: &str = "Vérifiez les champs du formulaire.";
    if fields.is_empty() {
        return refuse("", "Renseignez les réglages à enregistrer.");
    }
    let mut target = crate::connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = target.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(mut config) = read(&tx, id)? else {
        return Ok(Err(unknown_model()));
    };
    for &(group, _, choices) in GROUPS {
        for &(name, _, control) in choices {
            let Some(value) = fields.get(name).map(|value| value.trim()) else {
                continue;
            };
            let key = config_key(name);
            if !within_limits(control, value) {
                return refuse(name, UNREADABLE);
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
            let value = match parsed_setting(control, key, value) {
                Ok(value) => value,
                Err(message) => return refuse(name, message),
            };
            let section = config
                .entry(group)
                .or_insert_with(|| Value::Object(Map::new()));
            let Some(section) = section.as_object_mut() else {
                return Ok(Err(Refusal::conflict(name, "Ce groupe de réglages est enregistré dans un ancien format que ce formulaire ne peut pas modifier. Importez de nouveau le modèle ou créez-en un autre.")));
            };
            section.insert(key.to_owned(), value);
        }
    }
    let mut reference_changed = false;
    if let Some(reference) = fields.get("based_on_machine_id") {
        if !can_use_inventory {
            return Ok(Err(forbidden("Le droit de consulter l’inventaire est requis.")));
        }
        let current: Option<i64> = tx.query_row(
            "SELECT based_on_machine_id FROM presets WHERE id=?1",
            [id],
            |row| row.get(0),
        )?;
        let selected = if reference.is_empty() {
            None
        } else {
            let Some(selected) = reference.parse::<i64>().ok().filter(|id| *id > 0) else {
                return refuse("based_on_machine_id", "Appareil de référence invalide.");
            };
            Some(selected)
        };
        if selected != current {
            if let Some(selected) = selected {
                let known: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM machines WHERE id=?1 AND inventory_json IS NOT NULL)",
                    [selected], |row| row.get(0),
                )?;
                if !known {
                    return refuse("based_on_machine_id", "Cet appareil ne dispose plus d’un inventaire de référence.");
                }
            }
            tx.execute(
                "UPDATE presets SET based_on_machine_id=?2 WHERE id=?1",
                params![id, selected],
            )?;
            reference_changed = true;
        }
    }
    let mut partition = None;
    if fields.contains_key("partition_mode")
        || fields.contains_key("partition_recipe")
        || fields.contains_key("network_plan")
        || fields.contains_key("disk_constraints")
        || fields.contains_key("wipe_plan")
        || reference_changed
    {
        let (mode, raw_recipe, previous_wipe, inventory) = plans(&tx, id)?;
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
            Err(error) => return refuse("network_plan", error),
        };
        let recipe = match read_plan("partition_recipe") {
            Ok(recipe) => recipe,
            Err(error) => return refuse("partition_recipe", error),
        };
        let existing = serde_json::from_str::<Value>(&raw_recipe).unwrap_or_default();
        let candidate = recipe.as_ref().unwrap_or(&existing);
        if !matches!(new_mode, "default" | "custom") {
            return refuse("partition_mode", UNREADABLE);
        }
        let constraints = match read_plan("disk_constraints") {
            Ok(value) => value,
            Err(error) => return refuse("disk_constraints", error),
        };
        let constraint_changes = constraints.as_ref().is_some_and(|next| {
            next != config
                .get("disk_target_constraints")
                .unwrap_or(&Value::Null)
        });
        let wiping = match read_plan("wipe_plan") {
            Ok(value) => value,
            Err(error) => return refuse("wipe_plan", error),
        };
        if let Some(changed) = network.filter(|new| {
            Some(new) != config.get("network")
                && !(new.is_null() && !config.contains_key("network"))
        }) {
            if changed.is_null() {
                config.remove("network");
            } else if let Err(error) = crate::preset_import::validate_network(&changed, &inventory)
            {
                return refuse("network_plan", error.to_string());
            } else {
                config.insert("network".to_owned(), changed);
            }
        }
        if let Some(network) = config.get("network").filter(|_| reference_changed) {
            if let Err(error) = crate::preset_import::validate_network(network, &inventory) {
                return refuse("network_plan", error.to_string());
            }
        }
        if new_mode == "default"
            || constraints.as_ref().is_some_and(|value| {
                value.is_null() || value.as_object().is_some_and(Map::is_empty)
            })
        {
            config.remove("disk_target_constraints");
        } else if let Some(constraints) = constraints {
            config.insert("disk_target_constraints".to_owned(), constraints);
        }
        if new_mode != mode || candidate != &existing || constraint_changes || reference_changed {
            let next = if new_mode == "custom" {
                if let Err(error) = crate::preset_import::validated_partition(
                    candidate,
                    &inventory,
                    config
                        .get("disk_target_constraints")
                        .unwrap_or(&Value::Null),
                ) {
                    return refuse("partition_recipe", error.to_string());
                }
                Some(serde_json::to_string(candidate)?)
            } else {
                None
            };
            partition = Some((new_mode.to_owned(), next));
        }
        if new_mode == "default" && mode == "custom" {
            tx.execute(
                "UPDATE presets SET pre_wipe_mode='aucun',pre_wipe_mode_json=NULL WHERE id=?1",
                [id],
            )?;
        } else if let Some(wiping) = wiping {
            let previous = wipe_json(&previous_wipe)?;
            let parsed = serde_json::from_str::<Value>(&previous).unwrap_or_default();
            if wiping != parsed {
                let Some(wipe_plan) = wipe_settings(&wiping) else {
                    return refuse(
                        "wipe_plan",
                        "Vérifiez les disques et les modes d’effacement avant installation.",
                    );
                };
                let active = wipe_plan.as_object().is_some_and(|modes| {
                    modes
                        .values()
                        .any(|mode| matches!(mode.as_str(), Some("full" | "partial")))
                });
                if active && new_mode != "custom" {
                    return refuse(
                        "wipe_plan",
                        "Choisissez une recette personnalisée pour configurer le pré-effacement.",
                    );
                }
                tx.execute(
                    "UPDATE presets SET pre_wipe_mode='aucun',pre_wipe_mode_json=?2 WHERE id=?1",
                    params![id, active.then(|| wipe_plan.to_string())],
                )?;
            }
        }
    }
    if let Err(error) = super::debian_fields::save(&tx, id, fields) {
        return refuse("", error.to_string());
    }
    let json = Value::Object(config);
    if let Err(error) = crate::preset_import::validate_advanced(&json) {
        return refuse("", error.to_string());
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
        push_job(&tx, id)?;
    }
    tx.commit()?;
    Ok(Ok(()))
}

fn wipe_settings(raw: &Value) -> Option<Value> {
    if raw.is_null() {
        return Some(Value::Object(Map::new()));
    }
    let modes = raw.as_object()?;
    if modes.len() > 32
        || modes.iter().any(|(disk, mode)| {
            (disk != "*" && !crate::preseed::whole_disk(disk))
                || !matches!(mode.as_str(), Some("none" | "aucun" | "partial" | "full"))
        })
    {
        return None;
    }
    Some(raw.clone())
}

// The devices whose inventory a model can rest on, the selected one first.
fn references(db: &Connection, selected: Option<i64>) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = db.prepare(
        "SELECT id,COALESCE(NULLIF(hostname,''),mac) FROM machines
         WHERE inventory_json IS NOT NULL OR id=?1
         ORDER BY (id=?1) DESC,last_seen_at DESC,id DESC LIMIT 500",
    )?;
    let mut devices = stmt
        .query_map([selected], |row| Ok((row.get::<_, i64>(0)?.to_string(), row.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if let Some(selected) = selected.map(|id| id.to_string()) {
        if !devices.iter().any(|(id, _)| *id == selected) {
            devices.push((selected, "Ancien inventaire indisponible".to_owned()));
        }
    }
    Ok(devices)
}

/// Les réglages de déploiement d’un modèle Debian, avec les libellés et les choix des pages HTML.
pub(in crate::web) fn values(db: &Connection, id: i64, can_use_inventory: bool) -> Result<Option<Value>, ErrorBox> {
    let Some(config) = read(db, id)? else {
        return Ok(None);
    };
    let defaults = crate::migrations::advanced_defaults();
    let mut groups = super::debian_fields::described(db, id)?;
    for &(group, title, fields) in GROUPS {
        let fields: Vec<Value> = fields
            .iter()
            .map(|&(key, label, control)| {
                let stored = config.get(group).and_then(|section| section.get(config_key(key)));
                let value = display(stored, control);
                let default = applied_default(&defaults, group, key, control, stored);
                let (kind, hint) = match control {
                    RemoteKeys => ("lines", REMOTE_KEYS_HELP.to_owned()),
                    Text(example) | List(example) => ("text", help(key, &default, example)),
                    Switch | Choice(_) => ("choice", String::new()),
                };
                let choices: Vec<Value> = listed(key, control, &default, &value)
                    .into_iter()
                    .map(|(value, label)| json!({"value":value,"label":label}))
                    .collect();
                json!({"key":key,"label":label,"type":kind,"value":value,"help":hint,"choices":choices})
            })
            .collect();
        groups.push(json!({"id":group,"title":title,"fields":fields}));
    }
    let Storage { mode, recipe, network, constraints, wipe, inventory } = storage(db, id, &config)?;
    let reference = if can_use_inventory {
        let selected: Option<i64> = db.query_row(
            "SELECT based_on_machine_id FROM presets WHERE id=?1",
            [id],
            |row| row.get(0),
        )?;
        let devices: Vec<Value> = references(db, selected)?
            .into_iter()
            .map(|(id, name)| json!({"id":id,"name":name}))
            .collect();
        let items = |key: &str, map: fn(&Value) -> Value| -> Vec<Value> {
            inventory[key].as_array().into_iter().flatten().map(map).collect()
        };
        json!({
            "selected": selected.map(|id| id.to_string()).unwrap_or_default(),
            "devices": devices,
            "disks": items("disks", |disk| {
                // L’inventaire nomme un disque (« sda ») ; les recettes désignent son chemin.
                let name = disk["name"].as_str().unwrap_or_default();
                let path = if name.is_empty() {
                    String::new()
                } else {
                    format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name))
                };
                json!({
                    "path": path,
                    "model": disk["model"].as_str().unwrap_or_default(),
                    "serial": disk["serial"].as_str().unwrap_or_default(),
                    "size_bytes": crate::migrations::integer(&disk["size_bytes"]).unwrap_or_default(),
                })
            }),
            "boot_mode": inventory["inventory"]["boot_mode"].as_str(),
            "boot_mac": inventory["boot_mac"].as_str().and_then(crate::pxe::normalize_mac),
            "interfaces": items("interfaces", |card| json!({
                "name": card["name"].as_str().unwrap_or_default(),
                "mac": card["mac"].as_str().unwrap_or_default(),
            })),
        })
    } else {
        Value::Null
    };
    Ok(Some(json!({
        "groups": groups,
        "partition_mode": mode,
        "partition_recipe": recipe,
        "network_plan": network,
        "disk_constraints": constraints,
        "wipe_plan": wipe,
        "reference": reference,
    })))
}

fn inventory_field(
    db: &Connection,
    id: i64,
    draft: Option<&str>,
    html: &mut String,
) -> Result<(), ErrorBox> {
    let saved: Option<i64> = db.query_row(
        "SELECT based_on_machine_id FROM presets WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    let selected_id = match draft {
        Some("") => None,
        Some(value) => {
            if let Some(proposed) = value.parse::<i64>().ok().filter(|id| *id > 0) {
                db.query_row(
                    "SELECT id FROM machines WHERE id=?1 AND inventory_json IS NOT NULL",
                    [proposed],
                    |row| row.get(0),
                )
                .optional()?
                .or(saved)
            } else {
                saved
            }
        }
        None => saved,
    };
    let selected = selected_id.map(|id| id.to_string()).unwrap_or_default();
    html.push_str(
        r#"<div class="panel field"><label for="debian-reference">Inventaire de référence</label>
<select id="debian-reference" name="based_on_machine_id">"#,
    );
    option(html, &selected, "", "Modèle générique")?;
    for (id, name) in references(db, selected_id)? {
        option(html, &selected, &id, &name)?;
    }
    html.push_str(r#"</select><small>Enregistrez pour charger les suggestions de disques et de cartes réseau de cet inventaire.</small></div>"#);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, html};

    #[test]
    fn a_setting_saved_in_an_old_shape_is_refused_in_the_form() {
        let file = crate::web::testing::DatabaseFile::new(
            r#"INSERT INTO presets(id,name,distro,codename,admin_user_login,advanced_config_json) VALUES(1,'Demo','debian','trixie','technique','{"localization":"fr"}');"#,
        );
        let reply = serve(&file.open(), &file.0, 1, Some(b"language=en"), false).unwrap();
        assert_eq!(reply.status(), StatusCode::CONFLICT);
        let page = html(reply);
        assert!(page.contains("ancien format"));
        assert!(page.contains(r#"action="/presets/1/options""#));
    }

    fn page_for(advanced: &str) -> String {
        let db = database();
        db.execute(
            "INSERT INTO presets(id,name,distro,codename,admin_user_login,advanced_config_json) VALUES(1,'Demo','debian','trixie','technique',?1)",
            [advanced],
        )
        .unwrap();
        html(render(&db, 1, false, None).unwrap())
    }

    fn field<'a>(page: &'a str, key: &str) -> &'a str {
        let start = page.find(&format!(r#"<label for="option-{key}">"#)).unwrap();
        page[start..].split("</div>").next().unwrap()
    }

    #[test]
    fn every_default_choice_names_what_the_installation_applies() {
        let page = page_for("{}");
        assert!(!page.contains(">Par défaut<"));
        for (key, applied) in [
            ("ntp", "oui"),
            ("non_free_firmware", "oui"),
            ("non_free", "non"),
            ("disable_services", "non"),
            ("upgrade", "mise à niveau complète"),
            ("reboot", "redémarrer automatiquement"),
            ("update_policy", "choix de l’installateur"),
            ("eject_cdrom", "choix de l’installateur"),
        ] {
            let expected = format!(r#"<option value="" selected>Par défaut ({applied})</option>"#);
            assert!(field(&page, key).contains(&expected), "{key}");
        }
    }

    #[test]
    fn examples_and_default_values_stay_out_of_the_empty_fields() {
        let page = page_for("{}");
        assert!(!page.contains("placeholder="));
        for (key, help) in [
            ("locale", "Si vide : fr_FR.UTF-8."),
            ("tasksel", "Si vide : ssh-server standard."),
            ("proxy", "Exemple : http://proxy.example:3128. Si vide : aucun proxy."),
            ("security_host", "Exemple : security.debian.org. Si vide : choix de l’installateur."),
        ] {
            let field = field(&page, key);
            assert!(field.contains(&format!(r#"aria-describedby="help-{key}""#)), "{key}");
            assert!(field.contains(&format!(r#"<small id="help-{key}">{help}</small>"#)), "{field}");
        }
    }

    #[test]
    fn a_folded_section_says_when_it_holds_custom_settings() {
        let page = page_for(
            r#"{"timezone":{"zone":"Europe/Brussels","utc":true,"ntp":false},"packages":{"upgrade":null}}"#,
        );
        assert!(page.contains(r#"<fieldset class="panel"><legend>Langue et clavier</legend>"#));
        assert!(page.contains(r#"<details class="panel option-section"><summary>Horloge <span class="record-meta">2 réglages modifiés</span></summary>"#));
        assert!(page.contains(r#"<details class="panel option-section"><summary>Miroir Debian</summary>"#));
        // An explicit null sends no upgrade directive: the installer decides.
        assert!(field(&page, "upgrade").contains("Par défaut (choix de l’installateur)"));
    }

    #[test]
    fn a_correction_shows_every_section() {
        let db = database();
        db.execute_batch("INSERT INTO presets(id,name,distro,codename,admin_user_login) VALUES(1,'Demo','debian','trixie','technique');").unwrap();
        let page = html(render(&db, 1, false, Some((&Fields::new(), "Vérifiez les champs du formulaire."))).unwrap());
        assert!(page.contains(r#"<details class="panel option-section" open>"#));
        assert!(!page.contains(r#"<details class="panel option-section">"#));
    }
}
