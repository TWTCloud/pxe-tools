// SPDX-License-Identifier: LGPL-3.0-only

mod git_probe;
mod options;
mod dhcp_form;

pub(super) use dhcp_form::accepts as dhcp_server_field;

use super::{
    admin::escape,
    ansible_settings::{self, Activation},
    images, plain,
    setup::redirect,
    ui::{self, WizardStep},
    ErrorBox, Reply,
};
use crate::{
    boot_networks::{self, Network as Link},
    connect,
    dhcp_server,
    pxe::parse_subnet,
    setting,
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fmt::Write, net::Ipv4Addr, path::Path};

const NETWORK_DRAFT: &str = "rust_wizard_network";
const OPTIONS_DRAFT: &str = "rust_wizard_options";
pub(super) const DEFERRED_NETWORK: &str = "rust_wizard_pending_activation";
pub(crate) const ACTIVATE_PXE: &str = "bootstrap:activate_initial_pxe";
pub(super) const PENDING_PXE_ADDRESS: &str = "pending_pxe_address";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Console,
    External,
    Proxy,
    Server,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Network {
    role: Role,
    interface: String,
    address: Ipv4Addr,
    subnet: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proxy_subnet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dhcp: Option<dhcp_server::Config>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    additional: Vec<Link>,
}

impl Network {
    pub(super) fn parse(
        fields: &HashMap<String, String>,
    ) -> Result<Self, (&'static str, &'static str)> {
        let role = match field(fields, "role") {
            "console" => Role::Console,
            "external" => Role::External,
            "proxy" => Role::Proxy,
            "server" => Role::Server,
            _ => {
                return Err((
                    "network-mode",
                    "Choisissez comment PXE Tools doit fonctionner avec votre réseau.",
                ))
            }
        };
        if role == Role::Console {
            return Ok(Self {
                role,
                interface: String::new(),
                address: Ipv4Addr::UNSPECIFIED,
                subnet: String::new(),
                proxy_subnet: None,
                dhcp: None,
                additional: Vec::new(),
            });
        }
        let mut selections: Vec<_> = fields
            .iter()
            .filter(|(name, value)| network_address_field(name) && !value.is_empty())
            .collect();
        selections.sort_unstable_by_key(|(key, _)| *key);
        let mut links = Vec::new();
        let detected_choice = !selections.is_empty();
        if detected_choice {
            let detected = boot_networks::detected();
            for (_, selection) in selections {
                let network = detected
                    .iter()
                    .find(|item| format!("{}|{}", item.interface, item.address) == *selection)
                    .ok_or(("network-addresses", "Une adresse choisie n’est plus disponible. Sélectionnez une adresse encore affichée."))?;
                links.push(network.clone());
            }
        }
        let custom_proxy = field(fields, "dhcp_proxy_cidr").trim();
        if links.len() > 1 {
            if role == Role::Server {
                return Err(("network-addresses", "Sélectionnez une seule interface pour le serveur DHCP de PXE Tools."));
            }
            if !boot_networks::valid(&links) {
                return Err((
                    "network-addresses",
                    "Cochez une seule IPv4 par interface et choisissez des sous-réseaux distincts.",
                ));
            }
            if !custom_proxy.is_empty() {
                return Err(("dhcp_proxy_cidr", "Videz le sous-réseau personnalisé pour utiliser automatiquement le réseau de chaque interface."));
            }
        }
        let (interface, address, subnet) = if links.is_empty() {
            (
                field(fields, "pxe_interface").to_owned(),
                field(fields, "pxe_ip").parse::<Ipv4Addr>().map_err(|_| {
                    ("pxe_ip", "Sélectionnez une IPv4 détectée ou saisissez l’adresse IPv4 attribuée à l’interface PXE.")
                })?,
                field(fields, "pxe_subnet").to_owned(),
            )
        } else {
            let first = links.remove(0);
            (first.interface, first.address, first.subnet)
        };
        let (network, mask) = parse_subnet(&subnet).ok_or((
            "pxe_subnet",
            "Indiquez le sous-réseau PXE au format IPv4/CIDR, par exemple 192.168.10.0/24.",
        ))?;
        if address.is_unspecified()
            || address.is_multicast()
            || address.is_broadcast()
            || u32::from(address) & mask != network
            || (mask.count_ones() <= 30
                && (u32::from(address) == network || u32::from(address) == (network | !mask)))
        {
            return Err((
                "pxe_ip",
                "Choisissez une adresse IPv4 d’hôte appartenant au sous-réseau PXE.",
            ));
        }
        let proxy_subnet = if role == Role::Proxy && !custom_proxy.is_empty() {
            let (network, mask) = parse_subnet(custom_proxy)
                .ok_or(("dhcp_proxy_cidr", "Indiquez un sous-réseau d’annonce du proxy au format IPv4/CIDR, par exemple 192.168.10.0/25."))?;
            if u32::from(address) & mask != network {
                return Err(("dhcp_proxy_cidr", "Le sous-réseau d’annonce du proxy doit contenir l’adresse IPv4 PXE du serveur. Laissez le champ vide pour utiliser le sous-réseau de l’interface."));
            }
            Some(format!("{}/{}", Ipv4Addr::from(network), mask.count_ones()))
        } else {
            None
        };
        let subnet = format!("{}/{}", Ipv4Addr::from(network), mask.count_ones());
        let dhcp = if role == Role::Server {
            let link = Link::new(interface.clone(), address, &subnet)
                .filter(|link| boot_networks::detected_static().contains(link))
                .ok_or((
                    if detected_choice { "network-addresses" } else { "pxe_ip" },
                    "Le serveur DHCP requiert une IPv4 fixe configurée dans Debian sur cette interface, avec le même préfixe.",
                ))?;
            Some(dhcp_form::parse(fields, &link)?)
        } else {
            None
        };
        let plan = Self {
            role,
            interface,
            address,
            subnet,
            proxy_subnet,
            dhcp,
            additional: links,
        };
        let field = if detected_choice {
            "network-addresses"
        } else {
            "pxe_ip"
        };
        plan.assigned().then_some(plan).ok_or((
            field,
            "Vérifiez que l’adresse IPv4 est attribuée à l’interface choisie sur le serveur.",
        ))
    }

