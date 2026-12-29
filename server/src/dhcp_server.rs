// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    boot_networks::{self, Network},
    configured_database, connect, pxe, setting,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{error::Error, net::Ipv4Addr, path::Path};

pub(crate) const KEY: &str = "pxe_dhcp_server";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub first: Ipv4Addr,
    pub last: Ipv4Addr,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
}

fn unicast(ip: Ipv4Addr) -> bool {
    ip.octets()[0] != 0 && ip.octets()[0] < 224 && !ip.is_loopback() && !ip.is_link_local()
}

impl Config {
    pub(crate) fn in_pool(&self, ip: Ipv4Addr) -> bool {
        (self.first..=self.last).contains(&ip)
    }

    pub(crate) fn valid(&self, network: &Network) -> bool {
        self.first <= self.last
            && self.available_host(self.first, network)
            && self.available_host(self.last, network)
            && !self.in_pool(network.address)
            && self.gateway.is_none_or(|ip| {
                self.host(ip, network) && ip != network.address && !self.in_pool(ip)
            })
            && self.dns.len() <= 3
            && self.dns.iter().all(|&ip| unicast(ip) && !self.in_pool(ip))
    }

    fn host(&self, ip: Ipv4Addr, network: &Network) -> bool {
        pxe::parse_subnet(&network.subnet).is_some_and(|(subnet, mask)| {
            let raw = u32::from(ip);
            (1..=30).contains(&mask.count_ones())
                && unicast(ip)
                && raw & mask == subnet
                && raw != subnet
                && raw != subnet | !mask
        })
    }

    fn available_host(&self, ip: Ipv4Addr, network: &Network) -> bool {
        self.host(ip, network)
            && ip != network.address
            && self.gateway != Some(ip)
            && !self.dns.contains(&ip)
    }

    pub(crate) fn reservable(&self, ip: Ipv4Addr, network: &Network) -> bool {
        self.available_host(ip, network) && !self.in_pool(ip)
    }
}

pub(crate) fn configured(db: &Connection) -> rusqlite::Result<Option<(Network, Config)>> {
    let raw = setting(db, KEY)?;
    if raw.is_empty() || setting(db, "pxe_enabled")? != "on" {
        return Ok(None);
    }
    let invalid = || rusqlite::Error::InvalidQuery;
    let config: Config = serde_json::from_str(&raw).map_err(|_| invalid())?;
    let address = setting(db, "pxe_ip")?.parse().map_err(|_| invalid())?;
    let network = Network::new(
        setting(db, "pxe_interface")?,
        address,
        &setting(db, "pxe_subnet")?,
    )
    .ok_or_else(invalid)?;
    if setting(db, "dhcp_proxy_enabled")? != "off"
        || !setting(db, boot_networks::KEY)?.is_empty()
        || !config.valid(&network)
    {
        return Err(invalid());
    }
    Ok(Some((network, config)))
}

#[derive(Serialize)]
pub(crate) struct Reservation {
    mac: String,
    address: Ipv4Addr,
}

pub(crate) fn reservations(
    db: &Connection,
    network: &Network,
    config: &Config,
) -> rusqlite::Result<Vec<Reservation>> {
    let mut statement = db.prepare(
        "SELECT m.mac, r.address FROM dhcp_reservations r JOIN machines m ON m.id=r.machine_id
         WHERE r.interface=?1 AND r.subnet=?2 ORDER BY m.mac",
    )?;
    let rows = statement.query_map(params![network.interface, network.subnet], |row| {
        let mac: String = row.get(0)?;
        let ip: String = row.get(1)?;
        let mut item = pxe::normalize_mac(&mac)
            .zip(ip.parse().ok())
            .map(|(mac, address)| Reservation { mac, address });
        if item
            .as_ref()
            .is_some_and(|item| !config.reservable(item.address, network))
        {
            item = None;
        }
        item.ok_or(rusqlite::Error::InvalidQuery)
    })?;
    rows.collect()
}

#[derive(Serialize)]
pub(crate) struct Service {
    network: Network,
    config: Config,
    reservations: Vec<Reservation>,
}

pub(crate) fn runtime(path: &Path) -> Result<Service, Box<dyn Error + Send + Sync>> {
    let database = configured_database(path).ok_or("Base SQLite indisponible")?;
    let mut db = connect(
        &database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction()?;
    let (network, config) = configured(&tx)?.ok_or("Serveur DHCP de TWT Deploy désactivé")?;
    if !boot_networks::detected_static().contains(&network) {
        return Err("L’IPv4 fixe du serveur DHCP doit être présente sur l’interface et le sous-réseau configurés".into());
    }
    let reservations = reservations(&tx, &network, &config)?;
    Ok(Service {
        network,
        config,
        reservations,
    })
}

pub(crate) fn reserved_address(
    db: &Connection,
    machine: i64,
) -> rusqlite::Result<Option<Ipv4Addr>> {
    let Some((network, config)) = configured(db)? else {
        return Ok(None);
    };
    let found: Option<String> = db.query_row(
        "SELECT address FROM dhcp_reservations WHERE machine_id=?1 AND interface=?2 AND subnet=?3",
        params![machine, network.interface, network.subnet],
        |row| row.get(0),
    ).optional()?;
    Ok(found
        .and_then(|ip| ip.parse().ok())
        .filter(|&ip| config.reservable(ip, &network)))
}

pub(crate) fn used_by_other(
    db: &Connection,
    machine: i64,
    network: &Network,
    address: Ipv4Addr,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM dhcp_reservations
           WHERE address=?1 AND interface=?2 AND subnet=?3 AND machine_id<>?4)",
        params![
            address.to_string(),
            network.interface,
            network.subnet,
            machine
        ],
        |row| row.get(0),
    )
}

pub(crate) fn static_addresses(plan: &Value) -> Vec<Ipv4Addr> {
    let interfaces = &plan["network"]["interfaces"];
    if pxe::array_values(interfaces).next().is_some() {
        return pxe::array_values(interfaces)
            .filter(|nic| nic["mode"] == "static")
            .filter_map(|nic| nic["static"]["ip"].as_str()?.parse().ok())
            .collect();
    }
    if plan["network_mode"] == "static" {
        plan["static_ip"]
            .as_str()
            .and_then(|ip| ip.parse().ok())
            .into_iter()
            .collect()
    } else {
        Vec::new()
    }
}

pub(crate) fn static_in_use(
    db: &Connection,
    except: Option<i64>,
    matches: impl Fn(Ipv4Addr) -> bool,
) -> rusqlite::Result<bool> {
    let mut statement = db.prepare(
        "SELECT install_config_json FROM machines WHERE id IS NOT ?1
           AND install_config_json IS NOT NULL AND install_config_json <> ''",
    )?;
    let mut rows = statement.query([except])?;
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        if let Ok(plan) = serde_json::from_str(&raw) {
            if static_addresses(&plan).into_iter().any(&matches) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
