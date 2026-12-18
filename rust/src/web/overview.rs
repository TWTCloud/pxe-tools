// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    access::{Account, Permission},
    activity,
    admin::escape,
    ui::{page_with_action, status_badge, ConsoleSection},
    worker_status, ErrorBox, Reply,
};
use crate::{alpine, boot_networks, images, setting};
use rusqlite::{Connection, OptionalExtension};
use std::{fmt::Write, net::Ipv4Addr, path::Path};

pub(super) const ROUTE: &str = "/overview";

pub(super) fn show(
    db: &Connection,
    account: &Account,
    bound: Option<Ipv4Addr>,
    bound_networks: Option<&[boot_networks::Network]>,
    http_root: &Path,
    setup_complete: bool,
) -> Result<Reply, ErrorBox> {
    let address = setting(db, "pxe_ip")?;
    let interface = setting(db, "pxe_interface")?;
    let subnet = setting(db, "pxe_subnet")?;
    let enabled = setting(db, "pxe_enabled")?;
    let proxy = setting(db, "dhcp_proxy_enabled")?;
    let own_dhcp = !setting(db, crate::dhcp_server::KEY)?.is_empty();
    let active = enabled == "on" || (enabled.is_empty() && !address.is_empty());
    let networks = boot_networks::configured(db)?;
    let links: Vec<_> = networks
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|saved| {
            let live = bound_networks
                .unwrap_or_default()
                .iter()
                .find(|item| item.interface == saved.interface && item.subnet == saved.subnet);
            (saved, live)
        })
        .collect();
    let listening = links.iter().filter(|(_, live)| live.is_some()).count();

    let (tone, state, listener) = match (active, networks.is_some(), bound) {
        (true, true, _) if listening != 0 && listening == links.len() => (
            "success",
            "En écoute",
            "Les réseaux configurés sont en écoute.",
        ),
        (true, true, _) if listening != 0 => (
            "warning",
            "Écoute partielle",
            "Vérifiez les réseaux suspendus.",
        ),
        (true, false, Some(ip)) if ip.to_string() == address => {
            ("success", "En écoute", "Adresse PXE en écoute")
        }
        (false, false, Some(_)) | (true, false, Some(_)) => (
            "failed",
            "À vérifier",
            "L’écoute actuelle diffère de la configuration enregistrée",
        ),
        (true, _, _) => (
            "failed",
            "Suspendu",
            "Démarrage PXE suspendu. Vérifiez l’interface et l’adresse PXE.",
        ),
        (false, true, _) if bound_networks.is_some_and(|live| !live.is_empty()) => (
            "failed",
            "À vérifier",
            "L’écoute actuelle diffère de la configuration enregistrée",
        ),
        (false, _, _) => ("neutral", "Désactivé", "Démarrage réseau désactivé"),
    };
    let (role, role_details) = match (active, proxy.as_str()) {
        (false, _) => ("Console seule", "Démarrage par le réseau désactivé."),
        (true, _) if own_dhcp => (
            "PXE avec serveur DHCP",
            "PXE Tools attribue les adresses sur l’interface configurée.",
        ),
        (true, "on") => (
            "PXE avec proxy DHCP",
            "Le DHCP existant attribue les adresses.",
        ),
        (true, _) => (
            "PXE avec DHCP externe",
            "Le DHCP transmet aussi les paramètres de démarrage.",
        ),
    };
    let boot_images = account
        .allows(Permission::ImagesRead)
        .then(|| images::boot_summary(db, http_root))
        .transpose()?;

    let mut html = String::from(r#"<div class="overview">"#);
    let inventory = account.allows(Permission::DevicesRead);
    let device_count: u64 = if inventory {
        db.query_row("SELECT COUNT(*) FROM machines", [], |row| row.get(0))?
    } else {
        0
    };
    if account.admin && setting(db, "wizard_completed")? == "1" {
        if setup_complete {
            html.push_str(
                r#"<p class="overview-setup-success" role="status">Configuration enregistrée.</p>"#,
            );
        }
        let images_ready = boot_images.as_ref().is_some_and(|(count, _)| *count != 0);
        let network_ready = if networks.is_some() {
            active && !links.is_empty() && listening == links.len()
        } else {
            active && bound.is_some_and(|ip| ip.to_string() == address)
        };
        let client_seen: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM discoveries) OR EXISTS(SELECT 1 FROM machines WHERE last_seen_at IS NOT NULL)",
            [], |row| row.get(0),
        )?;
        let deferred = !setting(db, super::onboarding::DEFERRED_NETWORK)?.is_empty();
        if deferred {
            let job = db
                .query_row(
                    "SELECT id, status FROM init_jobs WHERE job_type=?1 ORDER BY id DESC LIMIT 1",
                    [super::onboarding::ACTIVATE_PXE],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            if let Some((id, status)) = job {
                let message = if status == "failed" {
                    "Le démarrage réseau n’a pas pu être activé."
                } else {
                    "PXE Tools prépare le démarrage réseau."
                };
                next_step(
                    &mut html,
                    message,
                    "Voir l’activation",
                    &format!("/jobs/{id}"),
                )?;
            } else {
                next_step(
                    &mut html,
                    "Le démarrage réseau est en attente.",
                    "Vérifier le réseau",
                    "/settings/network",
                )?;
            }
        } else if active && !network_ready {
            next_step(
                &mut html,
                "Le démarrage réseau ne répond pas encore sur tous les réseaux configurés.",
                "Vérifier le réseau",
                "/settings/network",
            )?;
        } else if !images_ready {
            let message = if active {
                "Ajoutez le système que vous souhaitez faire démarrer."
            } else {
                "La console est prête. Le démarrage par le réseau reste désactivé."
            };
            next_step(
                &mut html,
                message,
                "Choisir une image",
                "/settings/images/add",
            )?;
        } else if active && !client_seen {
            next_step(
                &mut html,
                "Démarrez un appareil par le réseau. Il apparaîtra dans l’inventaire.",
                "Ouvrir l’inventaire",
                "/admin/inventaire",
            )?;
        }
    }
    if account.allows(Permission::JobsRead) {
        worker_status::alert(db, crate::now(), &mut html)?;
    }
    html.push_str(r#"<dl class="panel overview-summary" aria-label="État du parc">"#);
    let network_summary = if active && networks.is_some() {
        format!("{listening} sur {} en écoute", links.len())
    } else {
        state.to_owned()
    };
    html.push_str("<div><dt>Réseaux PXE</dt><dd>");
    status_badge(&mut html, tone, &network_summary);
    html.push_str("</dd></div>");

    if inventory {
        let label = if device_count == 1 { "hôte" } else { "hôtes" };
        summary(
            &mut html,
            "Inventaire",
            &format!("{device_count} {label}"),
            "/admin/inventaire",
        )?;
    }
    if let Some((count, _)) = &boot_images {
        let label = if *count == 1 {
            "disponible"
        } else {
            "disponibles"
        };
        summary(
            &mut html,
            "Images de démarrage",
            &format!("{count} {label}"),
            "/settings/images",
        )?;
    }
    let show_activity = account.allows(Permission::ActivityRead);
    if show_activity {
        let pending: u64 = db.query_row(
            "SELECT (SELECT COUNT(*) FROM actions WHERE status IN ('pending','running'))
                  + (SELECT COUNT(*) FROM init_jobs WHERE status IN ('pending','running'))",
            [],
            |row| row.get(0),
        )?;
        summary(
            &mut html,
            "Opérations",
            &format!("{pending} en attente ou en cours"),
            "/activity",
        )?;
    }
    html.push_str("</dl>");

    html.push_str(r#"<section class="panel overview-panel" aria-labelledby="overview-networks">"#);
    heading(
        &mut html,
        "overview-networks",
        "Réseaux PXE",
        account
            .admin
            .then_some(("/settings/network", "Paramètres réseau")),
    )?;
    if !links.is_empty() || (!interface.is_empty() && !address.is_empty()) {
        html.push_str(r#"<table class="overview-table overview-network-table" aria-labelledby="overview-networks"><thead><tr><th scope="col">Interface</th><th scope="col">IPv4 PXE</th><th scope="col" class="overview-extra">Sous-réseau</th><th scope="col">État</th></tr></thead><tbody>"#);
        if links.is_empty() {
            network_row(&mut html, &interface, &address, &subnet, tone, state);
        } else {
            for (saved, live) in links {
                let (tone, status) = match (active, live.is_some()) {
                    (true, true) => ("success", "En écoute"),
                    (true, false) => ("warning", "Suspendu"),
                    (false, _) => ("neutral", "Désactivé"),
                };
                network_row(
                    &mut html,
                    &saved.interface,
                    &live.unwrap_or(saved).address.to_string(),
                    &saved.subnet,
                    tone,
                    status,
                );
            }
        }
        html.push_str("</tbody></table>");
    } else {
        html.push_str(r#"<p class="overview-empty">Aucune interface PXE configurée.</p>"#);
    }
    html.push_str("</section>");

    html.push_str(r#"<div class="overview-columns">"#);
    if show_activity {
        html.push_str(
            r#"<section class="panel overview-panel" aria-labelledby="overview-activity">"#,
        );
        heading(
            &mut html,
            "overview-activity",
            "Dernières opérations",
            Some(("/activity", "Voir l’activité")),
        )?;
        activity::recent(db, &mut html, account.allows(Permission::Logs))?;
        html.push_str("</section>");
    }
    html.push_str(r#"<section class="panel overview-panel" aria-labelledby="overview-services">"#);
    heading(&mut html, "overview-services", "Services", None)?;
    html.push_str(r#"<ul class="overview-list">"#);
    row(&mut html, "Console web", "", "success", "Accessible");
    row(&mut html, "HTTP PXE", listener, tone, state);
    let proxy_state = match (active, proxy.as_str()) {
        (true, "on") => "Demandé",
        (true, "") => "Indéterminé",
        _ => "Non demandé",
    };
    row(
        &mut html,
        "Proxy DHCP",
        "Configuration enregistrée",
        "neutral",
        proxy_state,
    );
    row(
        &mut html,
        "Mode de démarrage",
        role_details,
        "neutral",
        role,
    );
    if account.allows(Permission::JobsRead) {
        let (tone, label, details) = worker_status::badge(db, crate::now())?;
        row(&mut html, "Service de traitement", &details, tone, label);
    }
    html.push_str("</ul></section></div>");
    if let Some((_, boot_images)) = boot_images {
        boot_files(db, &mut html, &boot_images, active, http_root)?;
    }
    html.push_str("</div>");
    Ok(page_with_action(
        ConsoleSection::Overview,
        "Vue d’ensemble",
        &html,
        inventory.then_some(("/admin/inventaire", "Ouvrir l’inventaire")),
    ))
}

fn next_step(html: &mut String, message: &str, action: &str, path: &str) -> std::fmt::Result {
    write!(
        html,
        r#"<section class="panel overview-next-step" aria-labelledby="overview-first-steps">
<div><h2 id="overview-first-steps">Premiers pas</h2><p>{message}</p></div>
<a class="button" href="{path}">{action}</a></section>"#
    )
}

fn summary(html: &mut String, title: &str, value: &str, path: &str) -> std::fmt::Result {
    write!(html, r#"<div><dt>{title}</dt><dd><a href="{path}">"#)?;
    escape(html, value);
    html.push_str("</a></dd></div>");
    Ok(())
}

fn heading(
    html: &mut String,
    id: &str,
    title: &str,
    link: Option<(&str, &str)>,
) -> std::fmt::Result {
    write!(
        html,
        r#"<header class="overview-heading"><h2 id="{id}">{title}</h2>"#
    )?;
    if let Some((path, label)) = link {
        write!(html, r#"<a href="{path}">{label}</a>"#)?;
    }
    html.push_str("</header>");
    Ok(())
}

fn network_row(
    html: &mut String,
    interface: &str,
    address: &str,
    subnet: &str,
    tone: &str,
    state: &str,
) {
    html.push_str("<tr><th scope=\"row\">");
    escape(html, interface);
    html.push_str("</th><td class=\"overview-address\">");
    escape(html, address);
    if !subnet.is_empty() {
        html.push_str(r#"<span class="record-meta overview-mobile-target">"#);
        escape(html, subnet);
        html.push_str("</span>");
    }
    html.push_str("</td><td class=\"overview-address overview-extra\">");
    escape(html, if subnet.is_empty() { "—" } else { subnet });
    html.push_str("</td><td>");
    status_badge(html, tone, state);
    html.push_str("</td></tr>");
}

fn row(html: &mut String, title: &str, details: &str, tone: &str, status: &str) {
    html.push_str("<li><div><strong>");
    escape(html, title);
    html.push_str("</strong>");
    if !details.is_empty() {
        html.push_str(r#"<span class="record-meta">"#);
        escape(html, details);
        html.push_str("</span>");
    }
    html.push_str("</div>");
    status_badge(html, tone, status);
    html.push_str("</li>");
}

fn boot_files(
    db: &Connection,
    html: &mut String,
    images: &[images::BootImage],
    pxe_active: bool,
    http_root: &Path,
) -> Result<(), ErrorBox> {
    html.push_str(r#"<section class="panel overview-panel" aria-labelledby="overview-files">"#);
    heading(
        html,
        "overview-files",
        "Fichiers de démarrage",
        Some(("/settings/images", "Toutes les images")),
    )?;
    let alpine_ready = alpine::all_ready_at(http_root);
    if pxe_active || alpine_ready || !images.is_empty() {
        html.push_str(r#"<ul class="overview-list">"#);
        if pxe_active || alpine_ready {
            let (tone, label) = if alpine::menus_ready(db, http_root)? {
                ("success", "Disponible")
            } else if alpine_ready {
                ("pending", "Menus PXE en attente")
            } else {
                ("pending", "À préparer")
            };
            row(
                html,
                &format!("Alpine {}", alpine::version()),
                "Inventaire, secours et opérations disque",
                tone,
                label,
            );
        }
        for image in images {
            let (tone, status) = match (
                image.status.as_str(),
                image.enabled,
                image.available,
                image.deleting,
            ) {
                (_, _, _, true) => ("running", "Suppression en cours"),
                ("downloaded", _, false, _) => ("failed", "Fichiers absents ou illisibles"),
                ("downloaded", true, true, _) => ("success", "Disponible"),
                ("downloading", _, _, _) => ("downloading", "Téléchargement en cours"),
                ("failed" | "error", _, _, _) => ("failed", "Échec du téléchargement"),
                (_, false, _, _) => ("neutral", "Désactivée"),
                _ => ("pending", "En attente"),
            };
            let distro = match image.distro.as_str() {
                "debian" => "Debian",
                "ubuntu" => "Ubuntu Server",
                distro => crate::catalog::rpm_label(distro).unwrap_or(distro),
            };
            row(
                html,
                &format!("{distro} {}", image.version),
                super::images::architecture(&image.arch),
                tone,
                status,
            );
        }
        html.push_str("</ul>");
    } else {
        html.push_str(
            r#"<p class="overview-empty">Aucune image d’installation sur ce serveur.</p>"#,
        );
    }
    html.push_str("</section>");
    Ok(())
}