    pub(super) fn current(db: &Connection) -> rusqlite::Result<Self> {
        let address = setting(db, "pxe_ip")?
            .parse()
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        let enabled = setting(db, "pxe_enabled")?;
        let dhcp = dhcp_server::configured(db)?.map(|(_, config)| config);
        let role = if enabled == "off" || (enabled.is_empty() && address.is_unspecified()) {
            Role::Console
        } else if dhcp.is_some() {
            Role::Server
        } else if setting(db, "dhcp_proxy_enabled")? == "on" {
            Role::Proxy
        } else {
            Role::External
        };
        let proxy = setting(db, "dhcp_proxy_network")?;
        let proxy_subnet = proxy
            .parse::<Ipv4Addr>()
            .ok()
            .zip(setting(db, "dhcp_proxy_netmask")?.parse::<Ipv4Addr>().ok())
            .and_then(|(network, mask)| {
                let mask = u32::from(mask);
                (mask.leading_ones() == mask.count_ones())
                    .then(|| format!("{network}/{}", mask.count_ones()))
            });
        Ok(Self {
            role,
            interface: setting(db, "pxe_interface")?,
            address,
            subnet: setting(db, "pxe_subnet")?,
            proxy_subnet,
            dhcp,
            additional: boot_networks::configured(db)?
                .map_or_else(Vec::new, |items| items.into_iter().skip(1).collect()),
        })
    }

    pub(super) fn enabled(&self) -> bool {
        self.role != Role::Console
    }

    pub(super) fn save(&self, db: &Connection) -> Result<(), ErrorBox> {
        store(db, PENDING_PXE_ADDRESS, "")?;
        db.execute("DELETE FROM settings WHERE key=?1", [DEFERRED_NETWORK])?;
        if self.enabled() {
            store(db, "pxe_interface", &self.interface)?;
            store(db, "pxe_ip", &self.address.to_string())?;
            store(db, "pxe_subnet", &self.subnet)?;
            store(db, "network_override", "off")?;
            let values = if self.additional.is_empty() {
                String::new()
            } else {
                let mut links = vec![
                    Link::new(self.interface.clone(), self.address, &self.subnet)
                        .ok_or("Invalid primary PXE network")?,
                ];
                links.extend(self.additional.iter().cloned());
                serde_json::to_string(&links)?
            };
            store(db, boot_networks::KEY, &values)?;
        }
        if self.role == Role::Proxy {
            let (network, mask) =
                parse_subnet(self.proxy_subnet.as_deref().unwrap_or(&self.subnet))
                    .ok_or("Invalid staged DHCP proxy subnet")?;
            store(
                db,
                "dhcp_proxy_network",
                &Ipv4Addr::from(network).to_string(),
            )?;
            store(db, "dhcp_proxy_netmask", &Ipv4Addr::from(mask).to_string())?;
        }
        let server = self.dhcp.as_ref().map(serde_json::to_string).transpose()?;
        store(db, dhcp_server::KEY, server.as_deref().unwrap_or_default())?;
        store(db, "pxe_enabled", if self.enabled() { "on" } else { "off" })?;
        store(
            db,
            "dhcp_proxy_enabled",
            if self.role == Role::Proxy {
                "on"
            } else {
                "off"
            },
        )?;
        Ok(())
    }

    fn assigned(&self) -> bool {
        if self.role == Role::Console {
            return true;
        }
        if self.role == Role::Server {
            return self.additional.is_empty() && Link::new(self.interface.clone(), self.address, &self.subnet)
                .is_some_and(|link| self.dhcp.as_ref().is_some_and(|config| config.valid(&link))
                    && boot_networks::detected_static().contains(&link));
        }
        #[cfg(target_os = "linux")]
        return super::validate_interface(self.address, &self.interface).is_ok()
            && self
                .additional
                .iter()
                .all(|link| super::validate_interface(link.address, &link.interface).is_ok());
        #[cfg(not(target_os = "linux"))]
        false
    }

