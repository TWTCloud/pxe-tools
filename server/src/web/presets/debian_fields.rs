// SPDX-License-Identifier: LGPL-3.0-only

use crate::web::{admin::escape, ErrorBox};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{borrow::Cow, collections::HashMap, fmt::Write, net::Ipv4Addr};

pub(in crate::web) const SERIES: &[(&str, &str)] = &[
    ("bullseye", "Debian 11 · Bullseye"),
    ("bookworm", "Debian 12 · Bookworm"),
    ("trixie", "Debian 13 · Trixie"),
    ("forky", "Debian 14 · Forky"),
];

const FIELDS: &[(&str, &str, usize)] = &[
    ("codename", "Série Debian", 32),
    ("version_full", "Version précise (facultatif)", 32),
    ("hostname_pattern", "Nom d’hôte proposé", 63),
    ("domain", "Domaine DNS", 253),
    ("admin_user_fullname", "Nom complet du compte installé", 128),
    ("admin_user_groups", "Groupes du compte installé", 256),
    ("root_login_mode", "Connexion root", 12),
    ("admin_user_pubkeys", "Clés SSH publiques", 8192),
    ("network_mode", "Configuration IPv4 du modèle", 12),
    ("static_ip", "Adresse IPv4", 15),
    ("static_cidr", "Préfixe IPv4", 2),
    ("static_gateway", "Passerelle IPv4", 15),
    ("static_dns", "Serveurs DNS IPv4", 256),
];

const PUBKEYS_HELP: &str = "Une clé publique par ligne. Le mot de passe se règle depuis la fiche du modèle.";

// The entries of a list to choose from, with an unknown saved value kept selectable.
fn listed<'a>(key: &str, current: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let choices: &[(&str, &str)] = match key {
        "codename" => SERIES,
        "network_mode" => &[("dhcp", "DHCP"), ("static", "IPv4 statique")],
        "root_login_mode" => &[
            ("disabled", "Désactivée"),
            ("enabled", "Autorisée avec le mot de passe de l’appareil"),
        ],
        _ => return None,
    };
    let mut entries = Vec::new();
    if key == "codename" {
        entries.push(("", "Choisir selon le média"));
    }
    if !current.is_empty() && !choices.iter().any(|&(choice, _)| choice == current) {
        entries.push((current, current));
    }
    entries.extend_from_slice(choices);
    Some(entries)
}

/// Les deux premiers groupes de réglages, tels que la nouvelle console les reçoit.
pub(super) fn described(db: &Connection, id: i64) -> rusqlite::Result<Vec<Value>> {
    let values = current(db, id)?;
    let split = FIELDS.iter().position(|&(key, _, _)| key == "network_mode").unwrap_or(FIELDS.len());
    let describe = |&(key, label, _): &(&str, &str, usize)| {
        let value = shown(key, &values[key]);
        let choices: Vec<Value> = listed(key, &value)
            .into_iter()
            .flatten()
            .map(|(value, label)| json!({"value":value,"label":label}))
            .collect();
        let (kind, help) = if key == "admin_user_pubkeys" {
            ("lines", PUBKEYS_HELP)
        } else if choices.is_empty() {
            ("text", "")
        } else {
            ("choice", "")
        };
        json!({"key":key,"label":label,"type":kind,"value":value,"help":help,"choices":choices})
    };
    Ok(vec![
        json!({"id":"system","title":"Système et compte installé","fields":FIELDS[..split].iter().map(describe).collect::<Vec<_>>()}),
        json!({"id":"network","title":"Réseau du système installé","fields":FIELDS[split..].iter().map(describe).collect::<Vec<_>>()}),
    ])
}

pub(super) fn accepts(name: &str) -> bool {
    FIELDS.iter().any(|&(key, _, _)| name == key)
}

// The rule of a model field, for the value an installation gives in its place.
pub(in crate::web) fn accepted(name: &str, value: &str) -> bool {
    FIELDS
        .iter()
        .any(|&(key, _, limit)| name == key && value.len() <= limit && valid(key, value))
}

fn current(db: &Connection, id: i64) -> rusqlite::Result<HashMap<&'static str, String>> {
    let columns = FIELDS
        .iter()
        .map(|(key, _, _)| format!("COALESCE(CAST({key} AS TEXT),'')"))
        .collect::<Vec<_>>()
        .join(",");
    db.query_row(
        &format!("SELECT {columns} FROM presets WHERE id=?1"),
        [id],
        |row| {
            FIELDS
                .iter()
                .enumerate()
                .map(|(i, &(key, _, _))| row.get::<_, String>(i).map(|value| (key, value)))
                .collect()
        },
    )
}

fn shown(key: &str, value: &str) -> String {
    match key {
        "static_dns" => crate::migrations::dns_list(&Value::String(value.to_owned())).join(", "),
        _ => value.to_owned(),
    }
}

