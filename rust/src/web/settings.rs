// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    admin, ansible_settings, onboarding, plain,
    setup::redirect,
    ui::{page, ConsoleSection},
    updates, ErrorBox, Reply,
};
use crate::{connect, setting, worker::{bootstrap, factory_reset as reset_job}};
use hyper::{body::Bytes, Response, StatusCode};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{collections::HashMap, net::Ipv4Addr, path::Path};

pub(super) const NETWORK: &str = "/settings/network";
pub(super) const IPXE: &str = "/settings/ipxe";
const CONFIGURATION_TASKS: &str = "/settings/configuration/tasks";
const IPXE_TASKS: &str = "/settings/ipxe/tasks";
const CONFIGURATION_JOB_IDS: &str = "appliance_last_job_ids";
const IPXE_JOB_IDS: &str = "ipxe_job_ids";
const APPLY_NETWORK: &[(&str, &str)] = &[
    ("bootstrap:build_grub", "Préparation du chargeur UEFI"),
    (
        "bootstrap:render_templates",
        "Préparation des menus et scripts PXE",
    ),
    (
        "bootstrap:restart_dnsmasq",
        "Application de la configuration réseau PXE",
    ),
];

#[derive(Clone, Copy)]
pub(super) enum Route {
    General,
    ConfigurationTasks,
    Network,
    Updates,
    UpdateStatus,
    Ansible,
    VaultUnlock,
    Dns,
    Ipxe,
    IpxeTasks,
    RebuildGrub,
    RegenerateMok,
    Apply,
    ResetDevices,
    FactoryReset,
}

impl Route {
    pub(super) fn for_path(path: &str) -> Option<Self> {
        Some(match path {
            "/settings" => Self::General,
            CONFIGURATION_TASKS => Self::ConfigurationTasks,
            NETWORK => Self::Network,
            updates::ROUTE => Self::Updates,
            updates::STATUS => Self::UpdateStatus,
            ansible_settings::ROUTE => Self::Ansible,
            ansible_settings::VAULT => Self::VaultUnlock,
            "/settings/default-dns" => Self::Dns,
            IPXE => Self::Ipxe,
            IPXE_TASKS => Self::IpxeTasks,
            "/settings/rebuild-grub" => Self::RebuildGrub,
            "/settings/regenerate-mok" => Self::RegenerateMok,
            "/settings/apply-config" => Self::Apply,
            "/settings/reset" => Self::ResetDevices,
            "/settings/factory-reset" => Self::FactoryReset,
            _ => return None,
        })
    }

    pub(super) fn form_limit(self) -> usize {
        match self {
            Self::Ansible => 16384,
            Self::VaultUnlock => 4096,
            Self::Network => 8192,
            _ => 2048,
        }
    }