    pub(super) fn reservations_fit(&self, db: &Connection) -> Result<bool, ErrorBox> {
        let Some(config) = &self.dhcp else { return Ok(true); };
        let link = Link::new(self.interface.clone(), self.address, &self.subnet)
            .ok_or("Interface DHCP invalide")?;
        match dhcp_server::reservations(db, &link, config) {
            Ok(_) => Ok(!dhcp_server::static_in_use(db, None, |address| config.in_pool(address))?),
            Err(rusqlite::Error::InvalidQuery) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

/// Keep the last usable address as the preference when the interface has aliases.
/// A replacement must belong to the configured boot subnet and proxy scope.
pub(crate) fn refresh_pxe_address(config: &Path) -> Result<String, ErrorBox> {
    if !config.try_exists()? {
        return Ok("unchanged".into());
    }
    let path = crate::configured_database(config).ok_or("SQLite configuration unavailable")?;
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = Network::current(&tx)?;
    if !plan.enabled() {
        return Ok("unchanged".into());
    }
    if plan.role == Role::Server {
        return Ok(if plan.assigned() { "unchanged" } else { "suspended" }.into());
    }
    if !plan.additional.is_empty() {
        return Ok("multiple".into());
    }
    let networks = boot_networks::detected();
    if networks
        .iter()
        .any(|item| item.interface == plan.interface && item.address == plan.address)
    {
        let pending = setting(&tx, PENDING_PXE_ADDRESS)?;
        return Ok(if pending.is_empty() {
            "unchanged".into()
        } else {
            pending
        });
    }

    let mut candidates: Vec<_> = networks
        .into_iter()
        .map(|item| (item.interface, item.address, item.subnet))
        .filter(|(interface, address, connected_subnet)| {
            let same_network = if plan.address.is_unspecified() {
                crate::pxe::client_in_subnet(*address, &plan.subnet)
            } else {
                crate::pxe::client_in_subnet(plan.address, connected_subnet)
            };
            *interface == plan.interface
                && same_network
                && (plan.role != Role::Proxy
                    || plan
                        .proxy_subnet
                        .as_ref()
                        .is_some_and(|subnet| crate::pxe::client_in_subnet(*address, subnet)))
        })
        .map(|(_, address, _)| address)
        .collect();
    candidates.sort_unstable();
    candidates.dedup();
    let [address] = candidates.as_slice() else {
        return Ok("suspended".into());
    };
    let address = address.to_string();
    store(&tx, "pxe_ip", &address)?;
    store(&tx, PENDING_PXE_ADDRESS, &address)?;
    tx.commit()?;
    Ok(address)
}

pub(crate) fn finish_pxe_address(config: &Path, address: Ipv4Addr) -> Result<(), ErrorBox> {
    let path = crate::configured_database(config).ok_or("SQLite configuration unavailable")?;
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = Network::current(&tx)?;
    if !plan.enabled()
        || plan.address != address
        || setting(&tx, PENDING_PXE_ADDRESS)? != address.to_string()
        || !plan.assigned()
    {
        return Err("PXE address changed while preparing the boot files".into());
    }
    store(&tx, PENDING_PXE_ADDRESS, "")?;
    tx.commit()?;
    Ok(())
}

pub(super) fn network_address_field(name: &str) -> bool {
    name == "network_address"
        || name
            .strip_prefix("network_address_")
            .and_then(|index| index.parse::<usize>().ok())
            .is_some_and(|index| index < 128)
}

pub(super) fn is_route(path: &str) -> bool {
    matches!(
        path,
        "/init/network" | "/init/options" | "/init/images" | "/init/done" | "/init/complete"
    )
}

pub(super) fn serve(db: &Connection, path: &Path, endpoint: &str, form: Option<&[u8]>) -> Reply {
    let reply = if let Some(data) = form {
        let mut values = HashMap::new();
        for (field, value) in form_urlencoded::parse(data) {
            if values
                .insert(field.into_owned(), value.into_owned())
                .is_some()
            {
                return invalid(endpoint, "Le formulaire est ambigu.");
            }
        }
        change(path, endpoint, &values)
    } else {
        view(db, endpoint)
    };
    reply.unwrap_or_else(|error| {
        eprintln!("Rust onboarding: {error}");
        plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "Configuration initiale indisponible\n",
        )
    })
}

fn pending(db: &Connection) -> rusqlite::Result<bool> {
    Ok(setting(db, "db_init_done")? == "1"
        && setting(db, "wizard_completed")? != "1"
        && setting(db, "pxe_enabled")? != "on")
}

pub(crate) fn onboarding_git_pending(db: &Connection) -> rusqlite::Result<bool> {
    Ok(pending(db)?
        && git_probe::fresh(db)?.is_some_and(|probe| probe.state == git_probe::State::Pending))
}

fn draft(db: &Connection) -> Result<Option<Network>, ErrorBox> {
    let saved = setting(db, NETWORK_DRAFT)?;
    if saved.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&saved)?))
}

