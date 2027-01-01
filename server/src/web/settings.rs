// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    access::{self, Account},
    admin, ansible_settings,
    devices::{Draft, Refusal},
    onboarding, plain, sessions,
    setup::redirect,
    ui::{copy_word, page, ConsoleSection},
    updates, ErrorBox, Reply,
};
use crate::{connect, setting, worker::{bootstrap, factory_reset as reset_job}};
use hyper::{body::Bytes, Response, StatusCode};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{collections::HashMap, net::Ipv4Addr, path::Path};

mod iso_share;
#[cfg(test)]
mod refusal_tests;

pub(super) const NETWORK: &str = "/settings/network";
pub(super) const IPXE: &str = "/settings/ipxe";
const ISO_SHARE: &str = "/settings/iso-share";
const CONFIGURATION_TASKS: &str = "/settings/configuration/tasks";
const IPXE_TASKS: &str = "/settings/ipxe/tasks";
pub(super) const CONFIGURATION_JOB_IDS: &str = "appliance_last_job_ids";
pub(super) const IPXE_JOB_IDS: &str = "ipxe_job_ids";
pub(super) const REBUILD_GRUB: &[(&str, &str)] = &[("bootstrap:rebuild_grub", "Reconstruction du chargeur UEFI")];
pub(super) const RENEW_KEY: &[(&str, &str)] = &[
    ("bootstrap:regen_mok", "Régénération de la clé Secure Boot"),
    ("bootstrap:rebuild_grub", "Reconstruction du chargeur UEFI avec la nouvelle clé"),
];
pub(super) const RENDER_MENUS: &[(&str, &str)] = &[("bootstrap:render_templates", "Préparation des menus iPXE")];
pub(super) const APPLY_NETWORK: &[(&str, &str)] = &[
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
    IsoShare,
    IsoShareImages,
    IsoShareRemove,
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
            ISO_SHARE => Self::IsoShare,
            "/settings/iso-share/images" => Self::IsoShareImages,
            "/settings/iso-share/images/remove" => Self::IsoShareRemove,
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
            Self::IsoShareImages => 16384,
            _ => 2048,
        }
    }

    pub(super) fn serve(
        self,
        db: &Connection,
        db_path: &Path,
        form: Option<Bytes>,
        wants_json: bool,
        account: &Account,
        query: &str,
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
        if matches!(self, Self::IsoShare) {
            return iso_share::serve(db, db_path, form);
        }
        if matches!(self, Self::IsoShareImages | Self::IsoShareRemove) {
            return iso_share::images(db, db_path, matches!(self, Self::IsoShareRemove), form);
        }
        let can_logs = account.allows(super::access::Permission::Logs);
        let task_feed = match self {
            Self::ConfigurationTasks => Some((CONFIGURATION_JOB_IDS, CONFIGURATION_TASKS)),
            Self::IpxeTasks => Some((IPXE_JOB_IDS, IPXE_TASKS)),
            _ => None,
        };
        if let Some((tracking, url)) = task_feed {
            if form.is_some() {
                return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "Méthode non autorisée\n"));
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
                Self::General => {
                    let saved = form_urlencoded::parse(query.as_bytes())
                        .any(|(key, value)| key == "session" && value == "updated");
                    self.general(
                        db, can_logs, account, saved.then_some((StatusCode::OK, "Délai enregistré.")),
                        &Draft::default(), None,
                    )
                }
                Self::Network => self.network(db, None),
                Self::Ipxe => self.ipxe(db, can_logs),
                _ => Ok(plain(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "Méthode non autorisée\n",
                )),
            };
        };
        let input: Vec<_> = form_urlencoded::parse(&form).collect();
        if matches!(self, Self::ResetDevices | Self::FactoryReset) {
            let factory = matches!(self, Self::FactoryReset);
            if !matches!(input.as_slice(), [(name, value)] if name == "confirm" && value == "REINITIALISER")
            {
                return Ok(invalid());
            }
            return match reset(db_path, factory, wants_json)? {
                Ok(Reset::Inventory(job)) => Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{job}"))),
                Ok(Reset::Factory(reply)) => Ok(reply),
                // The reset dialog shows this text in place.
                Err(reason) if wants_json => Ok(plain(StatusCode::CONFLICT, reason)),
                Err(reason) => Self::General.general(
                    db, can_logs, account, None, &Draft::new(b"", Refusal::conflict("", reason)), None,
                ),
            };
        }
        let mut database = connect(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target = match self {
            Self::Updates | Self::UpdateStatus => unreachable!("handled above"),
            Self::Ansible | Self::VaultUnlock => unreachable!("handled above"),
            Self::ConfigurationTasks | Self::IpxeTasks | Self::IsoShare | Self::IsoShareImages
            | Self::IsoShareRemove => unreachable!("handled above"),
            Self::ResetDevices | Self::FactoryReset => unreachable!("handled above"),
            Self::General => {
                let [(key, value)] = input.as_slice() else {
                    return Ok(invalid());
                };
                match key.as_ref() {
                    "discovery_boot_proto" if matches!(value.as_ref(), "http" | "tftp") => {
                        super::onboarding::store(&tx, key, value)?;
                        "/settings"
                    }
                    crate::discovery::WAIT_KEY => {
                        if !account.admin {
                            return Ok(access::denied());
                        }
                        if !matches!(value.as_ref(), "60" | "720" | "1440") {
                            return Ok(invalid());
                        }
                        super::onboarding::store(&tx, key, value)?;
                        "/settings"
                    }
                    sessions::IDLE_KEY => {
                        if !account.admin || account.is_external() {
                            return Ok(access::denied());
                        }
                        let Some(minutes) = sessions::parse_idle_minutes(value) else {
                            return self.general(
                                &tx,
                                can_logs,
                                account,
                                Some((
                                    StatusCode::UNPROCESSABLE_ENTITY,
                                    "Choisissez un nombre entier de minutes compris entre 1 et 480.",
                                )),
                                &Draft::default(),
                                None,
                            );
                        };
                        super::onboarding::store(&tx, key, &minutes.to_string())?;
                        "/settings?session=updated#console-sessions"
                    }
                    _ => return Ok(invalid()),
                }
            }
            Self::Network => {
                let rejected =
                    |message| self.network(&tx, Some((StatusCode::UNPROCESSABLE_ENTITY, message)));
                let mut fields = HashMap::new();
                for (key, value) in input {
                    if !matches!(
                        key.as_ref(),
                        "role"
                            | "network_address"
                            | "pxe_interface"
                            | "pxe_ip"
                            | "custom_client_subnet"
                            | "pxe_subnet"
                            | "dhcp_proxy_cidr"
                    ) && !onboarding::network_address_field(&key)
                        && !onboarding::dhcp_server_field(&key)
                    {
                        return rejected(
                            "Le formulaire réseau a changé. Rechargez la page puis réessayez.",
                        );
                    }
                    if fields
                        .insert(key.into_owned(), value.into_owned())
                        .is_some()
                    {
                        return rejected(
                            "Le formulaire réseau a changé. Rechargez la page puis réessayez.",
                        );
                    }
                }
                let plan = match onboarding::Network::parse(&fields, onboarding::NetworkForm::Settings) {
                    Ok(plan) => plan,
                    Err((field, message)) => return self.network_attempt(
                        &tx,
                        Some((StatusCode::UNPROCESSABLE_ENTITY, message)),
                        Some((&fields, field)),
                    ),
                };
                if let Err((status, message)) = apply_network(&tx, &plan)? {
                    return self.network(&tx, Some((status, message)));
                }
                NETWORK
            }
            Self::Dns => {
                if input.iter().any(|(name, _)| !matches!(name.as_ref(), "default_dns" | "default_dns[]")) {
                    return Ok(invalid());
                }
                let addresses = match dns_addresses(input.iter().map(|(_, value)| value.as_ref())) {
                    Ok(addresses) => addresses,
                    Err(refused) => {
                        let entries = DnsEntries {
                            values: input.iter().map(|(_, value)| value.to_string()).collect(),
                            refused,
                        };
                        let refusal = Refusal::invalid(DNS_FIELD, DNS_PROBLEM);
                        return Self::General.general(
                            &tx, can_logs, account, None, &Draft::new(b"", refusal), Some(&entries),
                        );
                    }
                };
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
                enqueue(&tx, RENDER_MENUS, IPXE_JOB_IDS)?;
                "/settings/ipxe"
            }
            Self::RebuildGrub | Self::RegenerateMok | Self::Apply => {
                let jobs: &[(&str, &str)] = match self {
                    Self::RebuildGrub if input.is_empty() => REBUILD_GRUB,
                    Self::RegenerateMok if matches!(input.as_slice(),[(field,value)] if field == "confirm" && value == "yes") => RENEW_KEY,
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
        self.network_attempt(db, error, None)
    }

    fn network_attempt(
        self,
        db: &Connection,
        error: Option<(StatusCode, &str)>,
        attempted: Option<(&HashMap<String, String>, &str)>,
    ) -> Result<Reply, ErrorBox> {
        let mut html = format!(
            r#"<nav class="page-links" aria-label="Retour"><a class="back-link" href="/settings">{}Retour aux paramètres PXE</a></nav>"#,
            super::ui::icon(super::ui::ARROW_LEFT),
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
            attempted,
        ));
        html.push_str("</section>");
        let mut response = page(ConsoleSection::Network, "Réseau PXE", &html);
        if let Some((code, _)) = error {
            *response.status_mut() = code;
        }
        Ok(response)
    }

    fn general(
        self,
        db: &Connection,
        can_logs: bool,
        account: &Account,
        session_feedback: Option<(StatusCode, &str)>,
        draft: &Draft,
        dns: Option<&DnsEntries>,
    ) -> Result<Reply, ErrorBox> {
        let mut html = String::new();
        draft.unsaved_notice(&mut html);
        html.push_str(
            r#"<div class="panel-grid">
<div class="panel-stack">
<section class="panel"><h2>Découverte réseau</h2>
<form class="form-stack" method="post" action="/settings">
<div class="field"><label for="discovery-protocol">Protocole de transfert de l’image de découverte</label>
<select id="discovery-protocol" name="discovery_boot_proto" aria-describedby="discovery-protocol-help">"#,
        );
        let protocol = setting(db, "discovery_boot_proto")?;
        if protocol == "tftp" {
            html.push_str(
                r#"<option value="http">HTTP (recommandé)</option><option value="tftp" selected>TFTP (compatibilité)</option>"#,
            );
        } else {
            html.push_str(
                r#"<option value="http" selected>HTTP (recommandé)</option><option value="tftp">TFTP (compatibilité)</option>"#,
            );
        }
        html.push_str(
            r#"</select><small id="discovery-protocol-help">Gardez HTTP pour charger rapidement l’image de découverte. Si le menu PXE s’affiche mais que l’image ne se charge pas, essayez TFTP, notamment sur un appareil ancien ou une VM. Les autres opérations suivent le mode choisi dans l’inventaire.</small></div>
<div class="form-actions"><button>Enregistrer le protocole</button></div></form>"#,
        );
        if account.admin {
            html.push_str(r#"<form class="form-stack" method="post" action="/settings">
<div class="field"><label for="discovery-wait">Attente avant arrêt automatique après découverte</label>
<select id="discovery-wait" name="discovery_wait_minutes" aria-describedby="discovery-wait-help">"#);
            let minutes = crate::discovery::wait_minutes(db)?;
            for (value, label) in [(60, "60 minutes"), (720, "12 heures"), (1440, "24 heures")] {
                let selected = if minutes == value { " selected" } else { "" };
                html.push_str(&format!(
                    r#"<option value="{value}"{selected}>{label}</option>"#
                ));
            }
            html.push_str(r#"</select><small id="discovery-wait-help">Le délai s’applique aux nouvelles périodes d’attente.</small></div>
<div class="form-actions"><button>Enregistrer le délai</button></div></form>"#);
        }
        html.push_str(r#"</section>
<section class="panel"><h2>DNS par défaut</h2><form class="form-stack" method="post" action="/settings/default-dns">"#,
        );
        let mut addresses =
            serde_json::from_str::<Vec<String>>(&setting(db, "default_dns")?).unwrap_or_default();
        if let Some(entries) = dns {
            addresses.clone_from(&entries.values);
        }
        addresses.resize(addresses.len().max(2) + 1, String::new());
        for (index, address) in addresses.into_iter().enumerate() {
            let number = index + 1;
            let refused = dns.is_some_and(|entries| entries.refused == index);
            html.push_str(&format!(
                r#"<div class="field"><label for="dns-{number}">Serveur DNS IPv4 {number}</label><input id="dns-{number}" name="default_dns[]"{} value=""#,
                if refused { draft.attributes(DNS_FIELD, "") } else { String::new() }
            ));
            admin::escape(&mut html, &address);
            html.push_str(r#"">"#);
            if refused {
                draft.problem(&mut html, DNS_FIELD);
            }
            html.push_str("</div>");
        }
        html.push_str(r#"<div class="form-actions"><button>Enregistrer les DNS</button></div></form></section></div>
<div class="panel-stack">
<section class="panel pxe-maintenance"><h2>Configuration PXE</h2>"#);
        if account.admin {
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
        html.push_str("</section></div></div>");
        if account.admin && !account.is_external() {
            html.push_str(r#"<section class="panel panel--form console-session-settings" id="console-sessions" aria-labelledby="console-sessions-title">
<h2 id="console-sessions-title">Sessions de la console</h2>"#);
            if let Some((status, message)) = session_feedback {
                html.push_str(if status == StatusCode::OK {
                    r#"<p class="profile-feedback" role="status">"#
                } else {
                    r#"<p class="profile-feedback profile-feedback--error" role="alert">"#
                });
                admin::escape(&mut html, message);
                html.push_str("</p>");
            }
            let value = sessions::idle_minutes(db)?;
            let max = sessions::MAX_MINUTES;
            let field = sessions::IDLE_KEY;
            html.push_str(&format!(r#"<form class="form-stack" method="post" action="/settings#console-sessions">
<div class="field"><label for="session-idle-minutes">Délai d’inactivité (minutes)</label>
<input id="session-idle-minutes" name="{field}" type="number" inputmode="numeric" min="1" max="{max}" value="{value}" aria-describedby="session-idle-help" required>
<small id="session-idle-help">De 1 à {max} minutes. Le délai s’applique aux comptes locaux à leur prochaine connexion. Une session dure au plus 8 heures.</small></div>
<div class="form-actions"><button>Enregistrer le délai</button></div></form></section>"#));
        }
        if account.admin {
            html.push_str(&RESET_CONTROLS.replace("{mot}", &copy_word("REINITIALISER")));
        }
        let mut reply = page(ConsoleSection::Settings, "Paramètres PXE", &html);
        *reply.status_mut() = session_feedback.map_or(draft.status(), |(status, _)| status);
        Ok(reply)
    }

    fn ipxe(self, db: &Connection, can_logs: bool) -> Result<Reply, ErrorBox> {
        let checked = if setting(db, "ipxe_enabled")? == "on" {
            " checked"
        } else {
            ""
        };
        let mut html = format!(
            r#"<nav class="page-links" aria-label="Retour"><a class="back-link" href="/settings">{}Retour aux paramètres PXE</a></nav>
<section class="panel panel--form ipxe-settings"><div class="form-stack">
<div><h2>Quand utiliser iPXE ?</h2>
<p>Activez cette option si votre procédure de déploiement utilise iPXE pour charger un script ou un menu de démarrage par HTTP. Une entrée iPXE apparaîtra dans le menu PXE. Pour le parcours habituel de découverte ou d’installation, laissez la case décochée.</p></div>
<details><summary>Compatibilité avec Secure Boot</summary>
<p>Sur un client UEFI protégé par Secure Boot, le chargeur iPXE doit être reconnu par le client. Si l’entrée iPXE est refusée, revenez au menu PXE habituel.</p></details>
<form class="form-stack" method="post" action="/settings/ipxe">
<label class="check-label"><input type="checkbox" name="ipxe_enabled"{checked} aria-describedby="ipxe-help"> Ajouter l’entrée iPXE au menu de démarrage</label>
<p class="muted" id="ipxe-help">TWT Deploy régénère les menus après l’enregistrement. L’entrée est proposée au prochain démarrage réseau.</p>
<div class="form-actions"><button type="submit">Enregistrer</button></div></form></div></section>"#,
            super::ui::icon(super::ui::ARROW_LEFT),
        );
        add_jobs(&mut html, db, IPXE_JOB_IDS, IPXE_TASKS, can_logs)?;
        Ok(page(ConsoleSection::Ipxe, "Démarrage iPXE", &html))
    }
}

const RESET_CONTROLS: &str = r##"
<section class="panel settings-reset" id="zone-danger" aria-labelledby="zone-danger-title">
<header class="settings-reset-header"><h2 id="zone-danger-title">Zone de danger</h2>
<p>Ces opérations effacent définitivement des données de TWT Deploy.</p></header>
<ul class="settings-reset-list" role="list">
<li><div><h3>Inventaire</h3><p>Supprime les fiches, leur historique et les menus PXE propres à chaque appareil. Les comptes, réglages et modèles sont conservés.</p></div>
<a class="button button--danger" href="#reset-inventory-dialog" aria-haspopup="dialog" data-form-open>Effacer l’inventaire</a></li>
<li><div><h3>Instance TWT Deploy</h3><p>Efface la configuration, les comptes et les données de l’instance, puis relance l’assistant de configuration.</p></div>
<a class="button button--danger" href="#factory-reset-dialog" aria-haspopup="dialog" data-form-open>Réinitialiser TWT Deploy</a></li>
</ul></section>

<dialog class="account-dialog" id="reset-inventory-dialog" aria-labelledby="reset-inventory-title">
<form method="post" action="/settings/reset">
<header class="account-dialog-header"><h2 id="reset-inventory-title" tabindex="-1" autofocus>Effacer l’inventaire</h2></header>
<div class="account-dialog-body form-stack">
<p>Les fiches et l’historique des découvertes, des installations et des opérations seront supprimés. TWT Deploy demandera ensuite le nettoyage des menus propres à chaque appareil.</p>
<div class="field"><label for="reset-devices">Saisissez {mot} pour confirmer</label>
<input id="reset-devices" name="confirm" pattern="REINITIALISER" required autocomplete="off" spellcheck="false"></div></div>
<footer class="account-dialog-actions"><a class="button button--quiet" href="#zone-danger" data-form-close>Annuler</a>
<button class="button--danger" type="submit">Effacer définitivement</button></footer></form></dialog>

<dialog class="account-dialog" id="factory-reset-dialog" aria-labelledby="factory-reset-title">
<form method="post" action="/settings/factory-reset" data-factory-reset>
<header class="account-dialog-header"><h2 id="factory-reset-title" tabindex="-1" autofocus>Réinitialiser TWT Deploy</h2></header>
<div class="account-dialog-body form-stack">
<div class="form-stack" data-reset-confirmation>
<p>Cette opération supprime l’inventaire, les comptes et leurs jetons, les paramètres, les modèles, le catalogue local et les fichiers de démarrage. Les clés d’enrôlement Secure Boot (MOK) gérées par cette instance seront aussi supprimées.</p>
<p>Le démarrage PXE sera désactivé. Munissez-vous du code de configuration pour recréer un compte dans l’assistant.</p>
<div class="field"><label for="factory-reset">Saisissez {mot} pour confirmer</label>
<input id="factory-reset" name="confirm" pattern="REINITIALISER" required autocomplete="off" spellcheck="false"></div>
<p class="account-dialog-error" role="alert" tabindex="-1" hidden></p></div>
<div class="reset-progress" data-reset-progress hidden>
<p class="wizard-catalog-loading" role="status"><span aria-hidden="true"></span><strong data-reset-message>Réinitialisation en cours…</strong></p>
<p class="record-meta">L’assistant s’ouvrira automatiquement dès que le serveur sera prêt.</p>
</div></div>
<footer class="account-dialog-actions"><a class="button button--quiet" href="#zone-danger" data-form-close>Annuler</a>
<button class="button--danger" type="submit">Confirmer la réinitialisation</button></footer></form></dialog>
"##;

/// Enregistre le réseau demandé et lance son application, sauf si une autre est en cours.
pub(super) fn apply_network(
    db: &Connection,
    plan: &onboarding::Network,
) -> Result<Result<Vec<i64>, (StatusCode, &'static str)>, ErrorBox> {
    if !plan.reservations_fit(db)? {
        return Ok(Err((StatusCode::UNPROCESSABLE_ENTITY, "La plage ou les paramètres DHCP empiètent sur une réservation ou une adresse fixe connue. Choisissez des adresses libres.")));
    }
    if network_pending(db)? {
        return Ok(Err((StatusCode::CONFLICT, "Une application du réseau est déjà en cours. Réessayez quand elle est terminée.")));
    }
    plan.save(db)?;
    Ok(Ok(enqueue(
        db,
        &[(bootstrap::APPLY_NETWORK, "Application des réglages réseau enregistrés")],
        CONFIGURATION_JOB_IDS,
    )?))
}

pub(super) fn network_pending(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running'))",
        [bootstrap::APPLY_NETWORK],
        |row| row.get(0),
    )
}

pub(super) enum Reset {
    /// La tâche qui retire les menus propres à chaque appareil.
    Inventory(i64),
    Factory(Reply),
}

// A refused reset says why, so that it can be shown in the console or in the dialog.
pub(super) fn reset(path: &Path, factory: bool, wants_json: bool) -> Result<Result<Reset, &'static str>, ErrorBox> {
    let _menus = match crate::menu_store::Menus::lock_configured() {
        Ok(menus) => menus,
        Err(error) => {
            eprintln!("Rust PXE menu lock: {error}");
            return Ok(Err("Les menus PXE sont indisponibles. Rien n’a été effacé : réessayez la réinitialisation dans quelques instants."));
        }
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if factory {
        return Ok(factory_reset(tx, wants_json)?.map(Reset::Factory));
    }
    tx.execute("DELETE FROM machines", [])?;
    tx.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES
         ('bootstrap:cleanup_per_mac_files','pending','Nettoyage des menus PXE après réinitialisation du parc')",
        [],
    )?;
    let job = tx.last_insert_rowid();
    tx.commit()?;
    Ok(Ok(Reset::Inventory(job)))
}

fn factory_reset(tx: rusqlite::Transaction<'_>, wants_json: bool) -> Result<Result<Reply, &'static str>, ErrorBox> {
    if reset_job::pending(&tx)? {
        return Ok(Err("Une réinitialisation est déjà demandée. Attendez qu’elle se termine."));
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
         DELETE FROM remote_hosts;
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
    if !wants_json {
        return Ok(Ok(super::sessions::cookie("", "/init")));
    }
    let mut reply = super::jobs::json_reply(
        StatusCode::ACCEPTED,
        serde_json::json!({ "state": "pending" }),
    )?;
    super::sessions::set_cookie(&mut reply, "");
    Ok(Ok(reply))
}

const DNS_FIELD: &str = "default_dns[]";
pub(super) const DNS_PROBLEM: &str = "Indiquez une adresse IPv4, par exemple 192.0.2.53, ou laissez le champ vide.";

/// Les DNS saisis, sans doublon ; les cases vides sont ignorées. L’erreur donne la position refusée.
pub(super) fn dns_addresses<'a>(values: impl Iterator<Item = &'a str>) -> Result<Vec<Ipv4Addr>, usize> {
    let mut addresses = Vec::new();
    for (index, value) in values.enumerate() {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let address = value.parse::<Ipv4Addr>().map_err(|_| index)?;
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    Ok(addresses)
}

// The DNS servers of a refused form, in the order they were entered.
struct DnsEntries {
    values: Vec<String>,
    refused: usize,
}

// Only a stale or altered page sends such a form: there is no entry to give back.
fn invalid() -> Reply {
    let mut html = String::new();
    Draft::new(b"", Refusal::invalid("", "Le formulaire n’a pas pu être lu. Rouvrez la page puis reprenez votre saisie.")).unsaved_notice(&mut html);
    html.push_str(r#"<div class="form-actions"><a class="button" href="/settings">Retour aux paramètres PXE</a></div>"#);
    let mut reply = page(ConsoleSection::Settings, "Paramètres PXE", &html);
    *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    reply
}

pub(super) fn enqueue(db: &Connection, jobs: &[(&str, &str)], tracking: &str) -> Result<Vec<i64>, ErrorBox> {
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
    Ok(ids)
}

fn add_jobs(
    html: &mut String, db: &Connection, tracking: &str, url: &str, can_logs: bool,
) -> Result<(), ErrorBox> {
    let jobs = serde_json::from_str::<Vec<i64>>(&setting(db, tracking)?).unwrap_or_default();
    super::jobs::task_links(html, db, &jobs, url, can_logs)
}

#[cfg(test)]
mod discovery_wait_settings_tests {
    use super::*;
    use http_body_util::BodyExt;
    #[test]
    fn administrator_saves_window_and_invalid_writes_preserve_it() {
        let path = std::env::temp_dir().join(format!(
            "pxe-wait-settings-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO users(username,password_hash,is_admin) VALUES('admin','unused',1),('viewer','unused',0)").unwrap();
        let admin = access::account(&db, "admin", false).unwrap().unwrap();
        let viewer = access::account(&db, "viewer", false).unwrap().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let page = |account| {
            let reply = Route::General
                .serve(&db, &path, None, false, account, "")
                .unwrap();
            let bytes = rt.block_on(reply.into_body().collect()).unwrap().to_bytes();
            String::from_utf8(bytes.to_vec()).unwrap()
        };
        assert!(page(&admin).contains(r#"value="60" selected"#));
        assert!(!page(&viewer).contains("discovery_wait_minutes"));
        for (account, value, status) in [
            (&admin, "720", 303),
            (&admin, "1440", 303),
            (&admin, "12", 422),
            (&viewer, "60", 403),
        ] {
            let body = Bytes::from(format!("discovery_wait_minutes={value}"));
            assert_eq!(
                Route::General
                    .serve(&db, &path, Some(body), false, account, "")
                    .unwrap()
                    .status(),
                status
            );
        }
        assert!(page(&admin).contains(r#"value="1440" selected"#));
        assert_eq!(crate::discovery::wait_minutes(&db).unwrap(), 1440);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
