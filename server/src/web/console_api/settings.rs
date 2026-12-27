// SPDX-License-Identifier: LGPL-3.0-only

//! Les réglages du serveur pour la nouvelle console : général, réseau PXE, certificat, port de la
//! console et effacement de l’inventaire. Les règles sont celles des pages HTML.

#[cfg(test)]
mod tests;

use super::{
    device_actions::{read, Nothing},
    error, method_not_allowed,
};
use crate::{
    boot_networks, connect, discovery, setting,
    web::{
        access::{Account, Permission},
        acme,
        jobs::json_reply,
        onboarding, overview, sessions, settings as pages, worker_status, ErrorBox, Reply, Site,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, sync::Arc};

const WORD: &str = "REINITIALISER";

pub(in crate::web) struct Context {
    pub(in crate::web) site: Arc<Site>,
    /// Faux derrière un proxy inverse, d’où le port de la console ne se change pas.
    pub(in crate::web) direct: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Discovery {
    boot_protocol: Option<String>,
    wait_minutes: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Dns {
    addresses: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Ipxe {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Session {
    idle_minutes: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct NetworkRequest {
    role: String,
    #[serde(default)]
    addresses: Vec<String>,
    custom_subnet: Option<String>,
    proxy_subnet: Option<String>,
    dhcp: Option<Dhcp>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dhcp {
    #[serde(default)]
    first: String,
    #[serde(default)]
    last: String,
    #[serde(default)]
    gateway: String,
    #[serde(default)]
    dns: Vec<String>,
    #[serde(default)]
    confirm: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Confirmed {
    confirm: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Pair {
    #[serde(default)]
    certificate: String,
    #[serde(default)]
    private_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Acme {
    mode: String,
    #[serde(default)]
    contact: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    directory: String,
    #[serde(default)]
    root_ca: String,
    #[serde(default)]
    terms: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Port {
    port: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Word {
    confirm: String,
}

pub(in crate::web) enum Route {
    General,
    Discovery(Option<Discovery>),
    Dns(Option<Dns>),
    Ipxe(Option<Ipxe>),
    Session(Option<Session>),
    Services,
    Network,
    SaveNetwork(Option<Box<NetworkRequest>>),
    Apply(Option<Nothing>),
    RebuildGrub(Option<Nothing>),
    RenewKey(Option<Confirmed>),
    Certificate,
    ImportCertificate(Option<Pair>),
    RestoreCertificate,
    Acme(Option<Box<Acme>>),
    Port,
    TryPort(Option<Port>),
    CancelPort,
    ResetInventory(Option<Word>),
}

impl Route {
    /// `None` : l’adresse n’est pas celle d’un réglage.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let Some(path) = path.strip_prefix("settings").filter(|rest| {
            rest.is_empty() || rest.starts_with('/')
        }) else {
            return Ok(None);
        };
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let segments: Vec<_> = path.split('/').skip(1).collect();
        let route = match (&segments[..], method) {
            ([], _) if readable => Self::General,
            (["discovery"], &Method::PATCH) => Self::Discovery(read(body)),
            (["dns"], &Method::PUT) => Self::Dns(read(body)),
            (["ipxe"], &Method::PUT) => Self::Ipxe(read(body)),
            (["session"], &Method::PUT) => Self::Session(read(body)),
            (["services"], _) if readable => Self::Services,
            (["network"], _) if readable => Self::Network,
            (["network"], &Method::PUT) => Self::SaveNetwork(read(body).map(Box::new)),
            (["pxe", "apply"], &Method::POST) => Self::Apply(read(body)),
            (["pxe", "rebuild-grub"], &Method::POST) => Self::RebuildGrub(read(body)),
            (["secure-boot", "renew"], &Method::POST) => Self::RenewKey(read(body)),
            (["certificate"], _) if readable => Self::Certificate,
            (["certificate"], &Method::PUT) => Self::ImportCertificate(read(body)),
            (["certificate"], &Method::DELETE) => Self::RestoreCertificate,
            (["certificate", "acme"], &Method::PUT) => Self::Acme(read(body).map(Box::new)),
            (["console-port"], _) if readable => Self::Port,
            (["console-port"], &Method::POST) => Self::TryPort(read(body)),
            (["console-port"], &Method::DELETE) => Self::CancelPort,
            (["reset-inventory"], &Method::POST) => Self::ResetInventory(read(body)),
            (
                [] | ["discovery" | "dns" | "ipxe" | "session" | "services" | "network"
                | "certificate" | "console-port" | "reset-inventory"]
                | ["pxe", "apply" | "rebuild-grub"]
                | ["secure-boot", "renew"]
                | ["certificate", "acme"],
                _,
            ) => return Err(method_not_allowed()),
            _ => return Ok(None),
        };
        Ok(Some(route))
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::General | Self::Services => Permission::SettingsRead,
            Self::Discovery(_) | Self::Dns(_) | Self::Ipxe(_) => Permission::SettingsEdit,
            _ => Permission::Admin,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        user: &str,
        context: &Context,
    ) -> Result<Reply, ErrorBox> {
        let site = &context.site;
        match self {
            Self::General => Ok(json_reply(StatusCode::OK, general(db, account)?)?),
            Self::Discovery(Some(body)) => discovery_settings(path, account, body),
            Self::Dns(Some(body)) => dns(path, account, body),
            Self::Ipxe(Some(body)) => ipxe(path, body.enabled),
            Self::Session(Some(body)) => session(path, account, body.idle_minutes),
            Self::Services => services(
                db,
                account,
                site.pxe_ip,
                site.boot_networks.as_deref(),
            ),
            Self::Network => Ok(json_reply(
                StatusCode::OK,
                onboarding::network_view(db, &boot_networks::detected())?,
            )?),
            Self::SaveNetwork(Some(body)) => save_network(path, body),
            Self::Apply(Some(_)) => queue(path, pages::APPLY_NETWORK),
            Self::RebuildGrub(Some(_)) => queue(path, pages::REBUILD_GRUB),
            Self::RenewKey(Some(Confirmed { confirm: true })) => queue(path, pages::RENEW_KEY),
            Self::RenewKey(Some(_)) => Ok(invalid(
                "confirm",
                "Confirmez le renouvellement de la clé Secure Boot.",
            )),
            Self::Certificate => certificate(site),
            Self::ImportCertificate(Some(pair)) => import_certificate(site, pair),
            Self::RestoreCertificate => match site.tls.restore_instance() {
                Ok(()) => certificate(site),
                Err((status, message)) => Ok(refused(status, &message)),
            },
            Self::Acme(Some(body)) => save_acme(site, body),
            Self::Port => Ok(json_reply(StatusCode::OK, port(context, user))?),
            Self::TryPort(Some(body)) => try_port(context, user, body.port),
            Self::CancelPort => Ok(if site.console_port.cancel_trial(user) {
                json_reply(StatusCode::OK, port(context, user))?
            } else {
                refused(StatusCode::CONFLICT, "Cet essai de port a expiré ou a déjà été traité.")
            }),
            Self::ResetInventory(Some(body)) => reset_inventory(path, &body.confirm),
            Self::Discovery(None)
            | Self::Dns(None)
            | Self::Ipxe(None)
            | Self::Session(None)
            | Self::SaveNetwork(None)
            | Self::Apply(None)
            | Self::RebuildGrub(None)
            | Self::RenewKey(None)
            | Self::ImportCertificate(None)
            | Self::Acme(None)
            | Self::TryPort(None)
            | Self::ResetInventory(None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
        }
    }
}

pub(super) fn invalid(field: &str, message: &str) -> Reply {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request",
        message,
        (!field.is_empty()).then_some(field),
    )
}

/// Un refus des pages, rendu avec le code que la console sait reconnaître.
pub(super) fn refused(status: StatusCode, message: &str) -> Reply {
    let code = match status {
        StatusCode::CONFLICT => "conflict",
        StatusCode::SERVICE_UNAVAILABLE => "unavailable",
        StatusCode::FORBIDDEN => "forbidden",
        _ => "invalid_request",
    };
    error(status, code, message, None)
}

fn general(db: &Connection, account: &Account) -> Result<Value, ErrorBox> {
    Ok(json!({
        "editable": {
            "general": account.allows(Permission::SettingsEdit),
            "administrator": account.admin,
            "session": account.admin && !account.is_external(),
        },
        "boot_protocol": if setting(db, "discovery_boot_proto")? == "tftp" { "tftp" } else { "http" },
        "discovery_wait_minutes": discovery::wait_minutes(db)?,
        "dns": serde_json::from_str::<Vec<String>>(&setting(db, "default_dns")?).unwrap_or_default(),
        "ipxe": setting(db, "ipxe_enabled")? == "on",
        "session": {
            "idle_minutes": sessions::idle_minutes(db)?,
            "max_minutes": sessions::MAX_MINUTES,
        },
    }))
}

/// Rien n’est gardé quand la réponse est un refus.
pub(super) fn write(
    path: &Path,
    run: impl FnOnce(&Transaction<'_>) -> Result<Reply, ErrorBox>,
) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let reply = run(&tx)?;
    if reply.status().is_success() {
        tx.commit()?;
    }
    Ok(reply)
}

fn saved(db: &Connection, account: &Account) -> Result<Reply, ErrorBox> {
    Ok(json_reply(StatusCode::OK, general(db, account)?)?)
}

fn discovery_settings(
    path: &Path,
    account: &Account,
    body: &Discovery,
) -> Result<Reply, ErrorBox> {
    if body.wait_minutes.is_some() && !account.admin {
        return Ok(refused(
            StatusCode::FORBIDDEN,
            "Seul un administrateur change le délai d’attente après découverte.",
        ));
    }
    write(path, |db| {
        if let Some(protocol) = &body.boot_protocol {
            if !matches!(protocol.as_str(), "http" | "tftp") {
                return Ok(invalid("boot_protocol", "Choisissez HTTP ou TFTP."));
            }
            onboarding::store(db, "discovery_boot_proto", protocol)?;
        }
        if let Some(minutes) = body.wait_minutes {
            if !matches!(minutes, 60 | 720 | 1440) {
                return Ok(invalid("wait_minutes", "Choisissez 60 minutes, 12 heures ou 24 heures."));
            }
            onboarding::store(db, discovery::WAIT_KEY, &minutes.to_string())?;
        }
        saved(db, account)
    })
}

fn dns(path: &Path, account: &Account, body: &Dns) -> Result<Reply, ErrorBox> {
    let addresses = match pages::dns_addresses(body.addresses.iter().map(String::as_str)) {
        Ok(addresses) => addresses,
        Err(index) => return Ok(invalid(&format!("addresses.{index}"), pages::DNS_PROBLEM)),
    };
    write(path, |db| {
        onboarding::store(db, "default_dns", &serde_json::to_string(&addresses)?)?;
        saved(db, account)
    })
}

fn accepted(jobs: Vec<i64>) -> Result<Reply, ErrorBox> {
    let jobs: Vec<_> = jobs.iter().map(i64::to_string).collect();
    Ok(json_reply(StatusCode::ACCEPTED, json!({ "job_ids": jobs }))?)
}

fn ipxe(path: &Path, enabled: bool) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        onboarding::store(db, "ipxe_enabled", if enabled { "on" } else { "off" })?;
        accepted(pages::enqueue(db, pages::RENDER_MENUS, pages::IPXE_JOB_IDS)?)
    })
}

fn session(path: &Path, account: &Account, minutes: i64) -> Result<Reply, ErrorBox> {
    if account.is_external() {
        return Ok(refused(
            StatusCode::FORBIDDEN,
            "La durée des sessions se règle chez votre fournisseur d’identité.",
        ));
    }
    let Some(minutes) = sessions::parse_idle_minutes(&minutes.to_string()) else {
        return Ok(invalid(
            "idle_minutes",
            "Choisissez un nombre entier de minutes compris entre 1 et 480.",
        ));
    };
    write(path, |db| {
        onboarding::store(db, sessions::IDLE_KEY, &minutes.to_string())?;
        saved(db, account)
    })
}

fn services(
    db: &Connection,
    account: &Account,
    bound: Option<std::net::Ipv4Addr>,
    bound_networks: Option<&[boot_networks::Network]>,
) -> Result<Reply, ErrorBox> {
    let network = overview::network(db, bound, bound_networks)?;
    let service = |id: &str, name: &str, details: &str, tone: &str, state: &str| {
        json!({ "id": id, "name": name, "details": details, "tone": tone, "state": state })
    };
    let mut services = vec![
        service("console", "Console web", "", "success", "Accessible"),
        service("http", "HTTP PXE", network.listener, network.tone, network.state),
        service("dhcp_proxy", "Proxy DHCP", "Configuration enregistrée", "neutral", network.proxy),
        service("boot_mode", "Mode de démarrage", network.role_details, "neutral", network.role),
    ];
    if account.allows(Permission::JobsRead) {
        let (tone, label, details) = worker_status::badge(db, crate::now())?;
        services.push(service("worker", "Service de traitement", &details, tone, label));
    }
    Ok(json_reply(StatusCode::OK, json!({ "services": services }))?)
}

/// Les noms de champs que lit la validation commune avec les pages.
pub(in crate::web) fn network_fields(request: &NetworkRequest) -> HashMap<String, String> {
    let mut fields = HashMap::from([("role".to_owned(), request.role.clone())]);
    let mut set = |name: String, value: &str| {
        fields.insert(name, value.trim().to_owned());
    };
    for (index, address) in request.addresses.iter().take(128).enumerate() {
        set(format!("network_address_{index}"), address);
    }
    if let Some(subnet) = &request.custom_subnet {
        set("custom_client_subnet".to_owned(), "yes");
        set("pxe_subnet".to_owned(), subnet);
    }
    if let Some(subnet) = &request.proxy_subnet {
        set("dhcp_proxy_cidr".to_owned(), subnet);
    }
    if let Some(dhcp) = &request.dhcp {
        set("dhcp_first".to_owned(), &dhcp.first);
        set("dhcp_last".to_owned(), &dhcp.last);
        set("dhcp_gateway".to_owned(), &dhcp.gateway);
        set("dhcp_dns".to_owned(), &dhcp.dns.join(" "));
        if dhcp.confirm {
            set("dhcp_confirm".to_owned(), "yes");
        }
    }
    fields
}

pub(in crate::web) fn network_field(field: &str) -> &'static str {
    match field {
        "network-mode" => "role",
        "network-addresses" => "addresses",
        "pxe_subnet" => "custom_subnet",
        "dhcp_proxy_cidr" => "proxy_subnet",
        "dhcp_first" => "dhcp.first",
        "dhcp_last" => "dhcp.last",
        "dhcp_gateway" => "dhcp.gateway",
        "dhcp_dns" => "dhcp.dns",
        "dhcp_confirm" => "dhcp.confirm",
        _ => "",
    }
}

fn save_network(path: &Path, body: &NetworkRequest) -> Result<Reply, ErrorBox> {
    let plan = match onboarding::Network::parse(&network_fields(body), onboarding::NetworkForm::Settings)
    {
        Ok(plan) => plan,
        Err((field, message)) => return Ok(invalid(network_field(field), message)),
    };
    write(path, |db| {
        Ok(match pages::apply_network(db, &plan)? {
            Ok(jobs) => accepted(jobs)?,
            Err((status, message)) => refused(status, message),
        })
    })
}

fn queue(path: &Path, jobs: &[(&str, &str)]) -> Result<Reply, ErrorBox> {
    write(path, |db| {
        accepted(pages::enqueue(db, jobs, pages::CONFIGURATION_JOB_IDS)?)
    })
}

fn certificate(site: &Site) -> Result<Reply, ErrorBox> {
    Ok(json_reply(StatusCode::OK, site.tls.view()?)?)
}

fn import_certificate(site: &Site, pair: &Pair) -> Result<Reply, ErrorBox> {
    if pair.certificate.trim().is_empty() {
        return Ok(invalid("certificate", "Collez le certificat et sa chaîne au format PEM."));
    }
    if pair.private_key.trim().is_empty() {
        return Ok(invalid("private_key", "Collez la clé privée de ce certificat au format PEM."));
    }
    match site
        .tls
        .import_pair(pair.certificate.clone(), pair.private_key.clone())
    {
        Ok(()) => certificate(site),
        Err((status, message)) => Ok(refused(status, &message)),
    }
}

fn save_acme(site: &Site, body: &Acme) -> Result<Reply, ErrorBox> {
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.append_pair("mode", &body.mode)
        .append_pair("email", &body.contact)
        .append_pair("host", &body.host)
        .append_pair("directory", &body.directory)
        .append_pair("root_ca", &body.root_ca);
    if body.terms {
        form.append_pair("terms", "on");
    }
    let Some(preference) = acme::Preference::parse(form.finish().as_bytes()) else {
        return Ok(if body.mode != "off" && !body.terms {
            invalid("terms", "Confirmez les conditions d’utilisation de l’autorité choisie.")
        } else {
            invalid("mode", "Choisissez un mode ACME proposé.")
        });
    };
    match site.tls.apply_acme(&preference) {
        Ok(()) => certificate(site),
        Err((status, message)) => Ok(refused(status, &message)),
    }
}

fn port(context: &Context, user: &str) -> Value {
    let view = context.site.console_port.view(user);
    json!({
        "port": view.port,
        "http_port": context.site.http_port,
        "direct": context.direct,
        "trial": view.trial.map(|trial| json!({
            "port": trial.port,
            "mine": trial.mine,
            "seconds_left": trial.seconds_left,
        })),
    })
}

/// La confirmation se fait sur la page servie par le nouveau port : c’est elle qui prouve qu’il
/// répond.
fn try_port(context: &Context, user: &str, requested: u16) -> Result<Reply, ErrorBox> {
    if !context.direct {
        return Ok(refused(
            StatusCode::CONFLICT,
            "Accédez directement à cette instance pour modifier le port HTTPS.",
        ));
    }
    Ok(match context.site.console_port.try_port(&context.site, user, requested)? {
        Ok(()) => json_reply(StatusCode::ACCEPTED, port(context, user))?,
        Err((StatusCode::UNPROCESSABLE_ENTITY, message)) => invalid("port", message),
        Err((status, message)) => refused(status, message),
    })
}

fn reset_inventory(path: &Path, confirm: &str) -> Result<Reply, ErrorBox> {
    if confirm != WORD {
        return Ok(invalid("confirm", "Saisissez REINITIALISER pour confirmer."));
    }
    match pages::reset(path, false, true)? {
        Ok(pages::Reset::Inventory(job)) => accepted(vec![job]),
        Ok(pages::Reset::Factory(reply)) => Ok(reply),
        Err(reason) => Ok(refused(StatusCode::CONFLICT, reason)),
    }
}