fn draft_options(db: &Connection) -> Result<Option<options::Options>, ErrorBox> {
    let saved = setting(db, OPTIONS_DRAFT)?;
    if saved.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&saved)?))
}

pub(super) fn resume(db: &Connection, requested: &str) -> Result<&'static str, ErrorBox> {
    if draft(db)?.is_none() {
        return Ok("/init/network");
    }
    if requested == "/init/options" {
        return Ok("/init/options");
    }
    if requested == "/init/network" {
        return Ok("/init/network");
    }
    if draft_options(db)?.is_some() {
        Ok("/init/done")
    } else {
        Ok("/init/options")
    }
}

fn field<'a>(fields: &'a HashMap<String, String>, name: &str) -> &'a str {
    fields.get(name).map_or("", |value| value.trim())
}

fn view(db: &Connection, endpoint: &str) -> Result<Reply, ErrorBox> {
    if !pending(db)? {
        return Ok(redirect(StatusCode::FOUND, "/admin/inventaire"));
    }
    let plan = draft(db)?;
    if endpoint == "/init/network" {
        return Ok(network_page(plan.as_ref(), None));
    }
    let Some(plan) = plan else {
        return Ok(redirect(StatusCode::FOUND, "/init/network"));
    };
    match endpoint {
        "/init/images" => Ok(redirect(StatusCode::FOUND, options::ROUTE)),
        "/init/options" => options::page(db, None, None),
        "/init/done" => match draft_options(db)? {
            Some(options) => done_page(&plan, &options),
            None => Ok(redirect(StatusCode::FOUND, options::ROUTE)),
        },
        _ => Ok(plain(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed\n",
        )),
    }
}

