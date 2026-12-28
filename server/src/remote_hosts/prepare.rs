// SPDX-License-Identifier: AGPL-3.0-only

//! Les commandes à coller sur un serveur : sa préparation, et le retrait de l’accès.

use super::{issue_code, key, Host, Outcome};
use hyper::http::uri::Authority;
use rusqlite::Connection;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Début de la ligne que la commande affiche quand elle n’a pas pu joindre TWT Deploy.
pub(super) const LINE: &str = "pxe-identity";

const PREPARE: &str = include_str!("prepare.sh");
const REVOKE: &str = include_str!("revoke.sh");

/// `https://nom[:port]`, sans rien d’autre : la valeur est écrite dans un script.
pub(super) fn valid_console(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|authority| {
        authority.parse::<Authority>().is_ok()
            && authority
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
    })
}

/// Les adresses d’où TWT Deploy se connecte, pour l’option `from=` de la clé.
fn origin(sources: &str) -> Option<String> {
    sources
        .split(',')
        .map(|entry| {
            let (address, prefix) = entry.split_once('/').unwrap_or((entry, ""));
            let ip: IpAddr = address.parse().ok()?;
            let bits = if ip.is_ipv4() { 32 } else { 128 };
            if entry.contains('/') {
                let length: u8 = prefix.parse().ok().filter(|length| *length <= bits)?;
                // OpenSSH écarte la clé si l’adresse d’un réseau garde des bits d’hôte.
                let network: IpAddr = match ip {
                    IpAddr::V4(ip) => {
                        let mask = u32::MAX.checked_shl(32 - u32::from(length)).unwrap_or(0);
                        Ipv4Addr::from(u32::from(ip) & mask).into()
                    }
                    IpAddr::V6(ip) => {
                        let mask = u128::MAX.checked_shl(128 - u32::from(length)).unwrap_or(0);
                        Ipv6Addr::from(u128::from(ip) & mask).into()
                    }
                };
                Some(format!("{network}/{length}"))
            } else {
                Some(ip.to_string())
            }
        })
        .collect::<Option<Vec<_>>>()
        .map(|entries| entries.join(","))
}

/// Le script entre par l’entrée standard : ni le code ni la clé ne sont des arguments visibles.
fn pasted(script: &str) -> String {
    format!(
        "if [ \"$(id -u)\" = 0 ]; then sh -s; else sudo sh -s; fi <<'PXE_TOOLS'\n{script}PXE_TOOLS\n"
    )
}

/// Remplace chaque `@NOM@` par une valeur entre apostrophes. Aucune valeur validée n’en contient.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(template.to_owned(), |script, (name, value)| {
        debug_assert!(!value.contains(['\'', '\n']), "{name}");
        script.replace(&format!("@{name}@"), &format!("'{value}'"))
    })
}

/// Le corps de chaque clé que TWT Deploy a pu poser, séparés par une espace.
fn blobs(db: &Connection) -> rusqlite::Result<String> {
    let issued = key::issued(db)?;
    Ok(issued.lines().filter_map(|key| key.split(' ').nth(1)).collect::<Vec<_>>().join(" "))
}

pub(super) fn command(
    db: &Connection,
    host: &Host,
    console: &str,
    from: Option<&str>,
    actor: &str,
) -> Outcome<String> {
    if !console.is_empty() && !valid_console(console) {
        return Err("Adresse de la console refusée : elle s’écrit https://nom ou https://nom:port.".into());
    }
    let public = key::public(db)?;
    let entry = match from {
        Some(sources) => format!(
            "from=\"{}\" {public}",
            origin(sources).ok_or("Adresse d’origine refusée : donnez des adresses IP séparées par des virgules.")?
        ),
        None => public.clone(),
    };
    let code = issue_code(db, host, actor)?;
    Ok(pasted(&fill(
        PREPARE,
        &[
            ("ACCOUNT", &host.account),
            ("ENTRY", &entry),
            ("BLOBS", &blobs(db)?),
            ("HOST", &host.id.to_string()),
            ("LINE", LINE),
            ("CODE", &code),
            ("CONSOLE", console),
        ],
    )))
}

pub(super) fn revocation(db: &Connection, host: &Host) -> Outcome<String> {
    Ok(pasted(&fill(REVOKE, &[("ACCOUNT", &host.account), ("BLOBS", &blobs(db)?)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_https_origin_enters_the_script() {
        for url in ["https://pxe.example.test", "https://192.0.2.1:8443", "https://[2001:db8::1]"] {
            assert!(valid_console(url), "{url}");
        }
        for url in [
            "http://pxe.example.test",
            "https://",
            "https://user@pxe.example.test",
            "https://pxe.example.test/path",
            "https://pxe.example.test'$(id)'",
            "https://pxe.example.test\nid",
        ] {
            assert!(!valid_console(url), "{url}");
        }
    }

    #[test]
    fn an_origin_is_a_list_of_addresses() {
        assert_eq!(origin("192.0.2.1,192.0.2.9/24,2001:DB8::1/64,192.0.2.1/0").as_deref(), Some("192.0.2.1,192.0.2.0/24,2001:db8::/64,0.0.0.0/0"));
        for sources in ["", "192.0.2.1,", "192.0.2.1/33", "192.0.2.1/", "*", "a\" command=\"id"] {
            assert!(origin(sources).is_none(), "{sources}");
        }
    }
}
