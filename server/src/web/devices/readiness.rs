// SPDX-License-Identifier: LGPL-3.0-only

use super::{image_catalog_link, Device};
use crate::{
    setting,
    web::{
        device_operations,
        ui::{page, ConsoleSection},
        Reply,
    },
};
use hyper::StatusCode;
use rusqlite::Connection;
use std::fmt::Write;

// One reason why no installation can be scheduled, with the page that solves it.
pub(in crate::web) struct Blocker {
    pub(in crate::web) code: &'static str,
    pub(in crate::web) reason: &'static str,
    label: &'static str,
    href: String,
}

impl Blocker {
    fn new(
        code: &'static str,
        reason: &'static str,
        label: &'static str,
        href: impl Into<String>,
    ) -> Self {
        Self {
            code,
            reason,
            label,
            href: href.into(),
        }
    }
}

// The causes shared by every operating system. An active diagnostic is allowed when the
// installation is meant to wait for it.
pub(super) fn device(
    db: &Connection,
    id: i64,
    device: &Device,
    diagnostic: Option<(i64, i64)>,
) -> rusqlite::Result<Vec<Blocker>> {
    let mut blockers = Vec::new();
    if setting(db, "pxe_enabled")? != "on" {
        blockers.push(Blocker::new(
            "pxe_disabled",
            "Le démarrage réseau est désactivé : l’appareil ne recevrait pas l’installation.",
            "Activer le réseau PXE",
            "/settings/network",
        ));
    }
    let refreshing: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type='bootstrap:auto_refresh_catalog_v2' AND status='running')",
        [], |row| row.get(0),
    )?;
    if refreshing {
        blockers.push(Blocker::new(
            "catalog_refreshing",
            "Le catalogue des images est en cours d’actualisation. Réessayez dans quelques minutes.",
            "Voir les tâches",
            "/jobs",
        ));
    }
    let operations = format!("/admin/inventaire/{id}#operations");
    if device.rescue {
        blockers.push(Blocker::new(
            "rescue",
            "L’appareil est en mode récupération. Quittez ce mode avant d’installer un système.",
            "Ouvrir les opérations de l’appareil",
            operations.as_str(),
        ));
    }
    if device_operations::busy_except_diagnostic(db, id, false, diagnostic)? {
        blockers.push(Blocker::new(
            "busy",
            device_operations::BUSY,
            "Voir le suivi de l’appareil",
            format!("/admin/inventaire/{id}#suivi"),
        ));
    } else if diagnostic.is_none() {
        match device.status.as_str() {
            "discovered" | "tested" | "wiped" | "installed" | "provisioned" => {}
            "unknown" | "inventorying" => blockers.push(Blocker::new(
                "inventory_incomplete",
                "L’inventaire de l’appareil n’est pas terminé. Démarrez l’appareil sur le réseau PXE.",
                "Ouvrir les opérations de l’appareil",
                operations.as_str(),
            )),
            "failed" => blockers.push(Blocker::new(
                "last_operation_failed",
                "La dernière opération a échoué. Refaites l’inventaire de l’appareil avant de programmer une installation.",
                "Ouvrir les opérations de l’appareil",
                operations.as_str(),
            )),
            _ => blockers.push(Blocker::new(
                "stale_state",
                "L’état de l’appareil indique une opération, mais aucune n’est en cours. Corrigez son état.",
                "Corriger le suivi",
                format!("/admin/inventaire/{id}#settings"),
            )),
        }
    }
    Ok(blockers)
}

pub(super) fn architecture(id: i64) -> Blocker {
    Blocker::new(
        "unknown_architecture",
        "L’architecture de l’appareil est inconnue. Démarrez l’appareil sur le réseau PXE pour terminer son inventaire.",
        "Ouvrir les opérations de l’appareil",
        format!("/admin/inventaire/{id}#operations"),
    )
}

pub(super) fn uefi(id: i64) -> Blocker {
    Blocker::new(
        "uefi_required",
        "L’installation Linux demande un appareil amd64 ou arm64 démarré en UEFI. Si son firmware a changé, refaites l’inventaire.",
        "Choisir un autre système",
        format!("/admin/inventaire/{id}/deploy"),
    )
}

pub(super) fn disk(id: i64) -> Blocker {
    Blocker::new(
        "no_disk",
        "Aucun disque de l’inventaire n’est identifiable de façon sûre. Refaites l’inventaire de l’appareil.",
        "Ouvrir les opérations de l’appareil",
        format!("/admin/inventaire/{id}#operations"),
    )
}

pub(super) fn debian_image(arch: &str) -> Blocker {
    Blocker::new(
        "no_image",
        if arch == "arm64" {
            "Aucune image Debian arm64 n’est prête sur ce serveur."
        } else {
            "Aucune image Debian amd64 n’est prête sur ce serveur."
        },
        "Ajouter une image",
        image_catalog_link("debian"),
    )
}

pub(super) fn image(system: &str) -> Blocker {
    Blocker::new(
        "no_image",
        "Aucune image de ce système n’est prête pour l’architecture de l’appareil.",
        "Ajouter une image",
        image_catalog_link(system),
    )
}

pub(super) fn debian_model(guided: bool) -> Blocker {
    Blocker::new(
        "no_preset",
        if guided {
            "Aucun modèle Debian guidé n’est enregistré."
        } else {
            "Aucun modèle Debian n’est enregistré."
        },
        "Ouvrir les modèles",
        "/presets",
    )
}

pub(super) fn notice(html: &mut String, blockers: &[Blocker]) -> std::fmt::Result {
    if blockers.is_empty() {
        return Ok(());
    }
    html.push_str(r#"<section class="install-blockers" id="install-blockers" role="alert"><p><strong>Installation impossible pour le moment</strong></p><ul>"#);
    for Blocker {
        reason,
        label,
        href,
        ..
    } in blockers
    {
        write!(html, r#"<li>{reason} <a href="{href}">{label}</a></li>"#)?;
    }
    html.push_str("</ul></section>");
    Ok(())
}

// The form stays readable, but sending it could only fail.
pub(super) fn disabled(blockers: &[Blocker]) -> &'static str {
    if blockers.is_empty() {
        ""
    } else {
        " disabled"
    }
}

pub(super) fn refused(id: i64, blockers: &[Blocker]) -> Result<Reply, std::fmt::Error> {
    let mut html = format!(
        r#"<nav class="page-links"><a href="/admin/inventaire/{id}">Retour à la fiche</a></nav>"#
    );
    notice(&mut html, blockers)?;
    let mut reply = page(ConsoleSection::Devices, "Installation impossible", &html);
    *reply.status_mut() = StatusCode::CONFLICT;
    Ok(reply)
}
