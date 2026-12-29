// SPDX-License-Identifier: AGPL-3.0-only

// Réseau propre à une installation : carte par carte, VLAN et agrégats, sur les seules cartes
// relevées. Le plan obtenu a la forme de celui d’un modèle et passe les mêmes contrôles.

use super::{advanced, escape, Device, Draft, ErrorBox, Refusal};
use crate::web::presets::select_option;
use crate::{migrations, preset_import, pxe, setting};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fmt::Write};

const SCOPE: &str = "network_scope";
const PER_CARD: &str = "cards";
const PRIMARY: &str = "network_primary";
const PREFIX: &str = "net_";
const KEYS: &[&str] = &["mode", "ip", "cidr", "gateway", "dns", "vlan", "bond", "role", "bond_mode"];
const BOND_MODES: &[&str] = &[
    "active-backup", "802.3ad", "balance-rr", "balance-xor", "broadcast", "balance-tlb", "balance-alb",
];

struct Card<'a> {
    mac: String,
    nic: &'a Value,
    // La carte du démarrage PXE.
    boot: bool,
}

// La carte du démarrage PXE en tête. Une adresse MAC partagée ne désigne aucune carte.
fn cards(device: &Device) -> Vec<Card<'_>> {
    let boot = device.inventory["boot_mac"]
        .as_str()
        .and_then(pxe::normalize_mac)
        .unwrap_or_else(|| device.mac.clone());
    let found: Vec<_> = pxe::array_values(&device.inventory["interfaces"])
        .filter_map(|nic| Some((nic["mac"].as_str().and_then(pxe::normalize_mac)?, nic)))
        .collect();
    let mut cards: Vec<_> = found
        .iter()
        .filter(|(mac, nic)| {
            mac != "00:00:00:00:00:00"
                && nic["type"] != "wifi"
                // Un inventaire déjà relevé peut contenir des interfaces virtuelles : sans pilote.
                && nic["driver"] != ""
                && found.iter().filter(|(other, _)| other == mac).count() == 1
        })
        .map(|(mac, nic)| Card { boot: *mac == boot, mac: mac.clone(), nic: *nic })
        .collect();
    cards.sort_by_key(|card| !card.boot);
    cards
}

// Les cartes réglables, pour la nouvelle console.
pub(super) fn listed(device: &Device) -> Vec<Value> {
    cards(device)
        .iter()
        .map(|card| {
            let speed = card.nic["speed_mbps"].as_u64().filter(|speed| *speed > 0);
            json!({"mac": card.mac, "name": card.name(), "speed_mbps": speed, "boot": card.boot})
        })
        .collect()
}

impl Card<'_> {
    fn key(&self) -> String {
        self.mac.replace(':', "")
    }

    fn field(&self, name: &str) -> String {
        format!("{PREFIX}{}_{name}", self.key())
    }

    // Sans réglage, la carte de démarrage est en DHCP et les autres ne sont pas configurées.
    fn default_mode(&self) -> &'static str {
        if self.boot {
            "dhcp"
        } else {
            "disabled"
        }
    }

    fn name(&self) -> &str {
        self.nic["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(&self.mac)
    }

    fn label(&self) -> String {
        let mut parts = vec![self.name().to_owned()];
        if self.name() != self.mac {
            parts.push(self.mac.clone());
        }
        if let Some(speed) = self.nic["speed_mbps"].as_u64().filter(|speed| *speed > 0) {
            parts.push(format!("{speed} Mbit/s"));
        }
        if self.boot {
            parts.push("démarrage PXE".into());
        }
        parts.join(" · ")
    }
}

// Le nom de champ « net_<adresse MAC>_<réglage> ».
fn split(name: &str) -> Option<(&str, &str)> {
    let (card, key) = name.strip_prefix(PREFIX)?.split_once('_')?;
    (card.len() == 12
        && card.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && KEYS.contains(&key))
    .then_some((card, key))
}

#[derive(Default)]
pub(super) struct Cards(BTreeMap<String, String>);