    pub(super) fn serve(
        self,
        db: &Connection,
        db_path: &Path,
        form: Option<Bytes>,
        wants_json: bool,
        account: &super::access::Account,
    ) -> Result<Reply, ErrorBox> {
        if matches!(self, Self::Updates | Self::UpdateStatus) {
            return updates::serve(
                matches!(self, Self::UpdateStatus),
                db,
                db_path,
                form,
                wants_json,
            );
        }
        if matches!(self, Self::Ansible | Self::VaultUnlock) {
            return ansible_settings::serve(db, db_path, matches!(self, Self::VaultUnlock), form);
        }
        let can_logs = account.allows(super::access::Permission::Logs);
        let task_feed = match self {
            Self::ConfigurationTasks => Some((CONFIGURATION_JOB_IDS, CONFIGURATION_TASKS)),
            Self::IpxeTasks => Some((IPXE_JOB_IDS, IPXE_TASKS)),
            _ => None,
        };
        if let Some((tracking, url)) = task_feed {
            if form.is_some() {
                return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed\n"));
            }
            let mut html = String::new();
            add_jobs(&mut html, db, tracking, url, can_logs)?;
            return Ok(Response::builder()
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .body(super::bytes(html))?);
        }
        let Some(form) = form else {
            return match self {
                Self::General => self.general(db, can_logs, account.admin),
                Self::Network => self.network(db, None),
                Self::Ipxe => self.ipxe(db, can_logs),
                _ => Ok(plain(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "Method not allowed\n",
                )),
            };
        };
        let input: Vec<_> = form_urlencoded::parse(&form).collect();
        if matches!(self, Self::ResetDevices | Self::FactoryReset) {
            let factory = matches!(self, Self::FactoryReset);
            let expected = if factory { "REINITIALISER" } else { "RESET" };
            if !matches!(input.as_slice(), [(name, value)] if name == "confirm" && value == expected)
            {
                return Ok(invalid());
            }
            return reset(db_path, factory);
        }
        let mut database = connect(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target = match self {
            Self::Updates | Self::UpdateStatus => unreachable!("handled above"),
            Self::Ansible | Self::VaultUnlock => unreachable!("handled above"),
            Self::ConfigurationTasks | Self::IpxeTasks => unreachable!("handled above"),
            Self::ResetDevices | Self::FactoryReset => unreachable!("handled above"),
            Self::General => {
                let [(key, value)] = input.as_slice() else {
                    return Ok(invalid());
                };
                if key != "discovery_boot_proto" || !matches!(value.as_ref(), "http" | "tftp") {
                    return Ok(invalid());
                }
                super::onboarding::store(&tx, key, value)?;
                "/settings"
            }
            Self::Network => {
                let rejected = || {
                    self.network(
                        &tx,
                        Some((StatusCode::UNPROCESSABLE_ENTITY, "Sélectionnez une IPv4 par interface et des sous-réseaux distincts. Le sous-réseau DHCP personnalisé est réservé à une seule interface.")),
                    )
                };
                let mut fields = HashMap::new();
                for (key, value) in input {
                    if !matches!(
                        key.as_ref(),
                        "role"
                            | "network_address"
                            | "pxe_interface"
                            | "pxe_ip"
                            | "pxe_subnet"
                            | "dhcp_proxy_cidr"
                    ) && !onboarding::network_address_field(&key)
                    {
                        return rejected();
                    }
                    if fields
                        .insert(key.into_owned(), value.into_owned())
                        .is_some()
                    {
                        return rejected();
                    }
                }
                let Some(plan) = onboarding::Network::parse(&fields) else {
                    return rejected();
                };
                if tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running'))",
                    [bootstrap::APPLY_NETWORK], |row| row.get::<_, bool>(0),
                )? {
                    return self.network(&tx, Some((StatusCode::CONFLICT, "Une application du réseau est déjà en cours. Réessayez quand elle est terminée.")));
                }
                plan.save(&tx)?;
                enqueue(
                    &tx,
                    &[(bootstrap::APPLY_NETWORK, "Application des réglages réseau enregistrés")],
                    CONFIGURATION_JOB_IDS,
                )?;
                NETWORK
            }
            Self::Dns => {
                let mut addresses = Vec::new();
                for (name, value) in input {
                    if !matches!(name.as_ref(), "default_dns" | "default_dns[]") {
                        return Ok(invalid());
                    }
                    let value = value.trim();
                    if value.is_empty() {
                        continue;
                    }
                    let Ok(address) = value.parse::<Ipv4Addr>() else {
                        return Ok(invalid());
                    };
                    if !addresses.contains(&address) {
                        addresses.push(address);
                    }
                }
                super::onboarding::store(&tx, "default_dns", &serde_json::to_string(&addresses)?)?;
                "/settings"
            }
            Self::Ipxe => {
                let value = match input.as_slice() {
                    [] => "off",
                    [(field, value)]
                        if field == "ipxe_enabled" && matches!(value.as_ref(), "on" | "1") =>
                    {
                        "on"
                    }
                    _ => return Ok(invalid()),
                };
                super::onboarding::store(&tx, "ipxe_enabled", value)?;
                enqueue(
                    &tx,
                    &[("bootstrap:render_templates", "Préparation des menus iPXE")],
                    IPXE_JOB_IDS,
                )?;
                "/settings/ipxe"
            }
            Self::RebuildGrub | Self::RegenerateMok | Self::Apply => {
                let jobs: &[(&str, &str)] = match self {
                    Self::RebuildGrub if input.is_empty() => {
                        &[("bootstrap:rebuild_grub", "Reconstruction du chargeur UEFI")]
                    }
                    Self::RegenerateMok if matches!(input.as_slice(),[(field,value)] if field == "confirm" && value == "yes") => {
                        &[
                            ("bootstrap:regen_mok", "Régénération de la clé Secure Boot"),
                            (
                                "bootstrap:rebuild_grub",
                                "Reconstruction du chargeur UEFI avec la nouvelle clé",
                            ),
                        ]
                    }
                    Self::Apply if input.is_empty() => APPLY_NETWORK,
                    _ => return Ok(invalid()),
                };
                enqueue(&tx, jobs, CONFIGURATION_JOB_IDS)?;
                "/settings"
            }
        };
        tx.commit()?;
        Ok(redirect(StatusCode::SEE_OTHER, target))
    }