fn change(
    path: &Path,
    endpoint: &str,
    fields: &HashMap<String, String>,
) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !pending(&tx)? {
        return Ok(plain(
            StatusCode::CONFLICT,
            "La configuration initiale est terminée.\n",
        ));
    }
    if endpoint == "/init/network" {
        let plan = match Network::parse(fields) {
            Ok(plan) => plan,
            Err(problem) => return Ok(network_page(draft(&tx)?.as_ref(), Some((fields, problem)))),
        };
        if !plan.reservations_fit(&tx)? {
            return Ok(network_page(Some(&plan), Some((fields, ("dhcp_first",
                "La plage ou les paramètres DHCP empiètent sur une réservation ou une adresse fixe connue. Choisissez des adresses libres."
            )))));
        }
        store(&tx, NETWORK_DRAFT, &serde_json::to_string(&plan)?)?;
        if draft_options(&tx)?.is_none() {
            store(
                &tx,
                OPTIONS_DRAFT,
                &serde_json::to_string(&options::Options::current(&tx)?)?,
            )?;
        }
        tx.commit()?;
        return Ok(redirect(StatusCode::SEE_OTHER, "/init/done"));
    }
    let Some(plan) = draft(&tx)? else {
        return Ok(redirect(StatusCode::SEE_OTHER, "/init/network"));
    };
    if endpoint == "/init/images" {
        return Ok(redirect(StatusCode::SEE_OTHER, options::ROUTE));
    }
    if endpoint == options::ROUTE {
        if fields.contains_key("git_probe_action") {
            let reply = git_probe::request(&tx, fields)?;
            tx.commit()?;
            return Ok(reply);
        }
        let mut options = match options::Options::parse(fields) {
            Ok(options) => options,
            Err(message) => return options::page(&tx, None, Some((StatusCode::UNPROCESSABLE_ENTITY, message))),
        };
        if matches!(field(fields, "git_lookup"), "check" | "refresh") && options.git {
            if !options::repository_url(&options.repository) {
                return options::page(&tx, Some(&options), Some((StatusCode::UNPROCESSABLE_ENTITY,
                    git_probe::INVALID_REPOSITORY)));
            }
            if field(fields, "git_lookup") == "check" {
                let profile = field(fields, "git_profile_path");
                if (!options.branch.is_empty() && !ansible_settings::valid_branch(&options.branch))
                    || !ansible_settings::valid_profile(profile)
                {
                    return options::page(&tx, Some(&options), Some((StatusCode::UNPROCESSABLE_ENTITY,
                        "Choisissez une branche valide et indiquez un chemin de profil relatif au dépôt.")));
                }
                git_probe::start(&tx, &options.repository, &options.branch, profile)?;
            }
            let reply = options::page(&tx, Some(&options), None)?;
            tx.commit()?;
            return Ok(reply);
        }
        if options.git && !git_probe::resolve(&tx, &mut options, field(fields, "git_probe"),
            field(fields, "git_profile_path"),
            field(fields, "git_whole_repository") == "on")? {
            return options::page(&tx, Some(&options), Some((StatusCode::UNPROCESSABLE_ENTITY,
                git_probe::INVALID_SELECTION)));
        }
        if let Some(feedback) = options.problem(&tx)? {
            return options::page(&tx, Some(&options), Some(feedback));
        }
        if !options.git {
            git_probe::clear(&tx)?;
        }
        store(&tx, OPTIONS_DRAFT, &serde_json::to_string(&options)?)?;
        tx.commit()?;
        return Ok(redirect(StatusCode::SEE_OTHER, "/init/done"));
    }
    if endpoint != "/init/complete" {
        return Ok(plain(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed\n",
        ));
    }
    if field(fields, "confirmation") != "yes" {
        return Ok(invalid(
            endpoint,
            "Confirmez la configuration affichée avant de l’appliquer.",
        ));
    }
    if !plan.assigned() {
        return Ok(invalid(
            "/init/network",
            "L’adresse IPv4 sélectionnée a changé. Confirmez de nouveau le réseau.",
        ));
    }
    if !plan.reservations_fit(&tx)? {
        return Ok(invalid("/init/network", "Les réservations ont changé. Vérifiez la plage DHCP."));
    }
    let Some(options) = draft_options(&tx)? else {
        return Ok(redirect(StatusCode::SEE_OTHER, options::ROUTE));
    };
    if field(fields, "plan") != serde_json::to_string(&plan)?
        || field(fields, "options") != serde_json::to_string(&options)?
    {
        return Ok(invalid(endpoint, "La configuration a changé depuis l’affichage du récapitulatif."));
    }
    if let Some(feedback) = options.problem(&tx)? {
        return options::page(&tx, Some(&options), Some(feedback));
    }
    let destination = match ansible_settings::configure_activation(&tx, options.ansible)? {
        Activation::Saved => "/overview?setup=complete",
        Activation::Installing => super::updates::ROUTE,
        Activation::Busy => {
            return Ok(ui::wizard_error(
                WizardStep::Confirmation,
                StatusCode::CONFLICT,
                ansible_settings::APT_BUSY,
                "/init/done",
            ));
        }
    };
    store(&tx, crate::iso_storage::KEY, &options.directory)?;
    store(&tx, "preset_git_enabled", if options.git { "on" } else { "off" })?;
    store(&tx, "ansible_repo_url", &options.repository)?;
    if options.git {
        store(&tx, "ansible_repo_branch", &options.branch)?;
        store(&tx, "ansible_repo_profile", &options.profile)?;
    }
    if plan.enabled() && !crate::alpine::all_ready() {
        store(&tx, "pxe_enabled", "off")?;
        store(&tx, "dhcp_proxy_enabled", "off")?;
        store(&tx, dhcp_server::KEY, "")?;
        store(&tx, DEFERRED_NETWORK, &serde_json::to_string(&plan)?)?;
        crate::alpine::queue(&tx, true)?;
        queue_initial_activation(&tx)?;
    } else {
        apply_network(&tx, &plan)?;
    }
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM catalog_entries)", [], |row| row.get::<_, bool>(0))? {
        images::refresh_catalog(&tx)?;
    }
    if options.git {
        enqueue(&tx, "preset:pull_github", "Import des modèles d’installation depuis Git")?;
    }
    store(&tx, "https_enabled", "on")?;
    store(&tx, "network_override", "off")?;
    store(&tx, "wizard_completed", "1")?;
    git_probe::clear(&tx)?;
    tx.execute(
        "DELETE FROM settings WHERE key IN (?1, ?2, 'rust_wizard_image', 'rust_wizard_additional_images', 'init_completed')",
        params![NETWORK_DRAFT, OPTIONS_DRAFT],
    )?;
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, destination))
}

fn apply_network(db: &Connection, plan: &Network) -> Result<(), ErrorBox> {
    plan.save(db)?;
    if plan.enabled() {
        enqueue(db, "bootstrap:build_grub", "Préparation du chargeur UEFI")?;
        enqueue(db, "bootstrap:render_templates", "Préparation des menus PXE")?;
        enqueue(db, "bootstrap:restart_dnsmasq", "Activation du réseau PXE")?;
    }
    Ok(())
}

pub(crate) fn queue_initial_activation(db: &Connection) -> rusqlite::Result<()> {
    if !setting(db, DEFERRED_NETWORK)?.is_empty() {
        enqueue(db, ACTIVATE_PXE, "Activation du réseau après préparation d’Alpine")?;
    }
    Ok(())
}