impl Cards {
    pub(super) fn accepts(name: &str) -> bool {
        name == SCOPE || name == PRIMARY || split(name).is_some()
    }

    // False when the form carried the same field twice.
    pub(super) fn insert(&mut self, name: String, value: String) -> bool {
        self.0.insert(name, value).is_none()
    }

    fn value(&self, name: &str) -> &str {
        self.0.get(name).map_or("", |value| value.trim())
    }

    pub(super) fn per_card(&self) -> bool {
        self.value(SCOPE) == PER_CARD
    }

    // Une adresse fixe sur la carte de démarrage, quand elle est la principale, remplace la
    // réservation DHCP comme en guidé. Une autre principale la garde : elle sert au démarrage PXE.
    pub(super) fn releases_reservation(&self, snapshot: &Value) -> bool {
        self.per_card() && snapshot["network_mode"] == "static"
    }

    // Préfixe, DNS et mode d’agrégation sont préremplis : ils ne disent pas qu’une carte a été réglée.
    fn touched(&self, card: &Card) -> bool {
        let mode = self.value(&card.field("mode"));
        !mode.is_empty() && mode != card.default_mode()
            || ["ip", "gateway", "vlan", "bond", "role"]
                .iter()
                .any(|name| !self.value(&card.field(name)).is_empty())
    }

