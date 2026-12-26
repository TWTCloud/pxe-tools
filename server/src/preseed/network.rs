// SPDX-License-Identifier: LGPL-3.0-only

use super::{fallback, list};
use crate::pxe::{array_values, is_php_array, normalize_mac};
use crate::{decimal, php_string, php_truthy};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{collections::HashSet, net::Ipv4Addr};

const BOND_SCRIPT: &str = include_str!("../../assets/pxe/target-bond.sh").trim_ascii_end();
const PRIMARY_SCRIPT: &str = include_str!("../../assets/pxe/target-primary.sh").trim_ascii_end();

pub(super) struct Network {
    pub(super) installer: String,
    // Commandes jouées sur le système installé.
    pub(super) target: Vec<String>,
    pub(super) packages: Vec<&'static str>,
}

impl Network {
    // `boot` est la carte démarrée en PXE : l’installateur passe par elle, quelle que soit la principale.
    pub(super) fn new(config: &Value, boot: Option<&str>) -> Option<Self> {
        let boot = boot.and_then(normalize_mac);
        let plan = &config["network"];
        let interfaces: Vec<_> = array_values(&plan["interfaces"]).collect();
        if interfaces.is_empty() {
            // Le preseed arrive après netcfg : sans écriture sur le système installé, l’IPv4 fixe
            // demandée reste un bail DHCP.
            if let Some(boot) = boot.as_deref().filter(|_| fixed_without_plan(config)) {
                return Self::new(&boot_card_plan(config, boot), Some(boot));
            }
            return Some(Self {
                installer: legacy(config, boot.as_deref())?,
                target: Vec::new(),
                packages: Vec::new(),
            });
        }

        let primary_index = usize::try_from(decimal(&php_string(&plan["primary"]))).ok()?;
        let primary = *interfaces.get(primary_index)?;
        let primary_mac = hardware(primary);
        let primary_group = group(primary);
        let boot_group = interfaces
            .iter()
            .copied()
            .find(|iface| boot.is_some() && hardware(iface) == boot)
            .and_then(group);
        // La principale n’est ni la carte de démarrage ni un agrégat qui la contient.
        let separate = boot.is_some()
            && primary_mac.is_some()
            && primary_mac != boot
            && !(primary_group.is_some() && primary_group == boot_group);
        if !matches!(mode(primary)?, "dhcp" | "static")
            || (php_truthy(&primary["vlan"]) && !separate)
        {
            return None;
        }
        // L’installateur n’écrit que la carte de démarrage, en DHCP : un preseed chargé par le
        // réseau arrive après sa configuration. Le reste s’écrit sur le système installé.
        let rewrite = boot.is_some()
            && boot_group.is_none()
            && (separate || (primary_group.is_none() && mode(primary)? == "static"));
        let mut seen = HashSet::new();
        let mut target = Vec::new();
        let mut packages = Vec::new();
        let mut selector = String::from("auto");
        let mut bonds = Vec::new();
        for (index, iface) in interfaces.into_iter().enumerate() {
            let mode = mode(iface)?;
            let mac = iface["match"]["mac"].as_str().filter(|raw| !raw.is_empty());
            let mac = if let Some(raw) = mac {
                let mac = normalize_mac(raw)?;
                if !raw.eq_ignore_ascii_case(&mac) || !seen.insert(mac.clone()) {
                    return None;
                }
                Some(mac)
            } else {
                None
            };
            if index == primary_index && iface["match_by"] == "mac" {
                if let Some(mac) = &mac {
                    selector.clone_from(mac);
                }
            }
            let vlan = vlan(&iface["vlan"])?;
            if php_truthy(&iface["bond"]) {
                if vlan.is_some() {
                    return None;
                }
                Bond::add_member(&mut bonds, iface, index, mac?)?;
            } else if mode != "disabled" && (index != primary_index || rewrite) {
                if vlan.is_some() && packages.is_empty() {
                    packages.push("vlan");
                }
                let routed = index == primary_index;
                let mac = mac.or_else(|| boot.clone().filter(|_| routed))?;
                target.push(render_card(iface, &mac, index, vlan, routed)?);
            }
        }

        let mut installer_address = primary;
        for bond in &mut bonds {
            let (master_index, master, bond_mode) = bond.master?;
            if bond.members.len() < 2 {
                return None;
            }
            if bond
                .members
                .iter()
                .any(|(index, _)| *index == primary_index)
            {
                installer_address = master;
            }
            bond.members
                .sort_by_key(|(index, _)| (*index != primary_index, *index != master_index));
            let routed = primary_group == Some(bond.name);
            target.push(bond.render(master, bond_mode, routed)?);
        }
        if !bonds.is_empty() {
            packages.push("ifenslave");
        }

        let settings = &installer_address["static"];
        let fixed = mode(installer_address)? == "static";
        if let Some(boot) = boot.as_deref().filter(|_| rewrite || fixed) {
            let dns = if fixed {
                list(&settings["dns"], &[])
                    .into_iter()
                    .map(|ip| ip.parse::<Ipv4Addr>().ok().map(|ip| ip.to_string()))
                    .collect::<Option<Vec<_>>>()?
            } else {
                Vec::new()
            };
            let script = PRIMARY_SCRIPT
                .replace("__PRIMARY__", primary_mac.as_deref().unwrap_or(boot))
                .replace("__BOOT__", if rewrite { boot } else { "" })
                .replace("__DNS__", &dns.join(" "));
            target.insert(
                0,
                format!(
                    "in-target /bin/bash -c 'echo {} | base64 -d | /bin/bash' || exit 1",
                    STANDARD.encode(script)
                ),
            );
        }
        let static_settings = (fixed && !separate).then_some([
            &settings["ip"],
            &settings["cidr"],
            &settings["gateway"],
            &settings["dns"],
        ]);
        let dhcp_comment = if separate {
            "# Carte de démarrage : DHCP ; la carte principale se règle sur le système installé"
        } else {
            "# Interface primaire : DHCP"
        };
        Some(Self {
            installer: render_installer(
                boot.as_deref().unwrap_or(&selector),
                dhcp_comment,
                static_settings,
            )?,
            target,
            packages,
        })
    }
}

