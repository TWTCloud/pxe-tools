// SPDX-License-Identifier: AGPL-3.0-only

use super::{escape, field};
use crate::{boot_networks::Network, dhcp_server::Config};
use std::{collections::HashMap, net::Ipv4Addr};

const FIELDS: [(&str, &str); 4] = [
    ("dhcp_first", "Première adresse à distribuer"),
    ("dhcp_last", "Dernière adresse à distribuer"),
    ("dhcp_gateway", "Passerelle IPv4"),
    ("dhcp_dns", "Serveurs DNS IPv4"),
];

pub(in crate::web) fn accepts(name: &str) -> bool {
    name == "dhcp_confirm" || FIELDS.iter().any(|(key, _)| *key == name)
}

pub(in crate::web) fn parse(
    fields: &HashMap<String, String>,
    network: &Network,
) -> Result<Config, (&'static str, &'static str)> {
    let address = |name: &'static str| {
        field(fields, name)
            .parse::<Ipv4Addr>()
            .map_err(|_| (name, "Indiquez une adresse IPv4 valide."))
    };
    let config = Config {
        first: address("dhcp_first")?,
        last: address("dhcp_last")?,
        gateway: (!field(fields, "dhcp_gateway").is_empty())
            .then(|| address("dhcp_gateway"))
            .transpose()?,
        dns: field(fields, "dhcp_dns")
            .split_ascii_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| {
                (
                    "dhcp_dns",
                    "Saisissez les adresses IPv4 des DNS, séparées par un espace.",
                )
            })?,
    };
    if config.dns.len() > 3 {
        return Err(("dhcp_dns", "Indiquez jusqu’à trois serveurs DNS."));
    }
    if !config.valid(network) {
        return Err(("dhcp_first", "Choisissez une plage ordonnée dans le sous-réseau et gardez hors de cette plage les adresses du serveur, de la passerelle et des DNS. La passerelle doit appartenir au sous-réseau."));
    }
    if field(fields, "dhcp_confirm") != "yes" {
        return Err((
            "dhcp_confirm",
            "Confirmez que TWT Deploy sera le seul serveur DHCP sur le réseau choisi.",
        ));
    }
    Ok(config)
}

pub(super) fn render(
    html: &mut String,
    saved: Option<&Config>,
    fields: Option<&HashMap<String, String>>,
    invalid: Option<&str>,
) {
    let values = saved.map_or_else(
        || [String::new(), String::new(), String::new(), String::new()],
        |config| {
            [
                config.first.to_string(),
                config.last.to_string(),
                config.gateway.map_or_else(String::new, |ip| ip.to_string()),
                config
                    .dns
                    .iter()
                    .map(Ipv4Addr::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            ]
        },
    );
    html.push_str(r#"<fieldset class="form-stack network-dhcp-server" data-dhcp-server><legend>Attribution des adresses IP</legend>
<p>Choisissez une interface avec une IPv4 fixe. Prévoyez une plage d’adresses libres et gardez hors de cette plage les adresses fixes et les réservations.</p>"#);
    for (index, ((id, label), value)) in FIELDS.into_iter().zip(values).enumerate() {
        let state = match invalid {
            Some(field) if field == id => r#" aria-invalid="true""#,
            _ => "",
        };
        let required = if index < 2 { " data-dhcp-required" } else { "" };
        html.push_str(&format!(r#"<div class="field"><label for="{id}">{label}</label><input id="{id}" name="{id}" maxlength="47" autocomplete="off" spellcheck="false"{state}{required} value=""#));
        escape(
            html,
            fields.map_or(value.as_str(), |fields| field(fields, id)),
        );
        html.push_str(r#"">"#);
        match id {
            "dhcp_gateway" => html.push_str("<small>Indiquez l’adresse de votre routeur si les appareils doivent joindre d’autres réseaux.</small>"),
            "dhcp_dns" => html.push_str("<small>Séparez les adresses par un espace. Laissez vide sur un réseau sans DNS.</small>"),
            _ => {}
        }
        html.push_str("</div>");
    }
    let checked = if fields.is_some_and(|fields| field(fields, "dhcp_confirm") == "yes") {
        " checked"
    } else {
        ""
    };
    html.push_str(&format!(r#"<label class="check-label"><input id="dhcp_confirm" name="dhcp_confirm" type="checkbox" value="yes" data-dhcp-required{checked}> <span>Je confirme que les autres serveurs DHCP de ce réseau seront désactivés avant l’application.</span></label></fieldset>"#));
}