    // Remplace le réseau du modèle par celui des cartes, sur la copie de cette installation.
    // Vrai quand la carte principale n’est pas celle par laquelle l’installation passe.
    pub(super) fn apply(&self, device: &Device, snapshot: &mut Value) -> Result<bool, Refusal> {
        let cards = cards(device);
        let refused = |message: String| Refusal::invalid(SCOPE, message);
        let boot = cards.first().filter(|card| card.boot);
        let chosen = self.value(PRIMARY);
        let moved = !chosen.is_empty() && boot.is_some_and(|card| card.key() != chosen);
        match self.value(SCOPE) {
            PER_CARD => {}
            "" if moved || cards.iter().any(|card| self.touched(card)) => {
                return Err(refused(
                    "Des réglages de cartes sont saisis. Choisissez « Régler carte par carte », ou effacez-les.".into(),
                ))
            }
            "" => return Ok(false),
            _ => return Err(refused("Choisissez un réseau dans la liste.".into())),
        }
        let known = |key: &str| cards.iter().any(|card| card.key() == key);
        let stale = self
            .0
            .keys()
            .filter_map(|name| split(name))
            .any(|(key, _)| !known(key));
        let changed = "Les cartes relevées ont changé, ou la carte de démarrage PXE manque. Relancez la découverte puis réglez de nouveau le réseau.";
        let Some(boot) = boot.filter(|_| !stale && (chosen.is_empty() || known(chosen))) else {
            return Err(Refusal::conflict(SCOPE, changed));
        };
        let chosen = if chosen.is_empty() { boot.key() } else { chosen.to_owned() };
        let main_group = cards
            .iter()
            .find(|card| card.key() == chosen)
            .map_or("", |card| self.value(&card.field("bond")));

        let mut interfaces = Vec::new();
        let mut primary = 0;
        for card in &cards {
            let main = card.key() == chosen;
            let named = |message: &str| refused(format!("Carte {} : {message}", card.name()));
            let value = |name: &str| self.value(&card.field(name));
            let mut mode = match value("mode") {
                "" => card.default_mode(),
                mode => mode,
            };
            if !matches!(mode, "dhcp" | "static" | "disabled") {
                return Err(named("choisissez sa configuration IPv4 dans la liste."));
            }
            let (role, group) = (value("role"), value("bond"));
            if main && mode == "disabled" && role != "slave" {
                return Err(named("la carte principale doit être en DHCP ou en IPv4 fixe."));
            }
            if role.is_empty() != group.is_empty() || !matches!(role, "" | "master" | "slave") {
                return Err(named("un agrégat demande son nom et le rôle de la carte."));
            }
            let vlan = match value("vlan") {
                "" => Value::Null,
                raw => {
                    let id = raw.parse::<u16>().ok().filter(|id| (1..=4094).contains(id));
                    json!({"id": id.ok_or_else(|| named("le VLAN est un nombre de 1 à 4094."))?})
                }
            };
            if main && card.boot && !vlan.is_null() {
                return Err(named(
                    "la carte de démarrage PXE ne porte pas de VLAN quand elle est la carte principale.",
                ));
            }
            if role == "slave" {
                if mode == "static" {
                    return Err(named("dans un agrégat, l’adresse se règle sur la carte maître."));
                }
                // La principale et la carte de démarrage restent actives ; les autres membres n’ont pas d’adresse.
                mode = if main || card.boot { "dhcp" } else { "disabled" };
            } else if role.is_empty() && mode == "disabled" {
                if !vlan.is_null() {
                    return Err(named("choisissez DHCP ou IPv4 fixe pour lui donner un VLAN."));
                }
                continue;
            }
            // Seule la principale, ou le maître de son agrégat, porte une passerelle.
            let routed = main || !main_group.is_empty() && group == main_group && role == "master";
            let address = if mode == "static" {
                let prefix = match value("cidr") {
                    "" => Some(24),
                    raw => raw.parse::<u8>().ok(),
                };
                let gateway = Some(value("gateway")).filter(|gateway| routed && !gateway.is_empty());
                let settings = json!({"ip": value("ip"), "cidr": prefix, "gateway": gateway,
                    "dns": migrations::dns_list(&json!(value("dns")))});
                if advanced::static_network(&settings).is_none_or(|(.., found)| routed && found.is_none()) {
                    return Err(named(if routed {
                        "indiquez une adresse IPv4, un préfixe de 1 à 32, une passerelle du même réseau et au moins un serveur DNS."
                    } else {
                        "indiquez une adresse IPv4, un préfixe de 1 à 32 et au moins un serveur DNS."
                    }));
                }
                settings
            } else {
                Value::Null
            };
            let bond = if role.is_empty() {
                Value::Null
            } else {
                let bond_mode = Some(value("bond_mode")).filter(|mode| !mode.is_empty());
                json!({"role": role, "name": group, "mode": bond_mode.unwrap_or(BOND_MODES[0])})
            };
            if main {
                primary = interfaces.len();
            }
            interfaces.push(json!({"match_by":"mac", "match":{"mac":card.mac}, "mode":mode,
                "static":address, "vlan":vlan, "bond":bond}));
        }

        let plan = json!({"interfaces": interfaces, "primary": primary});
        preset_import::validate_network(&plan, &device.inventory)
            .map_err(|reason| refused(reason.to_string()))?;
        // L’installation passe par la carte de démarrage, en DHCP, sauf si elle est la principale
        // ou fait partie de son agrégat : elle en prend alors l’adresse.
        let moved = chosen != boot.key()
            && (main_group.is_empty() || self.value(&boot.field("bond")) != main_group);
        let mode = if moved {
            json!("dhcp")
        } else {
            let main = &plan["interfaces"][primary];
            main["bond"]["name"]
                .as_str()
                .and_then(|group| {
                    pxe::array_values(&plan["interfaces"])
                        .find(|nic| nic["bond"]["name"] == group && nic["bond"]["role"] == "master")
                })
                .unwrap_or(main)["mode"]
                .clone()
        };
        for field in ["static_ip", "static_cidr", "static_gateway", "static_dns", "static_netmask"] {
            snapshot[field] = Value::Null;
        }
        if mode == "static" {
            if let Some(entries) = snapshot.as_object_mut() {
                entries.remove("dhcp_reserved_ip");
            }
        }
        snapshot["network_mode"] = mode;
        snapshot["network"] = plan;
        Ok(moved)
    }