fn hardware(interface: &Value) -> Option<String> {
    interface["match"]["mac"].as_str().and_then(normalize_mac)
}

// L’agrégat dont la carte fait partie.
fn group(interface: &Value) -> Option<&str> {
    php_truthy(&interface["bond"])
        .then(|| interface["bond"]["name"].as_str())
        .flatten()
}

// Seule la carte principale porte la route par défaut : un autre bail DHCP n’en pose pas et
// ne réécrit pas les serveurs DNS.
fn unrouted_dhcp(name: &str) -> String {
    format!("\ninterface {name}\nnogateway\nnohook resolv.conf\n")
}

struct Bond<'a> {
    name: &'a str,
    members: Vec<(usize, String)>,
    master: Option<(usize, &'a Value, &'a str)>,
}

impl<'a> Bond<'a> {
    fn add_member(
        bonds: &mut Vec<Self>,
        interface: &'a Value,
        index: usize,
        mac: String,
    ) -> Option<()> {
        let config = &interface["bond"];
        let name = config["name"].as_str()?;
        if name.len() > 15
            || !name.as_bytes().first()?.is_ascii_alphabetic()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return None;
        }
        let position = bonds.iter().position(|bond| bond.name == name);
        let group = match position {
            Some(position) => &mut bonds[position],
            None => {
                bonds.push(Self {
                    name,
                    members: Vec::new(),
                    master: None,
                });
                bonds.last_mut()?
            }
        };
        group.members.push((index, mac));
        match config["role"].as_str()? {
            "master" if group.master.is_none() && mode(interface)? != "disabled" => {
                let mode = config["mode"].as_str().unwrap_or("active-backup");
                if !matches!(
                    mode,
                    "active-backup"
                        | "balance-rr"
                        | "balance-xor"
                        | "broadcast"
                        | "802.3ad"
                        | "balance-tlb"
                        | "balance-alb"
                ) {
                    return None;
                }
                group.master = Some((index, interface, mode));
            }
            "slave" => {}
            _ => return None,
        }
        Some(())
    }

    fn render(&self, master: &Value, bond_mode: &str, routed: bool) -> Option<String> {
        let name = self.name;
        let mut stanza = format!("# Genere par PXE Tools : bond {name}\nauto {name}\n");
        stanza.push_str(&interface_stanza(name, master, routed)?);
        stanza.push_str(&format!("    bond-mode {bond_mode}\n    bond-miimon 100"));
        let active_backup = bond_mode == "active-backup";
        if active_backup {
            stanza.push_str("\n    bond-primary-reselect always\n    bond-updelay 5000");
        }
        let macs = self
            .members
            .iter()
            .map(|(_, mac)| mac.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let mut script = BOND_SCRIPT
            .replace("__MACS__", &macs)
            .replace("__STANZA__", &stanza)
            .replace("__BOND__", name)
            .replace("__ACTIVE_BACKUP__", if active_backup { "1" } else { "0" });
        if !routed && mode(master)? == "dhcp" {
            let block = STANDARD.encode(unrouted_dhcp(name));
            script.push_str(&format!("\necho {block} | base64 -d >> /etc/dhcpcd.conf"));
        }
        Some(format!(
            "in-target /bin/bash -c 'echo {} | base64 -d | /bin/bash'",
            STANDARD.encode(script)
        ))
    }
}

