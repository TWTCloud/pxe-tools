// SPDX-License-Identifier: LGPL-3.0-only

use super::{escape, Device};
use crate::{
    disk_identity,
    pxe::array_values,
    web::{
        access::{Account, Permission},
        activity, ErrorBox,
    },
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::fmt::Write;

const IDENTITY: &[(&str, &str)] = &[
    ("vendor", "Fabricant"),
    ("product", "Modèle"),
    ("serial", "Numéro de série"),
    ("board_vendor", "Fabricant de la carte mère"),
    ("board_name", "Carte mère"),
];
const FIRMWARE: &[(&str, &str)] = &[
    ("boot_mode", "Mode de démarrage"),
    ("bios_vendor", "Fabricant du micrologiciel"),
    ("bios_version", "Version du micrologiciel"),
    ("secure_boot", "Secure Boot"),
    ("tpm_present", "TPM détecté"),
    ("tpm_version", "Version TPM"),
    ("kernel", "Noyau de l’environnement PXE"),
];
const CPU: &[(&str, &str)] = &[
    ("cpu_model", "Modèle"),
    ("cpu_arch", "Architecture"),
    ("cpu_cores", "Cœurs"),
    ("cpu_sockets", "Sockets"),
    ("cpu_current_mhz", "Fréquence relevée (MHz)"),
    ("cpu_max_mhz", "Fréquence maximale (MHz)"),
    ("cpu_virt", "Virtualisation"),
];
const MEMORY: &[(&str, &str)] = &[
    ("locator", "Emplacement"),
    ("size_mb", "Capacité (Mio)"),
    ("type", "Type"),
    ("speed_mts", "Vitesse (MT/s)"),
    ("configured_speed_mts", "Vitesse réglée (MT/s)"),
    ("form_factor", "Format"),
    ("manufacturer", "Fabricant"),
    ("part_number", "Référence"),
    ("serial", "N° de série"),
];
const NETWORK: &[(&str, &str)] = &[
    ("name", "Interface"),
    ("type", "Type"),
    ("mac", "Adresse MAC"),
    ("ipv4", "IPv4"),
    ("ipv6", "IPv6"),
    ("driver", "Pilote"),
    ("pci_vendor_id", "Fabricant PCI"),
    ("pci_device_id", "Périphérique PCI"),
    ("speed_mbps", "Débit (Mbit/s)"),
    ("link", "Lien"),
    ("mtu", "MTU"),
];
const DISK: &[(&str, &str)] = &[
    ("vendor", "Fabricant"),
    ("model", "Modèle"),
    ("serial", "Numéro de série relevé"),
    ("firmware", "Micrologiciel"),
    ("transport", "Transport"),
    ("rota", "Disque rotatif"),
];
const SMART: &[(&str, &str)] = &[
    ("power_on_hours", "Heures de fonctionnement"),
    ("temperature_c", "Température (°C)"),
    ("reallocated", "Secteurs réalloués"),
    ("pending", "Secteurs en attente"),
    ("crc_errors", "Erreurs CRC"),
];
const MMC: &[(&str, &str)] = &[
    ("type", "Type natif"),
    ("name", "Nom du support"),
    ("cid", "CID"),
    ("csd", "CSD"),
    ("manfid", "Fabricant"),
    ("oemid", "OEM"),
    ("date", "Date"),
    ("fwrev", "Révision"),
    ("life_time", "Durée de vie (valeur brute)"),
    ("pre_eol_info", "Fin de vie (valeur brute)"),
];

// La dernière installation demandée. Pendant un effacement, elle attend avec lui.
pub(super) fn planned(db: &Connection, id: i64) -> rusqlite::Result<Value> {
    let raw: Option<String> = db.query_row(
        "SELECT COALESCE((SELECT json_extract(chain_install_config_json,'$.install_config') FROM wipes
                WHERE machine_id=?1 AND wipe_status IN ('pending','running')
                AND json_valid(chain_install_config_json) ORDER BY id DESC LIMIT 1),install_config_json)
         FROM machines WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

// Ce que l’installation prévue configure, sans aucun secret.
pub(in crate::web) struct PlannedAccess {
    pub(in crate::web) login: String,
    pub(in crate::web) root_login: bool,
    pub(in crate::web) keys: Vec<String>,
}

pub(in crate::web) fn planned_access(
    db: &Connection,
    id: i64,
) -> Result<Option<PlannedAccess>, ErrorBox> {
    let config = planned(db, id)?;
    let Some(login) = config["admin_user_login"].as_str().filter(|login| !login.is_empty()) else {
        return Ok(None);
    };
    Ok(Some(PlannedAccess {
        login: login.to_owned(),
        root_login: config["root_login_mode"] != "disabled",
        keys: config["admin_user_pubkeys"]
            .as_str()
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect(),
    }))
}

pub(super) fn access(db: &Connection, id: i64) -> Result<String, ErrorBox> {
    let Some(PlannedAccess { login, root_login, keys }) = planned_access(db, id)? else {
        return Ok(String::new());
    };
    let mut html = String::from(
        r#"<section class="panel" id="acces"><h2>Accès de la configuration prévue</h2><p>Ces accès viennent de la dernière installation demandée. Ils ne prouvent pas que le système en place les accepte.</p><dl>"#,
    );
    entry(&mut html, "Compte administrateur", &login);
    entry(&mut html, "Connexion root", if root_login { "Autorisée" } else { "Désactivée" });
    html.push_str("</dl>");
    if keys.is_empty() {
        html.push_str("<p>Aucune clé SSH : connexion par mot de passe.</p>");
    } else {
        write!(html, "<details><summary>Clés SSH publiques ({})</summary><pre>", keys.len())?;
        escape(&mut html, &keys.join("\n"));
        html.push_str("</pre></details>");
    }
    html.push_str("</section>");
    Ok(html)
}

pub(super) fn live(
    db: &Connection,
    id: i64,
    device: &Device,
    account: &Account,
) -> Result<(String, String), ErrorBox> {
    let (seen, next, expires): (Option<String>, Option<String>, Option<i64>) = db.query_row(
        "SELECT last_seen_at,next_action,unixepoch(awaiting_action_until) FROM machines WHERE id=?1",
        [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let mut html = format!(
        r#"<div class="panel-stack" data-live-fragment="/admin/inventaire/{id}/suivi" data-live-part="summary">"#
    );
    super::command_status::banner(
        db,
        id,
        device,
        account.allows(Permission::JobsRead),
        &mut html,
    )?;
    html.push_str(
        r#"<section class="panel" id="suivi"><h2>Suivi</h2><dl class="device-observation">"#,
    );
    entry(
        &mut html,
        "État",
        super::super::admin::device_status_label(&device.status),
    );
    entry(
        &mut html,
        "Dernière observation (UTC)",
        seen.as_deref().unwrap_or("Aucune observation"),
    );
    entry(
        &mut html,
        "Adresse observée",
        &value(&device.inventory["discovery_ip"]),
    );
    let scheduled = crate::install::scheduled(db, id)?;
    let instruction = match next.as_deref() {
        Some("reboot") => "Redémarrage demandé",
        Some("poweroff") => "Arrêt demandé",
        _ if scheduled.is_some() && device.status == "testing" => {
            "Installation après le diagnostic"
        }
        _ if scheduled.is_some() && device.status == "wiping" => {
            "Effacement puis installation au prochain démarrage PXE"
        }
        _ if device.status == "configured" => "Installation au prochain démarrage PXE",
        _ => "Aucune instruction programmée",
    };
    entry(&mut html, "Prochaine instruction", instruction);
    if account.allows(Permission::ActivityRead) {
        let last: Option<(i64, String, String)> = db
            .query_row(
                "SELECT id,COALESCE(install_status,''),COALESCE(ended_at,started_at,created_at)
             FROM installations WHERE machine_id=?1 ORDER BY id DESC LIMIT 1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((install, status, date)) = last {
            html.push_str("<dt>Dernière installation</dt><dd>");
            let logs = account.allows(Permission::Logs);
            if logs {
                write!(html, r#"<a href="/installations/{install}">"#)?;
            }
            escape(
                &mut html,
                activity::status_label(if status == "in_progress" {
                    "running"
                } else {
                    &status
                }),
            );
            if logs {
                html.push_str("</a>");
            }
            html.push_str(" · ");
            escape(&mut html, &date);
            html.push_str(" UTC</dd>");
        }
    }
    html.push_str("</dl><p class=\"record-meta\">La dernière observation correspond à une remontée PXE. Elle ne confirme pas que la cible est actuellement joignable.</p>");
    if let Some(expires) = expires.filter(|until| *until > crate::now()) {
        write!(
            html,
            r#"<p>L’agent PXE attend une instruction. Temps restant <span data-power-until="{expires}"></span></p>"#
        )?;
    }
    if next
        .as_deref()
        .is_some_and(|cmd| matches!(cmd, "reboot" | "poweroff"))
        && account.allows(Permission::Power)
    {
        write!(
            html,
            r#"<form method="post" action="/admin/inventaire/{id}/power"><input type="hidden" name="action" value="cancel"><button class="button--quiet">Annuler l’instruction</button></form>"#
        )?;
    }
    if let Some(action) = scheduled {
        html.push_str(r#"<div class="form-actions">"#);
        if account.allows(Permission::Deploy) {
            write!(
                html,
                r#"<form method="post" action="/actions/{action}/cancel"><button class="button--quiet">Annuler l’installation programmée</button></form>"#
            )?;
        }
        if account.allows(Permission::ActivityRead) {
            write!(html, r#"<a href="/tasks/{action}">Voir le suivi</a>"#)?;
        }
        html.push_str("</div>");
    }
    html.push_str("</section>");
    if !account.allows(Permission::ActivityRead) {
        html.push_str("</div>");
        return Ok((html, String::new()));
    }
    if let Some(progress) = activity::progress::render(db, id)? {
        html.push_str(r#"<div class="panel">"#);
        html.push_str(&progress);
        html.push_str("</div>");
    }
    html.push_str("</div>");
    let summary = html;
    let mut html = format!(
        r#"<div class="panel-stack" data-live-fragment="/admin/inventaire/{id}/suivi" data-live-part="history">"#
    );
    boot_history(db, id, &mut html)?;
    write!(
        html,
        r#"<section class="panel" id="evenements"><header class="overview-heading"><h2>Derniers événements</h2><a href="/activity?appareil={id}">Voir l’activité</a></header>"#
    )?;
    let mut stmt = db.prepare("SELECT created_at,message FROM machine_events WHERE machine_id=?1 ORDER BY id DESC LIMIT 25")?;
    let mut events = stmt.query([id])?;
    let mut event = events.next()?;
    if event.is_none() {
        html.push_str("<p>Aucun événement enregistré.</p>");
    } else {
        html.push_str(r#"<ul class="overview-list">"#);
        while let Some(row) = event {
            html.push_str("<li><div>");
            escape(&mut html, &row.get::<_, String>(1)?);
            html.push_str("</div><time class=\"record-meta\">");
            escape(&mut html, &row.get::<_, String>(0)?);
            html.push_str(" UTC</time></li>");
            event = events.next()?;
        }
        html.push_str("</ul>");
    }
    html.push_str("</section>");
    html.push_str("</div>");
    Ok((summary, html))
}

fn boot_history(db: &Connection, id: i64, html: &mut String) -> Result<(), ErrorBox> {
    let mut query = db.prepare(
        "SELECT served_at,client_ip,default_menu,selected_menu,selected_at
                               FROM boot_sessions WHERE machine_id=?1 ORDER BY id DESC LIMIT 12",
    )?;
    let rows = query
        .query_map([id], |row| {
            Ok(serde_json::json!({
                "served": row.get::<_, String>(0)?, "ip": row.get::<_, Option<String>>(1)?,
                "default": row.get::<_, String>(2)?, "selected": row.get::<_, Option<String>>(3)?,
                "selected_at": row.get::<_, Option<String>>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    html.push_str("<section class=\"panel\" id=\"demarrages\"><h2>Démarrages réseau</h2>");
    if let Some(last) = rows.first() {
        html.push_str("<dl class=\"device-observation\">");
        entry(
            html,
            "Dernier menu GRUB servi (UTC)",
            &value(&last["served"]),
        );
        entry(html, "Menu par défaut", &value(&last["default"]));
        entry(
            html,
            "Entrée lancée",
            last["selected"].as_str().unwrap_or("Non signalée"),
        );
        html.push_str("</dl>");
        table(
            html,
            "Historique des menus GRUB",
            &Value::Array(rows),
            &[
                ("served", "Menu servi (UTC)"),
                ("ip", "Adresse observée"),
                ("default", "Par défaut"),
                ("selected", "Entrée lancée"),
                ("selected_at", "Entrée signalée (UTC)"),
            ],
        )?;
    } else {
        html.push_str("<p>Aucun menu GRUB enregistré pour cette cible.</p>");
    }
    html.push_str("</section>");
    Ok(())
}

pub(super) fn render(html: &mut String, device: &Device, show_raw: bool) -> Result<(), ErrorBox> {
    let data = &device.inventory;
    if data.is_null() {
        html.push_str("<section class=\"panel\" id=\"materiel\"><h2>Matériel</h2><p>Aucun inventaire reçu. Démarrez la cible en PXE pour relever son matériel.</p></section>");
        return Ok(());
    }
    let hardware = &data["inventory"];
    let disks = disk_identity::normalize_inventory(&data["disks"]);
    html.push_str(r#"<section class="panel device-hardware" id="materiel"><h2>Matériel</h2><div class="device-specs"><div><h3>Équipement</h3><dl>"#);
    fields(html, hardware, IDENTITY);
    html.push_str("</dl></div><div><h3>Processeur</h3><dl>");
    fields(html, hardware, CPU);
    html.push_str("</dl></div><div><h3>Micrologiciel</h3><dl>");
    fields(html, hardware, FIRMWARE);
    html.push_str("</dl></div><div><h3>Mémoire</h3><dl>");
    entry(
        html,
        "Mémoire détectée",
        &capacity(
            hardware["memory_kb"]
                .as_u64()
                .and_then(|kb| kb.checked_mul(1024)),
        ),
    );
    entry(html, "Barrettes relevées", &count(&data["memory_modules"]));
    html.push_str("</dl></div></div>");
    table(
        html,
        "Barrettes de mémoire",
        &data["memory_modules"],
        MEMORY,
    )?;
    table(html, "Interfaces réseau", &data["interfaces"], NETWORK)?;
    table(
        html,
        "Cartes graphiques",
        &data["gpus"],
        &[
            ("slot", "Emplacement"),
            ("vendor", "Fabricant"),
            ("model", "Modèle"),
        ],
    )?;
    table(
        html,
        "Connecteurs vidéo",
        &data["display_probe"]["connectors"],
        &[
            ("connector", "Connecteur"),
            ("status", "État"),
            ("first_mode", "Premier mode"),
            ("modes_count", "Nombre de modes"),
            ("edid_bytes", "EDID (octets)"),
        ],
    )?;
    table(
        html,
        "Périphériques USB",
        &data["usb_devices"],
        &[
            ("class", "Classe"),
            ("vid", "VID"),
            ("pid", "PID"),
            ("vendor_name", "Fabricant"),
            ("product_name", "Produit"),
            ("serial", "N° de série"),
            ("speed_mbps", "Débit (Mbit/s)"),
        ],
    )?;
    if show_raw {
        html.push_str("<details><summary>Inventaire JSON brut</summary><pre>");
        escape(html, &serde_json::to_string_pretty(data)?);
        html.push_str("</pre></details>");
    }
    html.push_str(
        r#"</section><section class="panel device-storage" id="stockage"><h2>Stockage</h2>"#,
    );
    if disks.is_empty() {
        html.push_str("<p>Aucun disque relevé lors de l’inventaire.</p>");
    }
    for disk in &disks {
        storage(html, disk)?;
    }
    html.push_str("</section>");
    Ok(())
}

fn storage(html: &mut String, disk: &Value) -> Result<(), ErrorBox> {
    let identity = &disk["identity"];
    html.push_str("<details><summary><code>");
    escape(html, &value(&disk["name"]));
    html.push_str("</code><span>");
    escape(html, &value(&disk["model"]));
    html.push_str("</span><span>");
    escape(html, &capacity(disk["size_bytes"].as_u64()));
    html.push_str("</span></summary><div class=\"device-specs\"><div><h3>Support</h3><dl>");
    fields(html, disk, DISK);
    if identity["status"] == "valid" {
        entry(
            html,
            match identity["kind"].as_str() {
                Some("wwid") => "WWID vérifié",
                Some(disk_identity::SOLE_DISK) => "Identité de ciblage",
                _ => "Série vérifiée",
            },
            &if identity["kind"] == disk_identity::SOLE_DISK {
                "Seul disque de la machine, sans identifiant".to_owned()
            } else {
                value(&identity["value"])
            },
        );
    } else {
        entry(
            html,
            "Identité de ciblage",
            if identity["status"] == "ambiguous" {
                "Ambiguë"
            } else {
                "Indisponible"
            },
        );
    }
    html.push_str("</dl></div><div><h3>Relevé SMART</h3><dl>");
    entry(
        html,
        "État au moment de l’inventaire",
        match disk["smart"]["verdict"].as_str() {
            Some("passed") => "Réussi",
            Some("failed") => "Échec",
            _ => "Indisponible",
        },
    );
    fields(html, &disk["smart"], SMART);
    html.push_str("</dl></div></div>");
    let metadata = &disk["metadata_collection"];
    let partitions = &disk["partitions"];
    let filesystem = &disk["filesystem"];
    let has_filesystem = ["fstype", "uuid", "partuuid", "label"]
        .iter()
        .any(|key| filesystem[*key].is_string());
    match metadata["filesystem_status"].as_str() {
        Some("error") => html.push_str("<p>La lecture des métadonnées de partitions a échoué.</p>"),
        Some("unavailable") => {
            html.push_str("<p>Métadonnées de partitions indisponibles lors de la collecte.</p>")
        }
        Some("available") if !has_filesystem && array_values(partitions).next().is_none() => {
            html.push_str(
                "<p>Aucune partition ni signature de système de fichiers identifiée.</p>",
            );
        }
        None => html
            .push_str("<p>Relancez l’inventaire pour obtenir les métadonnées de ce support.</p>"),
        _ => (),
    }
    if has_filesystem {
        html.push_str("<h3>Système de fichiers du disque entier</h3><dl>");
        fields(
            html,
            filesystem,
            &[
                ("fstype", "Format"),
                ("uuid", "UUID"),
                ("partuuid", "PARTUUID"),
                ("label", "Libellé"),
            ],
        );
        html.push_str("</dl>");
    }
    if array_values(partitions).next().is_some() {
        table(
            html,
            "Partitions",
            partitions,
            &[
                ("path", "Partition"),
                ("number", "N°"),
                ("size_bytes", "Capacité"),
                ("fstype", "Format"),
                ("uuid", "UUID"),
                ("partuuid", "PARTUUID"),
                ("label", "Libellé"),
            ],
        )?;
    }
    let mmc = &disk["mmc"];
    if mmc.is_object() {
        html.push_str("<h3>Métadonnées MMC ou SD</h3><dl>");
        fields(html, mmc, MMC);
        html.push_str("</dl>");
        table(
            html,
            "Zones matérielles réservées",
            &mmc["hardware_regions"],
            &[
                ("path", "Zone"),
                ("parent_path", "Support"),
                ("size_bytes", "Capacité"),
                ("force_ro", "Lecture seule"),
            ],
        )?;
    }
    html.push_str("</details>");
    Ok(())
}

fn table(
    html: &mut String,
    title: &str,
    rows: &Value,
    columns: &[(&str, &str)],
) -> Result<(), ErrorBox> {
    let mut rows = array_values(rows).peekable();
    write!(html, "<details><summary>{title}</summary>")?;
    if rows.peek().is_none() {
        html.push_str("<p>Aucune donnée relevée.</p></details>");
        return Ok(());
    }
    write!(
        html,
        r#"<div class="table-region" tabindex="0" role="region" aria-label="{title}"><table><thead><tr>"#
    )?;
    for (_, label) in columns {
        write!(html, "<th scope=\"col\">{label}</th>")?;
    }
    html.push_str("</tr></thead><tbody>");
    for row in rows {
        html.push_str("<tr>");
        for (key, _) in columns {
            html.push_str("<td>");
            let text = if *key == "size_bytes" {
                capacity(row[key].as_u64())
            } else {
                value(&row[key])
            };
            escape(html, &text);
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div></details>");
    Ok(())
}

fn fields(html: &mut String, data: &Value, fields: &[(&str, &str)]) {
    for (key, label) in fields {
        entry(html, label, &value(&data[key]));
    }
}

pub(super) fn entry(html: &mut String, label: &str, value: &str) {
    html.push_str("<dt>");
    escape(html, label);
    html.push_str("</dt><dd>");
    escape(html, value);
    html.push_str("</dd>");
}

fn value(data: &Value) -> String {
    match data {
        Value::String(text) if !text.trim().is_empty() => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => if *flag { "Oui" } else { "Non" }.into(),
        Value::Array(items) if items.iter().any(Value::is_string) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => "—".into(),
    }
}

fn count(data: &Value) -> String {
    if data.is_null() {
        "—".into()
    } else {
        array_values(data).count().to_string()
    }
}

pub(super) fn capacity(size: Option<u64>) -> String {
    let Some(size) = size else {
        return "—".into();
    };
    for (factor, unit) in [(1_u64 << 40, "Tio"), (1 << 30, "Gio"), (1 << 20, "Mio")] {
        if size >= factor {
            return format!("{:.1} {unit}", size as f64 / factor as f64).replace('.', ",");
        }
    }
    format!("{size} o")
}