pub(crate) fn activate_initial_network(path: &Path, job: i64) -> Result<(), ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM init_jobs WHERE id=?1 AND job_type=?2 AND status='pending')",
        params![job, ACTIVATE_PXE], |row| row.get::<_, bool>(0))? {
        return Ok(());
    }
    let saved = setting(&tx, DEFERRED_NETWORK)?;
    let (status, message) = if saved.is_empty() {
        ("success", "Le réseau a été configuré depuis les paramètres.")
    } else if !crate::alpine::all_ready() {
        ("failed", "La préparation d’Alpine a échoué. Relancez-la dans Images PXE avant de réessayer cette tâche.")
    } else {
        let plan: Network = serde_json::from_str(&saved)?;
        if plan.assigned() && plan.reservations_fit(&tx)? {
            apply_network(&tx, &plan)?;
            ("success", "Préparation des menus et activation du réseau programmées.")
        } else {
            ("failed", "Les adresses ont changé. Vérifiez les interfaces dans Paramètres → Réseau PXE.")
        }
    };
    tx.execute("UPDATE init_jobs SET status=?2,message=?3,progress_percent=?4,
                 started_at=CURRENT_TIMESTAMP,ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP
                 WHERE id=?1", params![job, status, message, if status == "success" { 100 } else { 0 }])?;
    tx.commit()?;
    Ok(())
}

pub(super) fn store(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)
                ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn enqueue(db: &Connection, kind: &str, message: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message)
                SELECT ?1,'pending',?2 WHERE NOT EXISTS (
                    SELECT 1 FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running')
                )",
        params![kind, message],
    )?;
    Ok(())
}

fn invalid(endpoint: &str, message: &'static str) -> Reply {
    let (step, back) = match endpoint {
        "/init/network" => (WizardStep::Network, "/init/network"),
        "/init/options" => (WizardStep::Options, "/init/options"),
        _ => (WizardStep::Confirmation, "/init/done"),
    };
    ui::wizard_error(step, StatusCode::UNPROCESSABLE_ENTITY, message, back)
}