fn mode(interface: &Value) -> Option<&str> {
    match interface["mode"].as_str().unwrap_or("dhcp") {
        mode @ ("dhcp" | "static" | "disabled") => Some(mode),
        _ => None,
    }
}

fn vlan(value: &Value) -> Option<Option<u16>> {
    if !php_truthy(value) {
        return Some(None);
    }
    let id = php_string(&value["id"]).parse::<u16>().ok()?;
    (1..=4094).contains(&id).then_some(Some(id))
}

fn fixed_without_plan(config: &Value) -> bool {
    config["network_mode"] == "static" && php_truthy(&config["static_ip"])
}

// Les champs à plat d’une IPv4 fixe, exprimés comme le plan de la seule carte de démarrage.
fn boot_card_plan(config: &Value, boot: &str) -> Value {
    let dns: Vec<_> = dns_servers(&config["static_dns"])
        .into_iter()
        .filter(|server| server.parse::<Ipv4Addr>().is_ok())
        .collect();
    json!({"network":{"primary":0, "interfaces":[{
        "match_by":"mac", "match":{"mac":boot}, "mode":"static",
        "static":{"ip":config["static_ip"], "cidr":config["static_cidr"],
            "gateway":config["static_gateway"], "dns":dns}
    }]}})
}

fn legacy(config: &Value, boot: Option<&str>) -> Option<String> {
    let static_settings = fixed_without_plan(config).then_some([
        &config["static_ip"],
        &config["static_cidr"],
        &config["static_gateway"],
        &config["static_dns"],
    ]);
    render_installer(
        boot.unwrap_or("auto"),
        "# Réseau : DHCP (default)",
        static_settings,
    )
}