    pub(super) fn hidden_fields(&self, html: &mut String) -> std::fmt::Result {
        if !self.per_card() {
            return Ok(());
        }
        for (name, value) in self.0.iter().filter(|(_, value)| !value.is_empty()) {
            write!(html, r#"<input type="hidden" name="{name}" value=""#)?;
            escape(html, value);
            html.push_str(r#"">"#);
        }
        Ok(())
    }
}

// La partie « Réseau » des formulaires avancé et manuel. Absente sans carte relevée.
pub(super) fn fields(
    db: &Connection,
    html: &mut String,
    device: &Device,
    draft: &Draft,
    keep: &str,
) -> Result<(), ErrorBox> {
    let cards = cards(device);
    if cards.is_empty() {
        return Ok(());
    }
    let boot = cards.first().is_some_and(|card| card.boot);
    html.push_str(r#"<fieldset class="form-stack"><legend>Réseau</legend><div class="field"><label for="network-scope">Réseau de cette installation</label>"#);
    write!(
        html,
        r#"<select id="network-scope" name="{SCOPE}"{}>"#,
        draft.attributes(SCOPE, "network-scope-help")
    )?;
    let scope = draft.value(SCOPE, "");
    select_option(html, scope, "", keep)?;
    if boot {
        select_option(html, scope, PER_CARD, "Régler carte par carte")?;
    }
    html.push_str("</select>");
    draft.problem(html, SCOPE);
    html.push_str(r#"<small id="network-scope-help">"#);
    html.push_str(if boot {
        "Pour plusieurs cartes, un VLAN ou un agrégat. Ces réglages ne concernent que cette installation."
    } else {
        "La carte de démarrage PXE ne figure pas dans le dernier inventaire : relancez la découverte pour régler le réseau carte par carte."
    });
    html.push_str("</small></div>");
    if boot {
        let refused = !draft.attributes(SCOPE, "").is_empty();
        let open = if scope == PER_CARD || refused { " open" } else { "" };
        write!(html, "<details{open}><summary>Cartes de l’appareil ({})</summary>", cards.len())?;
        let dns = migrations::dns_list(&Value::String(setting(db, "default_dns")?)).join(" ");
        let choices: Vec<_> = cards.iter().map(|card| (card.key(), card.label())).collect();
        let choices: Vec<_> = choices.iter().map(|(key, label)| (key.as_str(), label.as_str())).collect();
        select(html, draft, PRIMARY, "Carte principale du serveur installé", &cards[0].key(), &choices)?;
        html.push_str("<p>Elle porte la route par défaut et l’adresse du serveur. L’installation passe toujours par la carte de démarrage PXE : laissez-la en DHCP si la principale ne joint pas TWT Deploy.</p>");
        for card in &cards {
            card_fields(html, draft, card, &dns)?;
        }
        html.push_str("</details>");
    }
    html.push_str("</fieldset>");
    Ok(())
}

fn card_fields(html: &mut String, draft: &Draft, card: &Card, dns: &str) -> std::fmt::Result {
    html.push_str(r#"<fieldset class="form-stack"><legend>"#);
    escape(html, &card.label());
    html.push_str("</legend>");
    let modes = [("dhcp", "DHCP"), ("static", "IPv4 fixe"), ("disabled", "Non configurée")];
    select(html, draft, &card.field("mode"), "Configuration IPv4", card.default_mode(), &modes)?;
    input(html, draft, &card.field("ip"), "Adresse IPv4 fixe", "", "")?;
    input(html, draft, &card.field("cidr"), "Préfixe réseau", "24", r#" type="number" min="1" max="32""#)?;
    input(html, draft, &card.field("gateway"), "Passerelle IPv4 (carte principale)", "", "")?;
    input(html, draft, &card.field("dns"), "DNS IPv4", dns, "")?;
    input(html, draft, &card.field("vlan"), "VLAN (facultatif)", "", r#" type="number" min="1" max="4094""#)?;
    input(html, draft, &card.field("bond"), "Nom de l’agrégat (facultatif)", "", r#" maxlength="15" placeholder="bond0""#)?;
    let roles = [("", "Aucun"), ("master", "Maître"), ("slave", "Membre")];
    select(html, draft, &card.field("role"), "Rôle dans l’agrégat", "", &roles)?;
    let bond_modes: Vec<_> = BOND_MODES.iter().map(|mode| (*mode, *mode)).collect();
    select(html, draft, &card.field("bond_mode"), "Mode d’agrégation (carte maître)", BOND_MODES[0], &bond_modes)?;
    html.push_str("</fieldset>");
    Ok(())
}

fn input(
    html: &mut String,
    draft: &Draft,
    name: &str,
    label: &str,
    default: &str,
    attributes: &str,
) -> std::fmt::Result {
    write!(
        html,
        r#"<div class="field"><label for="{name}">{label}</label><input id="{name}" name="{name}" autocomplete="off" spellcheck="false"{attributes} value=""#
    )?;
    escape(html, draft.value(name, default));
    html.push_str(r#""></div>"#);
    Ok(())
}

fn select(
    html: &mut String,
    draft: &Draft,
    name: &str,
    label: &str,
    default: &str,
    options: &[(&str, &str)],
) -> std::fmt::Result {
    write!(html, r#"<div class="field"><label for="{name}">{label}</label><select id="{name}" name="{name}">"#)?;
    let current = draft.value(name, default);
    for (value, label) in options {
        select_option(html, current, value, label)?;
    }
    html.push_str("</select></div>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{debian_media, html, DatabaseFile, INSTALLABLE};
    use hyper::StatusCode;

    // L’appareil de `INSTALLABLE`, avec trois cartes filaires et une carte sans fil.
    const CARDS: &str = r#"UPDATE machines SET inventory_json='{"boot_mac":"02:00:00:00:00:07",
        "disks":[{"name":"sda","serial":"DEMO-01","size_bytes":64000000000,"identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}],
        "interfaces":[{"name":"enp2s0","mac":"02:00:00:00:00:08","type":"ethernet"},
          {"name":"enp1s0","mac":"02:00:00:00:00:07","type":"ethernet","speed_mbps":1000},
          {"name":"enp3s0","mac":"02:00:00:00:00:09","type":"ethernet"},
          {"name":"wlan0","mac":"02:00:00:00:00:0a","type":"wifi"},
          {"name":"dummy0","mac":"02:00:00:00:00:0b","type":"ethernet","driver":""}]}' WHERE id=7;"#;
    const BOOT: &str = "net_020000000007";
    const SECOND: &str = "net_020000000008";

    fn database(seed: &str) -> DatabaseFile {
        debian_media();
        DatabaseFile::new(&format!("{INSTALLABLE}{CARDS}{seed}"))
    }

    fn per_card(settings: &[(&str, &str, &str)]) -> Vec<(String, String)> {
        let mut fields = vec![(SCOPE.to_owned(), PER_CARD.to_owned())];
        fields.extend(
            settings
                .iter()
                .map(|(card, key, value)| (format!("{card}_{key}"), (*value).to_owned())),
        );
        fields
    }

    // `extra` remplace les champs de base qui portent le même nom.
    fn post(file: &DatabaseFile, route: advanced::Route, fields: &[(String, String)], extra: &[(&str, &str)]) -> (StatusCode, String) {
        let mut values = vec![("hostname", "srv-demo"), ("image", "1"), ("preset", "1"), ("disk", "/dev/sda:DEMO-01")];
        for &(key, value) in extra {
            values.retain(|(name, _)| *name != key);
            values.push((key, value));
        }
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values)
            .extend_pairs(fields)
            .finish();
        let reply = advanced::submit(&route, &file.0, 7, body.as_bytes(), "operator", false).unwrap();
        (reply.status(), html(reply))
    }

    // Vérifie puis confirme ; renvoie la page de vérification.
    fn install(file: &DatabaseFile, fields: &[(String, String)]) -> String {
        let (status, review) = post(file, advanced::Route::Review, fields, &[]);
        assert_eq!(status, StatusCode::OK, "{review}");
        let fingerprint = review
            .split(r#"name="review" value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("review fingerprint");
        let (status, page) = post(file, advanced::Route::Form, fields, &[("review", fingerprint), ("confirm", "yes")]);
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        review
    }

    fn planned(file: &DatabaseFile) -> Value {
        let raw: String = file
            .open()
            .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    fn count(file: &DatabaseFile, table: &str) -> i64 {
        file.open()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn each_card_is_set_for_this_installation_and_the_model_stays_as_it_was() {
        let file = database("");
        let fields = per_card(&[
            (BOOT, "mode", "static"),
            (BOOT, "ip", "192.0.2.30"),
            (BOOT, "gateway", "192.0.2.254"),
            (BOOT, "dns", "192.0.2.53"),
            (SECOND, "mode", "dhcp"),
            (SECOND, "vlan", "20"),
        ]);

        let review = install(&file, &fields);

        assert!(review.contains("02:00:00:00:00:07 · 192.0.2.30/24 · Passerelle 192.0.2.254 · DNS 192.0.2.53 · principale"), "{review}");
        assert!(review.contains("02:00:00:00:00:08 · DHCP · VLAN 20"), "{review}");
        assert!(review.contains("Les cartes qui n’y figurent pas ne sont pas configurées."));
        assert!(review.contains(r#"<input type="hidden" name="net_020000000008_vlan" value="20">"#));
        let plan = planned(&file);
        assert_eq!(plan["network_mode"], "static");
        assert_eq!(plan["network"]["primary"], 0);
        let interfaces = plan["network"]["interfaces"].as_array().unwrap();
        assert_eq!(interfaces.len(), 2, "{plan}");
        assert_eq!(interfaces[0]["match"]["mac"], "02:00:00:00:00:07");
        assert_eq!(interfaces[1]["vlan"]["id"], 20);
        let model: (String, Option<String>) = file
            .open()
            .query_row("SELECT network_mode,advanced_config_json FROM presets WHERE id=1", [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        assert_eq!(model, ("dhcp".to_owned(), None));
    }

    #[test]
    fn an_aggregate_takes_its_address_from_its_master() {
        let file = database("");
        let fields = per_card(&[
            (BOOT, "bond", "bond0"),
            (BOOT, "role", "master"),
            (BOOT, "bond_mode", "802.3ad"),
            (SECOND, "bond", "bond0"),
            (SECOND, "role", "slave"),
        ]);

        let review = install(&file, &fields);

        assert!(review.contains("02:00:00:00:00:07 · DHCP · agrégat bond0 (maître, 802.3ad)"), "{review}");
        assert!(review.contains("02:00:00:00:00:08 · agrégat bond0 (membre)"), "{review}");
        let plan = planned(&file);
        assert_eq!(plan["network_mode"], "dhcp");
        assert_eq!(plan["network"]["interfaces"][1]["bond"]["role"], "slave");
    }

    #[test]
    fn an_incoherent_network_is_refused_before_the_review() {
        let file = database("");
        let static_boot = |ip: &str, gateway: &str| {
            per_card(&[(BOOT, "mode", "static"), (BOOT, "ip", ip), (BOOT, "gateway", gateway), (BOOT, "dns", "192.0.2.53")])
        };
        let unselected = vec![(format!("{SECOND}_mode"), "dhcp".to_owned())];
        for (fields, expected) in [
            (unselected, 422),
            (vec![(SCOPE.to_owned(), "autre".to_owned())], 422),
            (static_boot("192.0.2.30", ""), 422),
            // Hors du réseau PXE, puis l’adresse du serveur.
            (static_boot("198.51.100.30", "198.51.100.1"), 422),
            (static_boot("192.0.2.1", "192.0.2.254"), 422),
            (per_card(&[(BOOT, "mode", "disabled")]), 422),
            (per_card(&[(BOOT, "vlan", "20")]), 422),
            (per_card(&[(SECOND, "vlan", "20")]), 422),
            (per_card(&[(SECOND, "mode", "dhcp"), (SECOND, "vlan", "4095")]), 422),
            (per_card(&[(SECOND, "bond", "bond0")]), 422),
            (per_card(&[(SECOND, "bond", "bond0"), (SECOND, "role", "slave")]), 422),
            (per_card(&[(SECOND, "bond", "bond0"), (SECOND, "role", "master"), (SECOND, "mode", "dhcp")]), 422),
            (per_card(&[("net_0200000000ff", "mode", "dhcp")]), 409),
            (per_card(&[("net_02000000000a", "mode", "dhcp")]), 409),
            // Une principale sans configuration, puis une carte qui n’est pas relevée.
            ([per_card(&[]), vec![(PRIMARY.to_owned(), "020000000008".to_owned())]].concat(), 422),
            ([per_card(&[]), vec![(PRIMARY.to_owned(), "0200000000ff".to_owned())]].concat(), 409),
            (vec![(PRIMARY.to_owned(), "020000000008".to_owned())], 422),
        ] {
            let (status, page) = post(&file, advanced::Route::Review, &fields, &[]);

            assert_eq!(status.as_u16(), expected, "{fields:?}: {page}");
            assert!(page.contains(r#"name="network_scope""#), "{fields:?}");
            assert!(!page.contains("Programmer l’installation"), "{fields:?}");
        }
        assert_eq!(count(&file, "actions"), 0);
    }

    #[test]
    fn a_fixed_boot_address_replaces_the_dhcp_reservation_and_dhcp_keeps_it() {
        const RESERVED: &str = "INSERT INTO dhcp_reservations(machine_id,interface,subnet,address)
            VALUES(7,'eth0','192.0.2.0/24','192.0.2.60');";
        for (mode, kept) in [("static", 0), ("dhcp", 1)] {
            let file = database(RESERVED);
            let fields = per_card(&[
                (BOOT, "mode", mode),
                (BOOT, "ip", "192.0.2.30"),
                (BOOT, "gateway", "192.0.2.254"),
                (BOOT, "dns", "192.0.2.53"),
            ]);

            let review = install(&file, &fields);

            assert_eq!(review.contains("La réservation DHCP de cet appareil sera supprimée"), kept == 0, "{mode}");
            assert_eq!(count(&file, "dhcp_reservations"), kept, "{mode}");
        }
    }

    #[test]
    fn another_card_can_be_the_primary_one_and_the_boot_card_keeps_the_pxe_lease() {
        let file = database(
            "INSERT INTO dhcp_reservations(machine_id,interface,subnet,address)
             VALUES(7,'eth0','192.0.2.0/24','192.0.2.60');",
        );
        // La principale est hors du réseau PXE, avec un VLAN ; une autre carte fixe sans passerelle.
        let mut fields = per_card(&[
            (SECOND, "mode", "static"),
            (SECOND, "ip", "198.51.100.30"),
            (SECOND, "gateway", "198.51.100.1"),
            (SECOND, "dns", "198.51.100.53"),
            (SECOND, "vlan", "30"),
            ("net_020000000009", "mode", "static"),
            ("net_020000000009", "ip", "203.0.113.30"),
            ("net_020000000009", "dns", "198.51.100.53"),
        ]);
        fields.push((PRIMARY.to_owned(), "020000000008".to_owned()));

        let review = install(&file, &fields);

        assert!(review.contains("02:00:00:00:00:08 · 198.51.100.30/24 · Passerelle 198.51.100.1 · DNS 198.51.100.53 · VLAN 30 · principale"), "{review}");
        assert!(review.contains("02:00:00:00:00:09 · 203.0.113.30/24 · DNS 198.51.100.53"), "{review}");
        assert!(review.contains("La carte principale n’est pas celle du démarrage PXE."));
        assert!(!review.contains("La réservation DHCP de cet appareil sera supprimée"));
        assert_eq!(count(&file, "dhcp_reservations"), 1);
        let plan = planned(&file);
        assert_eq!(plan["network_mode"], "dhcp");
        assert_eq!(plan["network"]["primary"], 1);
        assert_eq!(plan["network"]["interfaces"][0]["mode"], "dhcp");

        // Ce que l’installateur reçoit : la carte démarrée, sans l’adresse de la principale.
        let mut db = file.open();
        let reply = crate::preseed::serve(
            &mut db,
            Some("192.0.2.50".parse().unwrap()),
            "02:00:00:00:00:07",
            None,
        )
        .unwrap();
        assert_eq!(reply.status_code().0, 200);
        let preseed = String::from_utf8(reply.into_reader().into_inner()).unwrap();
        assert!(preseed.contains("d-i netcfg/choose_interface select 02:00:00:00:00:07\n"), "{preseed}");
        assert!(!preseed.contains("netcfg/get_ipaddress"));
        assert!(preseed.contains("/etc/network/interfaces.d/pxe-nic-01"));
    }

    #[test]
    fn a_boot_card_that_is_not_the_primary_one_can_be_left_aside_or_tagged() {
        for (mode, vlan, cards) in [("disabled", "", 1), ("dhcp", "20", 2)] {
            let file = database("");
            let mut fields = per_card(&[(BOOT, "mode", mode), (BOOT, "vlan", vlan), (SECOND, "mode", "dhcp")]);
            fields.push((PRIMARY.to_owned(), "020000000008".to_owned()));

            install(&file, &fields);

            let plan = planned(&file);
            assert_eq!(plan["network"]["interfaces"].as_array().unwrap().len(), cards, "{plan}");
            let primary = plan["network"]["primary"].as_u64().unwrap() as usize;
            assert_eq!(plan["network"]["interfaces"][primary]["match"]["mac"], "02:00:00:00:00:08");
        }
    }

    #[test]
    fn a_reservation_already_in_the_plan_stays_when_the_primary_card_is_another() {
        let file = database("");
        let db = file.open();
        let device = Device::get(&db, 7).unwrap().unwrap();
        let mut cards = Cards::default();
        for (name, value) in [(SCOPE, PER_CARD), (PRIMARY, "020000000008")] {
            cards.insert(name.to_owned(), value.to_owned());
        }
        cards.insert(format!("{SECOND}_mode"), "dhcp".to_owned());
        let mut snapshot = json!({"dhcp_reserved_ip":"192.0.2.60"});

        assert!(matches!(cards.apply(&device, &mut snapshot), Ok(true)));
        assert_eq!(snapshot["dhcp_reserved_ip"], "192.0.2.60");
    }

    #[test]
    fn both_forms_offer_the_wired_cards_with_the_boot_card_first() {
        let file = database("");
        let db = file.open();
        let device = Device::get(&db, 7).unwrap().unwrap();

        for page in [
            html(advanced::form(&db, 7, &device, false, &Draft::default()).unwrap()),
            html(super::super::manual::form(&db, 7, &device, false, &Draft::default()).unwrap()),
        ] {
            assert!(page.contains("Cartes de l’appareil (3)"), "{page}");
            assert!(page.contains("enp1s0 · 02:00:00:00:00:07 · 1000 Mbit/s · démarrage PXE"));
            assert!(page.find("enp1s0 · ") < page.find("enp2s0 · "));
            assert!(!page.contains("wlan0"));
            assert!(!page.contains("dummy0"));
            // La carte de démarrage est la principale proposée, et se règle comme les autres.
            assert!(page.contains(r#"name="network_primary""#));
            assert!(page.contains(r#"<option value="020000000007" selected>"#));
            assert!(page.contains(r#"name="net_020000000007_vlan""#));
            assert!(page.contains(r#"name="net_020000000008_vlan""#));
        }
    }

    #[test]
    fn a_single_card_setting_saved_from_the_device_is_taken_back_as_it_was() {
        // Le réglage DHCP de l’installation guidée ne laisse pas de plan de cartes.
        let file = database(
            r#"UPDATE machines SET preset_id=1,install_config_json='{"distro":"debian","codename":"trixie",
               "partition_mode":"default","network_mode":"dhcp","network":null,"root_login_mode":"disabled",
               "admin_user_login":"technique","admin_user_pwhash":"$6$demo"}' WHERE id=7;"#,
        );

        let (status, page) = post(&file, advanced::Route::Review, &[], &[("preset", "0")]);

        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains("<li>Interface PXE · DHCP</li>"), "{page}");
    }
}