    fn network(
        self,
        db: &Connection,
        error: Option<(StatusCode, &str)>,
    ) -> Result<Reply, ErrorBox> {
        let mut html = String::from(
            r#"<nav class="page-links"><a href="/settings">Paramètres PXE</a></nav>"#,
        );
        if let Some((_, message)) = error {
            html.push_str(r#"<p class="network-form-error" role="alert">"#);
            admin::escape(&mut html, message);
            html.push_str("</p>");
        }
        super::jobs::network_feedback(db, &mut html)?;
        html.push_str(r#"<section class="panel panel--form">"#);
        html.push_str(&onboarding::network_form(
            Some(&onboarding::Network::current(db)?),
            NETWORK,
            "Enregistrer et appliquer",
        ));
        html.push_str("</section>");
        let mut response = page(ConsoleSection::Network, "Réseau PXE", &html);
        if let Some((code, _)) = error {
            *response.status_mut() = code;
        }
        Ok(response)
    }

    fn general(self, db: &Connection, can_logs: bool, can_maintain: bool) -> Result<Reply, ErrorBox> {
        let mut html = String::from(
            r#"<div class="panel-grid">
<div class="panel-stack">
<section class="panel"><h2>Découverte réseau</h2>
<form class="form-stack" method="post" action="/settings">
<div class="field"><label for="discovery-protocol">Protocole</label>
<select id="discovery-protocol" name="discovery_boot_proto">"#,
        );
        let protocol = setting(db, "discovery_boot_proto")?;
        if protocol == "tftp" {
            html.push_str(
                r#"<option value="http">HTTP</option><option value="tftp" selected>TFTP</option>"#,
            );
        } else {
            html.push_str(
                r#"<option value="http" selected>HTTP</option><option value="tftp">TFTP</option>"#,
            );
        }
        html.push_str(
            r#"</select></div><div class="form-actions"><button>Enregistrer le protocole</button></div></form></section>
<section class="panel"><h2>DNS par défaut</h2><form class="form-stack" method="post" action="/settings/default-dns">"#,
        );
        let mut addresses =
            serde_json::from_str::<Vec<String>>(&setting(db, "default_dns")?).unwrap_or_default();
        addresses.resize(addresses.len().max(2) + 1, String::new());
        for (index, address) in addresses.into_iter().enumerate() {
            let number = index + 1;
            html.push_str(&format!(
                r#"<div class="field"><label for="dns-{number}">Serveur DNS IPv4 {number}</label><input id="dns-{number}" name="default_dns[]" value=""#
            ));
            admin::escape(&mut html, &address);
            html.push_str(r#""></div>"#);
        }
        html.push_str(r#"<div class="form-actions"><button>Enregistrer les DNS</button></div></form></section></div>
<div class="panel-stack">
<section class="panel pxe-maintenance"><h2>Configuration PXE</h2>"#);
        if can_maintain {
            html.push_str(r#"<div class="pxe-maintenance-actions">
<form method="post" action="/settings/apply-config"><button>Appliquer la configuration</button></form>
<form method="post" action="/settings/rebuild-grub"><button class="button--quiet">Reconstruire GRUB</button></form>
</div>
<details class="pxe-key-maintenance"><summary>Renouveler la clé Secure Boot</summary>
<form class="form-stack" method="post" action="/settings/regenerate-mok"><p>Les clients qui utilisent la clé Secure Boot actuelle devront enrôler la nouvelle clé.</p>
<label class="check-label"><input type="checkbox" name="confirm" value="yes" required> Confirmer le changement de clé</label>
<div class="form-actions"><button class="button--danger">Renouveler la clé</button></div></form></details>"#);
        }
        add_jobs(&mut html, db, CONFIGURATION_JOB_IDS, CONFIGURATION_TASKS, can_logs)?;
        html.push_str(r#"</section></div></div><section class="settings-reset"><h2>Réinitialisation</h2>
<details><summary>Réinitialiser le parc</summary>
<form class="form-stack" method="post" action="/settings/reset"><p>Les fiches d’appareils et leurs historiques seront supprimés. La configuration de l’appliance et les modèles sont conservés.</p>
<div class="field"><label for="reset-devices">Saisissez RESET</label><input id="reset-devices" name="confirm" required autocomplete="off"></div>
<div class="form-actions"><button class="button--danger">Réinitialiser le parc</button></div></form></details>
<details><summary>Réinitialiser l’appliance</summary>
<form class="form-stack" method="post" action="/settings/factory-reset">
<p>Les comptes, paramètres, modèles, inventaires, images de démarrage et clés MOK de cette instance seront supprimés. Le PXE sera désactivé. Accédez ensuite à la console locale avec le code de configuration pour recréer le compte.</p>
<div class="field"><label for="factory-reset">Saisissez REINITIALISER</label><input id="factory-reset" name="confirm" required autocomplete="off"></div>
<div class="form-actions"><button class="button--danger">Réinitialiser l’appliance</button></div></form></details></section>"#);
        Ok(page(ConsoleSection::Settings, "Paramètres PXE", &html))
    }

    fn ipxe(self, db: &Connection, can_logs: bool) -> Result<Reply, ErrorBox> {
        let checked = if setting(db, "ipxe_enabled")? == "on" {
            " checked"
        } else {
            ""
        };
        let mut html = format!(
            r#"<nav class="page-links"><a href="/settings">Paramètres PXE</a></nav>
<section class="panel panel--form"><form class="form-stack" method="post" action="/settings/ipxe">
<label class="check-label"><input type="checkbox" name="ipxe_enabled"{checked}> Afficher l’entrée iPXE dans les menus de démarrage</label>
<div class="form-actions"><button type="submit">Enregistrer</button></div></form></section>"#
        );
        add_jobs(&mut html, db, IPXE_JOB_IDS, IPXE_TASKS, can_logs)?;
        Ok(page(ConsoleSection::Ipxe, "Démarrage iPXE", &html))
    }
}

fn reset(path: &Path, factory: bool) -> Result<Reply, ErrorBox> {
    let _menus = match crate::menu_store::Menus::lock_configured() {
        Ok(menus) => menus,
        Err(error) => {
            eprintln!("Rust PXE menu lock: {error}");
            return Ok(plain(
                StatusCode::CONFLICT,
                "Menus PXE indisponibles. Réessayez la réinitialisation.\n",
            ));
        }
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if factory {
        return factory_reset(tx);
    }
    tx.execute("DELETE FROM machines", [])?;
    tx.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES
         ('bootstrap:cleanup_per_mac_files','pending','Nettoyage des menus PXE après réinitialisation du parc')",
        [],
    )?;
    let job = tx.last_insert_rowid();
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{job}")))
}

fn factory_reset(tx: rusqlite::Transaction<'_>) -> Result<Reply, ErrorBox> {
    if reset_job::pending(&tx)? {
        return Ok(plain(
            StatusCode::CONFLICT,
            "Réinitialisation déjà demandée\n",
        ));
    }
    // Keep the sequence numbers so that callbacks and retained job processes
    // cannot accidentally refer to a new record after setup.
    tx.execute_batch(
        "DELETE FROM boot_sessions;
         DELETE FROM disk_smart_snapshots;
         DELETE FROM disk_tests;
         DELETE FROM machine_events;
         DELETE FROM discoveries;
         DELETE FROM installations;
         DELETE FROM wipes;
         DELETE FROM actions;
         DELETE FROM task_phases;
         DELETE FROM machines;
         DELETE FROM presets;
         DELETE FROM os_images;
         DELETE FROM catalog_entries;
         DELETE FROM users;
         DELETE FROM access_events;
         DELETE FROM settings;
         DELETE FROM init_jobs;
         INSERT INTO settings(key,value) VALUES ('db_init_done','1'), ('admin_created','0'),
           ('wizard_completed','0'), ('pxe_enabled','off'), ('dhcp_proxy_enabled','off');",
    )?;
    tx.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES
         (?1,'pending','Réinitialisation des artefacts PXE')",
        [reset_job::JOB],
    )?;
    tx.commit()?;
    Ok(super::sessions::cookie("", "/init"))
}

fn invalid() -> Reply {
    plain(
        StatusCode::UNPROCESSABLE_ENTITY,
        "Valeurs de configuration invalides\n",
    )
}

fn enqueue(db: &Connection, jobs: &[(&str, &str)], tracking: &str) -> Result<(), ErrorBox> {
    let mut ids = Vec::new();
    super::onboarding::store(db, "appliance_request_revision", &crate::random_token()?)?;
    for (kind, label) in jobs {
        db.execute(
            "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
            params![kind, label],
        )?;
        ids.push(db.last_insert_rowid());
    }
    super::onboarding::store(db, tracking, &serde_json::to_string(&ids)?)?;
    Ok(())
}

fn add_jobs(
    html: &mut String, db: &Connection, tracking: &str, url: &str, can_logs: bool,
) -> Result<(), ErrorBox> {
    let jobs = serde_json::from_str::<Vec<i64>>(&setting(db, tracking)?).unwrap_or_default();
    super::jobs::task_links(html, db, &jobs, url, can_logs)
}