// Une liste, son écriture JSON, ou des adresses séparées par des virgules ou des espaces.
fn dns_servers(dns: &Value) -> Vec<String> {
    if is_php_array(dns) {
        return list(dns, &[]);
    }
    let raw = php_string(dns);
    if let Some(value) = serde_json::from_str::<Value>(&raw)
        .ok()
        .filter(is_php_array)
    {
        list(&value, &[])
    } else {
        raw.split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

fn render_installer(
    selector: &str,
    dhcp_comment: &str,
    static_settings: Option<[&Value; 4]>,
) -> Option<String> {
    let mut block = format!("d-i netcfg/choose_interface select {selector}");
    let Some([address, cidr, gateway, dns]) = static_settings else {
        block.push('\n');
        block.push_str(dhcp_comment);
        return Some(block);
    };
    let (address, netmask, gateway) = static_address(address, cidr, gateway)?;
    let dns = dns_servers(dns);
    block.push_str(&format!("\nd-i netcfg/disable_autoconfig boolean true\nd-i netcfg/get_ipaddress string {address}\nd-i netcfg/get_netmask string {netmask}\nd-i netcfg/get_gateway string {}\nd-i netcfg/get_nameservers string {}\nd-i netcfg/confirm_static boolean true",
        gateway.map(|ip| ip.to_string()).unwrap_or_default(), dns.join(" ")));
    Some(block)
}

fn static_address(
    address: &Value,
    cidr: &Value,
    gateway: &Value,
) -> Option<(Ipv4Addr, Ipv4Addr, Option<Ipv4Addr>)> {
    let address = address.as_str()?.parse().ok()?;
    let cidr = decimal(&php_string(cidr));
    let cidr = if cidr == 0 {
        24
    } else {
        cidr.clamp(1, 32) as u32
    };
    let netmask = Ipv4Addr::from(u32::MAX << (32 - cidr));
    let gateway = fallback(gateway, "");
    let gateway = if gateway.is_empty() {
        None
    } else {
        Some(gateway.parse().ok()?)
    };
    Some((address, netmask, gateway))
}

// `routed` : la carte principale, seule à recevoir une route par défaut.
fn render_card(
    iface: &Value,
    mac: &str,
    index: usize,
    vlan: Option<u16>,
    routed: bool,
) -> Option<String> {
    const DEVICE: &str = "__IFNAME__";
    let name = vlan.map_or_else(|| DEVICE.to_owned(), |id| format!("{DEVICE}.{id}"));
    let mut stanza = format!("# Géré par preseed multi-NIC (PXE Tools)\nauto {name}\n");
    stanza.push_str(&interface_stanza(&name, iface, routed)?);
    if vlan.is_some() {
        stanza.push_str(&format!("    vlan-raw-device {DEVICE}\n"));
    }
    let stanza = STANDARD.encode(stanza);
    let path = format!("/etc/network/interfaces.d/pxe-nic-{index:02}");
    let dhcpcd = if !routed && mode(iface)? == "dhcp" {
        let block = STANDARD.encode(unrouted_dhcp(&name));
        format!(r#"; echo {block} | base64 -d | sed "s/{DEVICE}/$ifname/g" >> /etc/dhcpcd.conf"#)
    } else {
        String::new()
    };
    Some(format!(
        r##"in-target /bin/bash -c 'ifname=$(ip -br link 2>/dev/null | awk -v m={mac} "BEGIN{{IGNORECASE=1}} tolower(\$3)==tolower(m){{print \$1; exit}}"); if [ -n "$ifname" ]; then echo {stanza} | base64 -d | sed "s/{DEVICE}/$ifname/g" > {path}{dhcpcd}; else echo "# NIC {mac} non trouvée au runtime" > {path}; fi'"##
    ))
}

fn interface_stanza(name: &str, iface: &Value, routed: bool) -> Option<String> {
    let mut stanza = String::new();
    if mode(iface)? == "static" {
        let st = &iface["static"];
        let (address, netmask, gateway) = static_address(&st["ip"], &st["cidr"], &st["gateway"])?;
        stanza.push_str(&format!(
            "iface {name} inet static\n    address {address}\n    netmask {netmask}\n"
        ));
        if let Some(gateway) = gateway.filter(|_| routed) {
            stanza.push_str(&format!("    gateway {gateway}\n"));
        }
        let dns = list(&st["dns"], &[]);
        if !dns.is_empty() {
            let dns = dns
                .into_iter()
                .map(|ip| ip.parse::<Ipv4Addr>().ok())
                .collect::<Option<Vec<_>>>()?;
            let dns = dns
                .iter()
                .map(Ipv4Addr::to_string)
                .collect::<Vec<_>>()
                .join(" ");
            stanza.push_str(&format!("    dns-nameservers {dns}\n"));
        }
    } else {
        stanza.push_str(&format!("iface {name} inet dhcp\n"));
        if !routed {
            stanza.push_str("    metric 2000\n");
        }
    }
    Some(stanza)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, process::Command};

    const BOOT: &str = "02:00:00:00:00:07";
    const MAIN: &str = "02:00:00:00:00:08";

    fn card(mac: &str, mode: &str) -> Value {
        json!({"match_by":"mac", "match":{"mac":mac}, "mode":mode,
            "static":{"ip":"198.51.100.30","cidr":24,"gateway":"198.51.100.1","dns":["198.51.100.53"]}})
    }

    fn network(cards: &[Value], primary: usize) -> Option<Network> {
        Network::new(
            &json!({"network":{"interfaces":cards,"primary":primary}}),
            Some(BOOT),
        )
    }

    // Les scripts et sections qu’une commande transporte en base64.
    fn payloads(command: &str) -> Vec<String> {
        command
            .split("echo ")
            .skip(1)
            .filter_map(|rest| rest.split_whitespace().next())
            .filter_map(|encoded| STANDARD.decode(encoded).ok())
            .filter_map(|bytes| String::from_utf8(bytes).ok())
            .collect()
    }

    // Joue le script de la carte principale sur un faux /etc et une fausse commande `ip`.
    fn run(script: &str, name: &str, cards: &[&str]) -> (bool, String, Option<String>) {
        let root = std::env::temp_dir().join(format!("pxe-net-{}-{name}", std::process::id()));
        fs::create_dir_all(root.join("etc/network")).unwrap();
        let interfaces = root.join("etc/network/interfaces");
        fs::write(
            &interfaces,
            "source /etc/network/interfaces.d/*\n\nauto lo\niface lo inet loopback\n\n\
             allow-hotplug enp1s0\niface enp1s0 inet dhcp\n",
        )
        .unwrap();
        let listing: String = cards
            .iter()
            .enumerate()
            .map(|(index, mac)| format!("enp{}s0 UP {mac} <BROADCAST>\\n", index + 1))
            .collect();
        let script = script.replace("/etc/", &format!("{}/etc/", root.display()));
        let done = Command::new("/bin/bash")
            .args(["-c", &format!("ip() {{ printf '{listing}'; }}\n{script}")])
            .status()
            .unwrap()
            .success();
        let left = fs::read_to_string(&interfaces).unwrap();
        let resolv = fs::read_to_string(root.join("etc/resolv.conf")).ok();
        fs::remove_dir_all(&root).unwrap();
        (done, left, resolv)
    }

    #[test]
    fn another_primary_card_is_written_on_the_system_and_the_installer_keeps_the_boot_card() {
        let plan = network(&[card(BOOT, "dhcp"), card(MAIN, "static")], 1).unwrap();

        assert!(plan.installer.starts_with(&format!(
            "d-i netcfg/choose_interface select {BOOT}\n"
        )));
        assert!(!plan.installer.contains("netcfg/get_ipaddress"));
        assert_eq!(plan.target.len(), 3);
        assert!(plan.target[0].ends_with("|| exit 1"));
        let boot = payloads(&plan.target[1]);
        assert!(boot[0].ends_with("iface __IFNAME__ inet dhcp\n    metric 2000\n"), "{boot:?}");
        assert_eq!(boot[1], "\ninterface __IFNAME__\nnogateway\nnohook resolv.conf\n");
        let main = payloads(&plan.target[2]);
        assert_eq!(main.len(), 1);
        assert!(main[0].contains("address 198.51.100.30\n"));
        assert!(main[0].contains("gateway 198.51.100.1\n"));

        let script = &payloads(&plan.target[0])[0];
        let (done, interfaces, resolv) = run(script, "both", &[BOOT, MAIN]);
        assert!(done);
        assert!(!interfaces.contains("enp1s0"), "{interfaces}");
        assert!(interfaces.contains("iface lo inet loopback"));
        assert_eq!(resolv.as_deref(), Some("nameserver 198.51.100.53\n"));

        // Sans la carte principale, rien n’est modifié et l’installation s’arrête.
        let (done, interfaces, resolv) = run(script, "absent", &[BOOT]);
        assert!(!done);
        assert!(interfaces.contains("iface enp1s0 inet dhcp"));
        assert_eq!(resolv, None);
    }

    #[test]
    fn only_the_primary_card_gets_a_gateway() {
        let plan = network(&[card(BOOT, "static"), card(MAIN, "static")], 1).unwrap();

        let boot = payloads(&plan.target[1]);
        assert!(boot[0].contains("inet static"));
        assert!(!boot[0].contains("gateway"), "{boot:?}");
        assert!(payloads(&plan.target[2])[0].contains("gateway"));
    }

    #[test]
    fn a_vlan_is_refused_only_on_a_boot_card_that_is_the_primary_one() {
        let tagged = |mac| {
            let mut card = card(mac, "dhcp");
            card["vlan"] = json!({"id":20});
            card
        };

        assert!(network(&[tagged(BOOT)], 0).is_none());
        let plan = network(&[card(BOOT, "dhcp"), tagged(MAIN)], 1).unwrap();
        assert_eq!(plan.packages, ["vlan"]);
        assert!(payloads(&plan.target[2])[0].contains("vlan-raw-device __IFNAME__"));
        let plan = network(&[tagged(BOOT), card(MAIN, "dhcp")], 1).unwrap();
        assert!(payloads(&plan.target[1])[0].contains("iface __IFNAME__.20 inet dhcp"));
    }

    #[test]
    fn a_boot_card_left_aside_loses_the_section_of_the_installer() {
        let plan = network(&[card(MAIN, "dhcp")], 0).unwrap();

        assert_eq!(plan.target.len(), 2);
        let (done, interfaces, resolv) = run(&payloads(&plan.target[0])[0], "aside", &[BOOT, MAIN]);
        assert!(done);
        assert!(!interfaces.contains("enp1s0"), "{interfaces}");
        assert_eq!(resolv, None);
    }

    #[test]
    fn a_boot_card_that_stays_primary_is_rewritten_only_for_a_fixed_address() {
        let plan = network(&[card(BOOT, "dhcp")], 0).unwrap();
        assert!(plan.target.is_empty());
        assert!(plan
            .installer
            .starts_with(&format!("d-i netcfg/choose_interface select {BOOT}\n")));

        let plan = network(&[card(BOOT, "static")], 0).unwrap();
        assert!(plan.installer.contains("netcfg/get_ipaddress string 198.51.100.30"));
        assert_eq!(plan.target.len(), 2);
        assert!(payloads(&plan.target[1])[0].contains("gateway 198.51.100.1"));
    }

    #[test]
    fn an_aggregate_without_the_boot_card_can_be_the_primary_one() {
        let member = |mac, role: &str| {
            let mut card = card(mac, "dhcp");
            card["bond"] = json!({"name":"bond0","role":role,"mode":"active-backup"});
            card
        };
        let cards = [
            card(BOOT, "dhcp"),
            member(MAIN, "master"),
            member("02:00:00:00:00:09", "slave"),
        ];

        let plan = network(&cards, 1).unwrap();

        let script = &payloads(&plan.target[0])[0];
        assert!(script.contains(&format!("m2n \"{BOOT}\"")), "{script}");
        assert_eq!(plan.packages, ["ifenslave"]);
    }

    #[test]
    fn a_fixed_address_without_a_card_plan_is_written_on_the_installed_system() {
        let config = json!({"network_mode":"static", "static_ip":"198.51.100.40", "static_cidr":24,
            "static_gateway":"198.51.100.1", "static_dns":["198.51.100.53", "2001:db8::53"]});

        let plan = Network::new(&config, Some(BOOT)).unwrap();

        assert!(plan.installer.contains("netcfg/get_ipaddress string 198.51.100.40\n"));
        assert_eq!(plan.target.len(), 2);
        let stanza = &payloads(&plan.target[1])[0];
        assert!(
            stanza.contains("iface __IFNAME__ inet static\n    address 198.51.100.40\n    netmask 255.255.255.0\n    gateway 198.51.100.1\n"),
            "{stanza}"
        );
        let (done, interfaces, resolv) = run(&payloads(&plan.target[0])[0], "fixed", &[BOOT]);
        assert!(done);
        assert!(!interfaces.contains("enp1s0"), "{interfaces}");
        assert_eq!(resolv.as_deref(), Some("nameserver 198.51.100.53\n"));

        let dhcp = Network::new(&json!({"network_mode":"dhcp"}), Some(BOOT)).unwrap();
        assert!(dhcp.target.is_empty());
    }
}
