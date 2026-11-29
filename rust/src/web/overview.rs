// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    access::{Account, Permission},
    activity,
    admin::escape,
    ui::{page, status_badge, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{alpine, boot_networks, images, setting};
use rusqlite::Connection;
use std::{fmt::Write, net::Ipv4Addr, path::Path};

pub(super) const ROUTE: &str = "/overview";

pub(super) fn show(
    db: &Connection,
    account: &Account,
    bound: Option<Ipv4Addr>,
    bound_networks: Option<&[boot_networks::Network]>,
    http_root: &Path,
) -> Result<Reply, ErrorBox> {
    let address = setting(db, "pxe_ip")?;
    let interface = setting(db, "pxe_interface")?;
    let subnet = setting(db, "pxe_subnet")?;
    let enabled = setting(db, "pxe_enabled")?;
    let proxy = setting(db, "dhcp_proxy_enabled")?;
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
            "pending",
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
            "Démarrage PXE suspendu. Vérifiez l’interface et l’adresse dans les paramètres réseau.",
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

    let mut html = String::from(r#"<div class="overview"><div class="overview-summary">"#);
    let (network_label, network_details) = match links.as_slice() {
        [] if !interface.is_empty() && active => (interface.clone(), address.clone()),
        [] if active => ("À configurer".into(), address.clone()),
        [] => ("Désactivé".into(), String::new()),
        [(saved, live)] => (
            saved.interface.clone(),
            live.unwrap_or(saved).address.to_string(),
        ),
        _ => (
            format!("{} réseaux", links.len()),
            format!("{listening} en écoute"),
        ),
    };
    summary(
        &mut html,
        "Réseau PXE",
        &network_label,
        &network_details,
        None,
    )?;
    summary(&mut html, "Mode de démarrage", role, role_details, None)?;
    if let Some((count, _)) = &boot_images {
        let available = if *count == 1 {
            "disponible"
        } else {
            "disponibles"
        };
        summary(
            &mut html,
            "Images de démarrage",
            &format!("{count} {available}"),
            "",
            Some(("/settings/images", "Gérer les images")),
        )?;
    }
    if account.allows(Permission::DevicesRead) {
        let count: u64 = db.query_row("SELECT COUNT(*) FROM machines", [], |row| row.get(0))?;
        summary(
            &mut html,
            "Inventaire",
            &count.to_string(),
            "",
            Some(("/admin/inventaire", "Ouvrir l’inventaire")),
        )?;
    }
    html.push_str(r#"</div><div class="panel-grid"><section class="panel" aria-labelledby="overview-services">"#);
    heading(
        &mut html,
        "overview-services",
        "Services",
        account
            .admin
            .then_some(("/settings/network", "Modifier le réseau")),
    )?;
    html.push_str(r#"<ul class="overview-list">"#);
    row(&mut html, "Console", "", "success", "Accessible");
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
    if account.allows(Permission::JobsRead) {
        row(
            &mut html,
            "Service de traitement",
            "Tâches et téléchargements",
            "neutral",
            "État non confirmé",
        );
    }
    html.push_str("</ul>");
    if networks.is_some() && !links.is_empty() {
        html.push_str(r#"<ul class="overview-list overview-network-list" aria-label="Réseaux PXE configurés">"#);
        for (saved, live) in links {
            let (tone, status) = if live.is_some() && active {
                ("success", "En écoute")
            } else if active {
                ("pending", "Suspendu")
            } else {
                ("neutral", "Désactivé")
            };
            row(
                &mut html,
                &saved.interface,
                &format!("{} · {}", live.unwrap_or(saved).address, saved.subnet),
                tone,
                status,
            );
        }
        html.push_str("</ul>");
    } else if networks.is_none() && active && !subnet.is_empty() {
        html.push_str(r#"<p class="record-meta overview-subnet">Sous-réseau · "#);
        escape(&mut html, &subnet);
        html.push_str("</p>");
    }
    html.push_str("</section>");
    if account.allows(Permission::ActivityRead) {
        let pending: u64 = db.query_row(
            "SELECT COUNT(*) FROM actions WHERE status IN ('pending','running')",
            [],
            |row| row.get(0),
        )?;
        html.push_str(r#"<section class="panel" aria-labelledby="overview-activity">"#);
        heading(
            &mut html,
            "overview-activity",
            "Activité récente",
            Some(("/activity", "Tout voir")),
        )?;
        if pending > 0 {
            let label = if pending == 1 { "action" } else { "actions" };
            write!(
                html,
                r#"<p class="record-meta overview-pending">{pending} {label} en attente ou en cours</p>"#
            )?;
        }
        activity::recent(db, &mut html, account.allows(Permission::Logs))?;
        html.push_str("</section>");
    }
    html.push_str("</div>");
    if let Some((_, boot_images)) = boot_images {
        boot_files(db, &mut html, &boot_images, active, http_root)?;
    }
    html.push_str("</div>");
    Ok(page(ConsoleSection::Overview, "Vue d’ensemble", &html))
}

fn summary(
    html: &mut String,
    title: &str,
    value: &str,
    details: &str,
    link: Option<(&str, &str)>,
) -> std::fmt::Result {
    write!(
        html,
        r#"<section class="panel overview-tile"><h2>{title}</h2><strong>"#
    )?;
    escape(html, value);
    html.push_str("</strong>");
    if let Some((path, label)) = link {
        write!(html, r#"<a href="{path}">{label}</a>"#)?;
    } else if !details.is_empty() {
        html.push_str(r#"<span class="record-meta">"#);
        escape(html, details);
        html.push_str("</span>");
    }
    html.push_str("</section>");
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
    html.push_str(r#"<section class="panel" aria-labelledby="overview-files">"#);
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
        html.push_str(r#"<p class="record-meta">Aucune image d’installation sur ce serveur.</p>"#);
    }
    html.push_str("</section>");
    Ok(())
}