fn network_page(
    plan: Option<&Network>,
    feedback: Option<(&HashMap<String, String>, (&str, &str))>,
) -> Reply {
    let mut html = String::new();
    if let Some((_, (field, message))) = feedback {
        html.push_str(r#"<p id="wizard-network-problem" class="wizard-error" role="alert">"#);
        escape(&mut html, message);
        write!(
            &mut html,
            r##" <a href="#{field}">Aller au champ concerné</a>"##
        )
        .expect("write to String");
        html.push_str("</p>");
    }
    html.push_str(&render_network_form(
        plan,
        "/init/network",
        "Vérifier la configuration",
        feedback.map(|(fields, _)| fields),
        feedback.map(|(_, (field, _))| field),
    ));
    ui::wizard(
        Some(WizardStep::Network),
        "Choisir l’usage du réseau",
        &html,
        if feedback.is_some() {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            StatusCode::OK
        },
    )
}

pub(super) fn network_form(
    plan: Option<&Network>,
    action: &'static str,
    submit: &'static str,
) -> String {
    render_network_form(plan, action, submit, None, None)
}

fn render_network_form(
    plan: Option<&Network>,
    action: &'static str,
    submit: &'static str,
    attempted: Option<&HashMap<String, String>>,
    invalid_field: Option<&str>,
) -> String {
    let described_by = if attempted.is_some() {
        r#" aria-describedby="wizard-network-problem""#
    } else {
        ""
    };
    let mut html = format!(
        r#"<form class="form-stack wizard-network-form" method="post" action="{action}" data-network-form{described_by}>
<fieldset id="network-mode" class="form-stack network-modes" aria-describedby="network-dhcp-help"><legend>Mode de fonctionnement</legend>"#,
    );
    let current_role = plan.map_or(Role::Proxy, |saved| saved.role);
    for (name, label, help, role) in [
        (
            "proxy",
            "Faire démarrer mes appareils sur le réseau",
            "PXE Tools indique aux appareils comment démarrer, en complément de votre DHCP actuel.",
            Role::Proxy,
        ),
        (
            "external",
            "Utiliser un DHCP déjà configuré pour PXE",
            "Votre DHCP indique déjà aux appareils comment démarrer. PXE Tools fournit les fichiers.",
            Role::External,
        ),
        (
            "console",
            "Tester la console",
            "Explorez PXE Tools. Le démarrage par le réseau reste désactivé et vous pourrez l’activer plus tard.",
            Role::Console,
        ),
        (
            "server",
            "PXE Tools attribue les adresses IP",
            "PXE Tools devient le serveur DHCP du réseau choisi et fournit le démarrage PXE.",
            Role::Server,
        ),
    ] {
        let checked = if attempted.map_or(current_role == role, |fields| field(fields, "role") == name) {
            " checked"
        } else {
            ""
        };
        html.push_str(&format!(
            r#"<label class="check-label"><input type="radio" name="role" value="{name}"{checked}>
<span>{label}<small>{help}</small></span></label>"#
        ));
    }
    html.push_str(
        r#"<p id="network-dhcp-help" class="muted">Avec les deux premiers modes, votre routeur ou un serveur DHCP existant continue d’attribuer les adresses IP.</p>
</fieldset><fieldset class="form-stack wizard-network"><legend>Paramètres PXE</legend>"#,
    );
    let choices = boot_networks::detected();
    let saved_network = plan.filter(|saved| !saved.address.is_unspecified());
    let saved_links = saved_network.map_or_else(Vec::new, |saved| {
        Link::new(saved.interface.clone(), saved.address, &saved.subnet)
            .into_iter()
            .chain(saved.additional.iter().cloned())
            .collect()
    });
    let saved_count = saved_links.len();
    let selected = boot_networks::resolve(saved_links, &choices);
    let manual = choices.is_empty()
        || (saved_network.is_some() && selected.is_empty())
        || attempted.is_some_and(|fields| !field(fields, "pxe_ip").is_empty());
    if choices.is_empty() {
        html.push_str(r#"<p class="muted">Aucune adresse IPv4 active détectée. Vérifiez le raccordement puis actualisez la page, ou choisissez Tester la console.</p>"#);
    } else {
        html.push_str(r#"<fieldset id="network-addresses" class="form-stack network-addresses"><legend>Réseaux desservis</legend>
<p class="muted">Cochez une adresse par interface à desservir. Chaque réseau utilise l’IPv4 de son interface comme adresse du serveur PXE.</p>
<div class="network-address-list">"#);
        for (index, link) in choices.iter().take(128).enumerate() {
            let Link {
                interface,
                address: ip,
                subnet,
            } = link;
            let value = format!("{interface}|{ip}");
            let checked = if attempted.map_or(
                selected.contains(link) || (plan.is_none() && choices.len() == 1),
                |fields| {
                    fields.iter().any(|(key, selected)| {
                        key.starts_with("network_address_") && selected == &value
                    })
                },
            ) {
                " checked"
            } else {
                ""
            };
            html.push_str(&format!(r#"<label class="check-label"><input type="checkbox" name="network_address_{index}" value=""#));
            escape(&mut html, &value);
            html.push_str(&format!(r#""{checked}><span>"#));
            escape(&mut html, interface);
            html.push_str("<small>");
            escape(&mut html, &format!("{subnet} · Serveur PXE {ip}"));
            html.push_str("</small></span></label>");
        }
        html.push_str("</div></fieldset>");
        if saved_count > selected.len() {
            html.push_str(r#"<p class="muted">Certaines interfaces configurées sont indisponibles. Réactivez-les avant d’enregistrer pour les conserver.</p>"#);
        }
    }
    let open = if manual || matches!(invalid_field, Some("pxe_ip" | "pxe_subnet")) {
        " open"
    } else {
        ""
    };
    html.push_str(&format!(r#"<details{open}><summary>Saisir les paramètres IPv4</summary><div class="form-stack network-details network-manual">"#));
    if !choices.is_empty() {
        html.push_str(r#"<p class="muted">Décochez les réseaux détectés pour utiliser la saisie manuelle.</p>"#);
    }
    let address = saved_network.map_or_else(String::new, |saved| saved.address.to_string());
    for (key, label, value, example) in [
        (
            "pxe_interface",
            "Interface PXE",
            plan.map_or("", |plan| &plan.interface),
            "enp1s0",
        ),
        ("pxe_ip", "Adresse IPv4 attribuée", &address, "192.168.10.2"),
        (
            "pxe_subnet",
            "Sous-réseau PXE",
            plan.map_or("", |plan| &plan.subnet),
            "192.168.10.0/24",
        ),
    ] {
        let invalid = if invalid_field == Some(key) {
            r#" aria-invalid="true""#
        } else {
            ""
        };
        let error = if invalid_field == Some(key) {
            " wizard-network-problem"
        } else {
            ""
        };
        html.push_str(&format!(r#"<div class="field"><label for="{key}">{label}</label><input id="{key}" name="{key}" aria-describedby="{key}-example{error}"{invalid} autocomplete="off" spellcheck="false" value=""#));
        escape(
            &mut html,
            attempted.map_or(value, |fields| field(fields, key)),
        );
        html.push_str(&format!(
            r#""><small id="{key}-example">Exemple <code>{example}</code></small></div>"#
        ));
    }
    let proxy_subnet = plan
        .filter(|saved| saved.role == Role::Proxy)
        .and_then(|saved| {
            saved
                .proxy_subnet
                .as_deref()
                .filter(|cidr| parse_subnet(cidr) != parse_subnet(&saved.subnet))
        });
    let proxy_value = attempted.map_or(proxy_subnet.unwrap_or_default(), |fields| {
        field(fields, "dhcp_proxy_cidr")
    });
    let invalid_proxy = invalid_field == Some("dhcp_proxy_cidr");
    let proxy_open = if !proxy_value.is_empty() || invalid_proxy {
        " open"
    } else {
        ""
    };
    let proxy_invalid = if invalid_proxy {
        r#" aria-invalid="true""#
    } else {
        ""
    };
    let proxy_error = if invalid_proxy {
        " wizard-network-problem"
    } else {
        ""
    };
    html.push_str(&format!(r#"</div></details>
<p class="muted" data-proxy-multiple hidden>Avec plusieurs interfaces, le proxy utilise automatiquement le sous-réseau de chacune.</p>
<details class="network-proxy-subnet" data-proxy-scope{proxy_open}>
<summary>Avancé · Sous-réseau du proxy DHCP</summary><div class="field network-details">
<label for="dhcp_proxy_cidr">Réseau des appareils qui reçoivent les annonces PXE</label>
<input id="dhcp_proxy_cidr" name="dhcp_proxy_cidr" aria-describedby="dhcp-proxy-help{proxy_error}"{proxy_invalid} autocomplete="off" spellcheck="false" value=""#));
    escape(&mut html, proxy_value);
    html.push_str(r#""><small id="dhcp-proxy-help">Facultatif. Si le champ est vide, PXE Tools répond sur le réseau de l’interface choisie. Pour limiter les réponses à une partie de ce réseau, indiquez une plage qui contient aussi l’adresse IPv4 du serveur.</small></div></details>"#);
    dhcp_form::render(&mut html, plan.and_then(|plan| plan.dhcp.as_ref()), attempted, invalid_field);
    html.push_str(&format!(r#"</fieldset><div class="form-actions wizard-footer"><button type="submit">{submit}</button></div></form>"#));
    html
}

fn done_page(plan: &Network, options: &options::Options) -> Result<Reply, ErrorBox> {
    let mut html = String::from(
        r#"<div class="wizard-review"><section aria-labelledby="review-network"><div class="wizard-review-heading"><h2 id="review-network">Démarrage réseau</h2><a href="/init/network">Modifier le réseau</a></div><dl class="wizard-summary"><dt>Mode</dt><dd>"#,
    );
    if plan.role == Role::Console {
        html.push_str("Désactivé. Vous pourrez explorer la console et activer PXE plus tard.</dd>");
    } else {
        html.push_str(match plan.role {
            Role::Server => "PXE Tools attribue les adresses IP",
            Role::Proxy => "Ajouter PXE au DHCP existant (proxy DHCP)",
            _ => "Utiliser un DHCP déjà configuré pour PXE",
        });
        html.push_str("</dd><dt>Interface</dt><dd>");
        escape(&mut html, &plan.interface);
        html.push_str("</dd><dt>Adresse IPv4</dt><dd>");
        escape(&mut html, &plan.address.to_string());
        html.push_str("</dd><dt>Sous-réseau</dt><dd>");
        escape(&mut html, &plan.subnet);
        html.push_str("</dd>");
        for item in &plan.additional {
            html.push_str("<dt>Autre interface</dt><dd>");
            escape(
                &mut html,
                &format!("{} · {} · {}", item.interface, item.subnet, item.address),
            );
            html.push_str("</dd>");
        }
        if let Some(cidr) = &plan.proxy_subnet {
            html.push_str("<dt>Sous-réseau du proxy DHCP</dt><dd>");
            escape(&mut html, cidr);
            html.push_str("</dd>");
        }
        if let Some(config) = &plan.dhcp {
            write!(html, "<dt>Plage DHCP</dt><dd>{} à {}</dd>", config.first, config.last)?;
            if let Some(gateway) = config.gateway {
                write!(html, "<dt>Passerelle IPv4</dt><dd>{gateway}</dd>")?;
            }
            if !config.dns.is_empty() {
                write!(html, "<dt>DNS IPv4</dt><dd>{}</dd>",
                       config.dns.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(", "))?;
            }
        }
        html.push_str("<dt>Secours PXE</dt><dd>Alpine · ");
        html.push_str(if crate::alpine::all_ready() { "Prêt" } else { "Préparation en arrière-plan après validation" });
        html.push_str("</dd>");
    }
    html.push_str(r#"</dl></section><section aria-labelledby="review-options"><div class="wizard-review-heading"><h2 id="review-options">Stockage et intégrations</h2><a href="/init/options">Modifier les options</a></div><dl class="wizard-summary"><dt>Dossier d’import des ISO</dt><dd>"#);
    escape(
        &mut html,
        &crate::iso_storage::inbox(&options.directory).to_string_lossy(),
    );
    html.push_str("</dd><dt>Module Ansible</dt><dd>");
    html.push_str(if !options.ansible {
        "Désactivé"
    } else if crate::apt_updates::enabled() && !crate::apt_updates::module_installed() {
        "Installation et activation après validation"
    } else {
        "Activé"
    });
    html.push_str("</dd><dt>Synchronisation Git</dt><dd>");
    if options.git {
        escape(&mut html, &format!("{} · {}", options.repository, options.branch));
    } else {
        html.push_str("Désactivée");
    }
    html.push_str(r#"</dd></dl></section></div><form class="form-stack" method="post" action="/init/complete"><input type="hidden" name="plan" value=""#);
    escape(&mut html, &serde_json::to_string(plan)?);
    html.push_str(r#""><input type="hidden" name="options" value=""#);
    escape(&mut html, &serde_json::to_string(options)?);
    html.push_str(r#""><div class="form-actions wizard-footer">
<button type="submit" name="confirmation" value="yes">Appliquer la configuration</button></div></form>"#);
    Ok(ui::wizard(
        Some(WizardStep::Confirmation),
        "Vérifier la configuration",
        &html,
        StatusCode::OK,
    ))
}