pub(super) fn render(
    db: &Connection,
    id: i64,
    html: &mut String,
    draft: Option<&super::options::Fields<'_>>,
) -> Result<(), ErrorBox> {
    let values = current(db, id)?;
    html.push_str(r#"<fieldset class="panel"><legend>Système et compte installé</legend><div class="debian-fields">"#);
    for &(key, label, limit) in FIELDS {
        if key == "network_mode" {
            html.push_str(r#"</div></fieldset><fieldset class="panel"><legend>Réseau du système installé</legend><div class="debian-fields">"#);
        }
        let saved = shown(key, &values[key]);
        let value = match draft {
            Some(_) if key == "admin_user_pubkeys" => String::new(),
            Some(fields) => fields
                .get(key)
                .filter(|value| value.len() <= limit && !value.chars().any(char::is_control))
                .map_or(saved, |value| value.to_string()),
            None => saved,
        };
        let class = if key == "admin_user_pubkeys" {
            "field debian-field-wide"
        } else {
            "field"
        };
        write!(
            html,
            r#"<div class="{class}"><label for="debian-{key}">{label}</label>"#
        )?;
        match key {
            "codename" | "network_mode" | "root_login_mode" => {
                write!(html, r#"<select id="debian-{key}" name="{key}">"#)?;
                for (choice, title) in listed(key, &value).into_iter().flatten() {
                    super::options::option(html, &value, choice, title)?;
                }
                html.push_str("</select>");
            }
            "admin_user_pubkeys" => {
                write!(
                    html,
                    r#"<textarea id="debian-{key}" name="{key}" rows="3" maxlength="{limit}" spellcheck="false">"#
                )?;
                escape(html, &value);
                write!(html, "</textarea><small>{PUBKEYS_HELP}</small>")?;
            }
            _ => {
                write!(
                    html,
                    r#"<input id="debian-{key}" name="{key}" maxlength="{limit}" value=""#
                )?;
                escape(html, &value);
                html.push_str(r#"">"#);
            }
        }
        html.push_str("</div>");
    }
    html.push_str("</div></fieldset>");
    Ok(())
}

pub(super) fn save(
    db: &Connection,
    id: i64,
    fields: &HashMap<Cow<'_, str>, Cow<'_, str>>,
) -> Result<(), ErrorBox> {
    if !fields.keys().any(|key| accepts(key)) {
        return Ok(());
    }
    let before = current(db, id)?;
    let mut updates = HashMap::new();
    for &(key, label, limit) in FIELDS {
        let Some(value) = fields.get(key).map(|value| value.trim()) else {
            continue;
        };
        if value == shown(key, &before[key]) {
            continue;
        }
        if value.len() > limit || !valid(key, value) {
            return Err(format!("Vérifiez le champ « {label} ».").into());
        }
        if key == "hostname_pattern" && crate::ansible_hosts::taken(db, value)? {
            return Err(crate::ansible_hosts::RULE.into());
        }
        updates.insert(key, value);
    }
    let value = |key| updates.get(key).copied().unwrap_or(&before[key]);
    if [
        "network_mode",
        "static_ip",
        "static_gateway",
        "static_cidr",
        "static_dns",
    ]
    .iter()
    .any(|key| updates.contains_key(key))
        && value("network_mode") == "static"
    {
        let dns = crate::migrations::dns_list(&Value::String(value("static_dns").to_owned()));
        let ip = value("static_ip").parse::<Ipv4Addr>();
        let gateway = value("static_gateway").parse::<Ipv4Addr>();
        let cidr = value("static_cidr").parse::<u8>();
        let (Ok(ip), Ok(gateway), Ok(cidr @ 1..=32)) = (ip, gateway, cidr) else {
            return Err(
                "Indiquez une adresse, un préfixe et une passerelle valides pour l’IPv4 statique."
                    .into(),
            );
        };
        let mask = u32::MAX << (32 - cidr);
        if ip == gateway
            || u32::from(ip) & mask != u32::from(gateway) & mask
            || dns.is_empty()
            || dns.iter().any(|entry| entry.parse::<Ipv4Addr>().is_err())
        {
            return Err(
                "Vérifiez la passerelle et les serveurs DNS de la configuration statique.".into(),
            );
        }
    }
    if (updates.contains_key("codename") || updates.contains_key("version_full"))
        && !value("codename").is_empty()
        && !value("version_full").is_empty()
    {
        let major = value("version_full")
            .split(['.', '-'])
            .next()
            .unwrap_or_default();
        if !matches!(
            (major, value("codename")),
            ("11", "bullseye") | ("12", "bookworm") | ("13", "trixie") | ("14", "forky")
        ) {
            return Err(
                "La version précise doit appartenir à la série Debian sélectionnée.".into(),
            );
        }
    }
    for (key, raw) in updates {
        let normalized = match key {
            "static_dns" => {
                serde_json::to_string(&crate::migrations::dns_list(&Value::String(raw.to_owned())))?
            }
            "admin_user_groups" if raw.is_empty() => "sudo".to_owned(),
            _ => raw.to_owned(),
        };
        db.execute(
            &format!("UPDATE presets SET {key}=NULLIF(?2,'') WHERE id=?1"),
            params![id, normalized],
        )?;
    }
    Ok(())
}

fn valid(key: &str, value: &str) -> bool {
    if value.is_empty() && !matches!(key, "network_mode" | "root_login_mode") {
        return true;
    }
    match key {
        "codename" => SERIES.iter().any(|&(entry, _)| entry == value),
        "version_full" => {
            value.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
        }
        "hostname_pattern" => super::super::devices::valid_hostname(value),
        "domain" => value.split('.').all(super::super::devices::valid_hostname),
        "admin_user_fullname" => !value.chars().any(char::is_control),
        "admin_user_groups" => value
            .split(',')
            .all(|group| crate::preseed::technical_account(group.trim())),
        "admin_user_pubkeys" => value
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .all(crate::preseed::public_key),
        "network_mode" => matches!(value, "dhcp" | "static"),
        "root_login_mode" => matches!(value, "disabled" | "enabled"),
        "static_ip" | "static_gateway" => value.parse::<Ipv4Addr>().is_ok(),
        "static_cidr" => value
            .parse::<u8>()
            .is_ok_and(|cidr| (1..=32).contains(&cidr)),
        "static_dns" => crate::migrations::dns_list(&Value::String(value.to_owned()))
            .iter()
            .all(|entry| entry.parse::<Ipv4Addr>().is_ok()),
        _ => false,
    }
}
