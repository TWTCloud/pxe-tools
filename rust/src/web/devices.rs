// SPDX-License-Identifier: LGPL-3.0-only

mod advanced;
pub(super) mod approved_sources;
pub(super) mod bulk;
mod diagnostics;
mod command_status;
mod disk_history;
mod inventory;
pub(super) mod linux;
pub(super) mod windows;
mod removal;
mod wipe;

pub(super) use diagnostics::mode_label as diagnostic_mode_label;

use super::{
    access::{Account, Permission},
    admin::escape,
    device_ansible,
    preset_ansible,
    device_operations::{self, Operation},
    plain,
    presets::{valid_playbook, GUIDED},
    setup::redirect,
    ui::{page, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{connect, dhcp_server, disk_identity, preseed, pxe, setting};
use hyper::StatusCode;
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fmt::Write, net::Ipv4Addr, path::Path};

pub(super) fn register(path: &Path, form: Option<&[u8]>) -> Result<Reply, ErrorBox> {
    let Some(form) = form else {
        return Ok(page(
            ConsoleSection::Devices,
            "Ajouter un appareil",
            r#"
<form class="panel panel--form form-stack" method="post" action="/admin/inventaire">
<div class="field"><label for="device-mac">Adresse MAC</label><input id="device-mac" name="mac" required autocapitalize="none" spellcheck="false" aria-describedby="device-mac-help"><small id="device-mac-help">Exemple : 02:00:00:00:00:01</small></div>
<div class="field"><label for="device-hostname">Nom d’hôte (facultatif)</label><input id="device-hostname" name="hostname" autocapitalize="none" spellcheck="false"></div>
<div class="form-actions"><button>Ajouter l’appareil</button><a class="button button--quiet" href="/admin/inventaire">Annuler</a></div>
</form>
"#,
        ));
    };
    let mut mac = None;
    let mut hostname = None;
    for (key, value) in form_urlencoded::parse(form) {
        match key.as_ref() {
            "mac" if mac.is_none() => mac = Some(value),
            "hostname" if hostname.is_none() => hostname = Some(value),
            _ => return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Saisie invalide\n")),
        }
    }
    let Some(mac) = mac.as_deref().and_then(crate::pxe::normalize_mac) else {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Adresse MAC invalide\n",
        ));
    };
    let db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let created: Option<i64> = db
        .query_row(
            "INSERT INTO machines(mac,hostname,status) VALUES(?1,?2,'discovered')
         ON CONFLICT(mac) DO NOTHING RETURNING id",
            params![mac, hostname.as_deref()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match created {
        Some(id) => redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}")),
        None => plain(
            StatusCode::CONFLICT,
            "Cette adresse MAC est déjà enregistrée\n",
        ),
    })
}

pub(super) struct DeviceRoute {
    id: i64,
    section: Section,
}

enum Section {
    Detail,
    Live,
    DeployChoice,
    Install,
    RemoveReservation,
    Status,
    HardwareContext,
    Command(Operation),
    Ansible(device_ansible::Action),
    Advanced(advanced::Route),
    Diagnostics(diagnostics::Route),
    Wipe,
}

pub(super) fn route(path: &str) -> Option<DeviceRoute> {
    let rest = path.strip_prefix("/admin/inventaire/")?;
    let (id, section) = rest.split_once('/').unwrap_or((rest, ""));
    let id = id.parse().ok().filter(|id| *id > 0)?;
    let section = match section {
        "" => Section::Detail,
        "suivi" => Section::Live,
        "deploy" => Section::DeployChoice,
        "install" => Section::Install,
        "dhcp-reservation/remove" => Section::RemoveReservation,
        "install/advanced" => Section::Advanced(advanced::Route::Form),
        "install-preview" => Section::Advanced(advanced::Route::Review),
        "disktest" => Section::Diagnostics(diagnostics::Route::Start),
        "wipe" | "wipe-disks" => Section::Wipe,
        "disktest-cancel" => Section::Diagnostics(diagnostics::Route::Cancel),
        "disktest-post-action" => Section::Diagnostics(diagnostics::Route::After),
        "status" => Section::Status,
        "hardware-context.json" => Section::HardwareContext,
        "rediscover" => Section::Command(Operation::Rediscover),
        "rescue" => Section::Command(Operation::Rescue),
        "rescue/exit" => Section::Command(Operation::ExitRescue),
        "wake" | "reboot" => Section::Command(Operation::Reboot),
        "shutdown" => Section::Command(Operation::Shutdown),
        "power" => Section::Command(Operation::SchedulePower),
        "ansible/pull" => Section::Ansible(device_ansible::Action::Pull),
        "ansible/retry" => Section::Ansible(device_ansible::Action::Retry),
        "ansible/redeploy" => Section::Ansible(device_ansible::Action::Redeploy),
        "auto-deploy" => Section::Ansible(device_ansible::Action::AutoDeploy),
        _ => return None,
    };
    Some(DeviceRoute { id, section })
}

impl DeviceRoute {
    pub(super) fn permission(
        &self,
        method: &hyper::Method,
        form: Option<&[u8]>,
    ) -> super::access::Permission {
        use super::access::Permission::*;
        match &self.section {
            Section::Detail if form.is_some_and(|form| removal::requested(method, form)) => {
                DevicesDelete
            }
            Section::Detail | Section::Status if form.is_some() => DevicesEdit,
            Section::Detail | Section::Live | Section::Status | Section::HardwareContext => {
                DevicesRead
            }
            Section::DeployChoice | Section::Install | Section::RemoveReservation | Section::Advanced(_) => Deploy,
            Section::Command(Operation::Rescue | Operation::ExitRescue) => Admin,
            Section::Command(_) => Power,
            Section::Ansible(_) => Ansible,
            Section::Wipe => Wipe,
            Section::Diagnostics(diagnostics::Route::Start)
                if form.is_some_and(diagnostics::writes) =>
            {
                Wipe
            }
            Section::Diagnostics(_) => Disks,
        }
    }

    pub(super) fn form_limit(&self, method: &hyper::Method) -> Option<usize> {
        match (&self.section, method) {
            (Section::Diagnostics(diagnostics::Route::Start), &hyper::Method::POST) => Some(24 * 1024),
            (
                Section::Install | Section::Advanced(_),
                &hyper::Method::POST,
            ) => Some(28 * 1024),
            (
                Section::Status
                | Section::Command(_)
                | Section::Ansible(_)
                | Section::Diagnostics(_)
                | Section::RemoveReservation
                | Section::Wipe,
                &hyper::Method::POST,
            ) => Some(2048),
            (Section::Detail, &hyper::Method::PUT | &hyper::Method::POST) => Some(64 * 1024),
            (Section::Detail, &hyper::Method::DELETE) => Some(0),
            _ => None,
        }
    }

    pub(super) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        method: &hyper::Method,
        form: Option<&[u8]>,
        account: &Account,
    ) -> Result<Reply, ErrorBox> {
        let can_ansible = account.allows(Permission::Ansible);
        if let Some(form) = form {
            let username = &account.username;
            return match &self.section {
                Section::Detail if removal::requested(method, form) => {
                    removal::remove(path, self.id, method, form)
                }
                Section::Install => schedule(path, self.id, form, username, can_ansible),
                Section::RemoveReservation if form.is_empty() => remove_reservation(path, self.id),
                Section::RemoveReservation => Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Demande invalide\n")),
                Section::Wipe => wipe::submit(path, self.id, form, username),
                Section::Diagnostics(route) => {
                    diagnostics::submit(route, path, self.id, form, username)
                }
                Section::Advanced(route) => advanced::submit(route, path, self.id, form, username, can_ansible),
                Section::Command(operation) => operation.run(path, self.id, form),
                Section::Ansible(action) => action.run(path, self.id, form),
                Section::Live | Section::DeployChoice | Section::HardwareContext => Ok(plain(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "Method not allowed\n",
                )),
                Section::Detail | Section::Status => super::device_settings::update(
                    path,
                    self.id,
                    method,
                    form,
                    matches!(self.section, Section::Status),
                ),
            };
        }
        let device = Device::get(db, self.id)?;
        if matches!(self.section, Section::HardwareContext) {
            return super::hardware_context::serve(
                device
                    .as_ref()
                    .map(|device| (device.mac.as_str(), &device.inventory)),
            );
        }
        let Some(device) = device else {
            return Ok(if matches!(self.section, Section::Wipe) {
                wipe::missing()
            } else {
                plain(StatusCode::NOT_FOUND, "Appareil introuvable\n")
            });
        };
        match self.section {
            Section::DeployChoice => {
                let base = format!("/admin/inventaire/{}", self.id);
                let uefi = linux::supports(&device);
                let mut html = format!(r#"<nav class="page-links"><a href="{base}">Retour à la fiche</a></nav><p>Cible · "#);
                escape(&mut html, if device.hostname.is_empty() { &device.mac } else { &device.hostname });
                html.push_str("</p>");
                html.push_str(&super::presets::system_choices(&base, uefi, uefi && device.arch.as_deref() == Some("amd64"))?);
                Ok(page(ConsoleSection::Devices, "Programmer une installation", &html))
            }
            Section::Install => install_form(db, self.id, &device, can_ansible),
            Section::Wipe => wipe::form(&device, self.id),
            Section::Diagnostics(diagnostics::Route::Start) => diagnostics::form(&device, self.id, account.allows(Permission::Wipe)),
            Section::Advanced(advanced::Route::Form) => advanced::form(db, self.id, &device, can_ansible),
            Section::Detail => detail(db, self.id, &device, account),
            Section::Live => {
                let (summary, history) = inventory::live(db, self.id, &device, account)?;
                Ok(hyper::Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .header("Cache-Control", "no-store")
                    .body(super::bytes(summary + &history))?)
            }
            Section::Status => super::device_settings::badge(db, self.id, &device.status),
            Section::HardwareContext
            | Section::RemoveReservation
            | Section::Command(_)
            | Section::Ansible(_)
            | Section::Diagnostics(_)
            | Section::Advanced(advanced::Route::Review) => Ok(plain(
                StatusCode::METHOD_NOT_ALLOWED,
                "Method not allowed\n",
            )),
        }
    }
}

struct Device {
    mac: String,
    hostname: String,
    domain: Option<String>,
    status: String,
    arch: Option<String>,
    rescue: bool,
    inventory: Value,
}

impl Device {
    fn get(db: &Connection, id: i64) -> rusqlite::Result<Option<Self>> {
        db.query_row(
            "SELECT mac,COALESCE(hostname,''),domain,status,boot_arch,rescue_mode=1,inventory_json FROM machines WHERE id=?",
            [id],
            |row| Ok(Self {
                mac: row.get(0)?, hostname: row.get(1)?, domain: row.get(2)?,
                status: row.get(3)?, arch: row.get(4)?,
                rescue: row.get(5)?,
                inventory: row.get::<_, Option<String>>(6)?
                    .and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default(),
            }),
        ).optional()
    }

    fn disks(&self) -> impl Iterator<Item = (String, String, Value)> {
        // Normalize identities again when reading older saved inventories.
        disk_identity::normalize_inventory(&self.inventory["disks"])
            .into_iter()
            .filter_map(|disk| {
                let name = disk["name"].as_str()?;
                let path = format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name));
                if !preseed::whole_disk(&path) || disk["identity"]["status"] != "valid" {
                    return None;
                }
                let identity = disk["identity"].clone();
                let value = identity["value"].as_str()?.to_owned();
                (value.len() <= 128 && !value.chars().any(char::is_control))
                    .then_some((path, value, identity))
            })
    }

    // Display label only: the option value stays `path:serial`, which the POST handler matches.
    // The report is skipped when two inventory entries claim the same name.
    fn disk_label(&self, path: &str, serial: &str) -> String {
        let mut reports = pxe::array_values(&self.inventory["disks"]).filter(|disk| {
            disk["name"]
                .as_str()
                .is_some_and(|name| name == path || path.strip_prefix("/dev/") == Some(name))
        });
        let report = reports.next().filter(|_| reports.next().is_none());
        let mut parts = vec![path.to_owned()];
        if let Some(report) = report {
            if let Some(size) = report["size_bytes"].as_u64().filter(|size| *size > 0) {
                parts.push(inventory::capacity(Some(size)));
            }
            if let Some(model) = report["model"]
                .as_str()
                .map(str::trim)
                .filter(|model| !model.is_empty())
            {
                parts.push(model.to_owned());
            }
        }
        parts.push(serial.to_owned());
        parts.join(" · ")
    }

    fn serial_target(&self, selected: &str) -> Option<(&str, Value)> {
        let mut candidates = self.disks().filter(|(path, value, proof)| {
            selected == format!("{path}:{value}") && proof["kind"] == "serial"
        });
        let (disk, _, proof) = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let mut reports = crate::pxe::array_values(&self.inventory["disks"]).filter_map(|entry| {
            entry["name"]
                .as_str()
                .filter(|name| *name == disk || disk.strip_prefix("/dev/") == Some(*name))
        });
        let report = reports.next()?;
        reports.next().is_none().then_some((report, proof))
    }
}

fn detail(db: &Connection, id: i64, device: &Device, account: &Account) -> Result<Reply, ErrorBox> {
    let mut output = String::from(r#"<p class="record-meta"><code>"#);
    escape(&mut output, &device.mac);
    output.push_str(r#"</code></p><nav class="device-actions" aria-label="Actions de l’inventaire">"#);
    if account.allows(Permission::Deploy) {
        write!(output, r#"<a class="button" href="/admin/inventaire/{id}/deploy">Programmer une installation</a>"#)?;
    }
    if account.allows(Permission::ActivityRead) {
        write!(output, r#"<a class="button button--quiet" href="/activity?appareil={id}">Activité</a>"#)?;
    }
    output.push_str(r##"<a class="button button--quiet" href="/admin/inventaire">Retour à l’inventaire</a></nav><nav class="device-sections" aria-label="Sur cette fiche"><a href="#suivi">Suivi</a><a href="#materiel">Matériel</a>"##);
    if !device.inventory.is_null() {
        output.push_str(r##"<a href="#stockage">Stockage</a>"##);
    }
    output.push_str(r##"<a href="#diagnostics">Diagnostics</a><a href="#operations">Opérations PXE</a>"##);
    if account.allows(Permission::ActivityRead) {
        output.push_str(r##"<a href="#demarrages">Démarrages</a><a href="#evenements">Événements</a>"##);
    }
    output.push_str(r#"</nav><div class="panel-stack device-detail">"#);
    let (summary, history) = inventory::live(db, id, device, account)?;
    output.push_str(&summary);
    inventory::render(&mut output, device, account.admin)?;
    let reservation: Option<(String, String)> = db.query_row(
        "SELECT address,subnet FROM dhcp_reservations WHERE machine_id=?1", [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    if let Some((address, subnet)) = reservation {
        output.push_str(r#"<section class="panel"><h2>Réservation DHCP</h2><p>"#);
        escape(&mut output, &format!("{address} · réseau {subnet}"));
        output.push_str("</p>");
        if account.allows(Permission::Deploy) {
            write!(output, r#"<form method="post" action="/admin/inventaire/{id}/dhcp-reservation/remove"><button class="button--quiet">Retirer la réservation</button></form>"#)?;
        }
        output.push_str("</section>");
    }
    disk_history::render(db, &mut output, device, account.allows(Permission::Logs))?;
    let title = if device.hostname.is_empty() {
        &device.mac
    } else {
        &device.hostname
    };
    output.push_str(r#"<section class="panel" id="operations"><h2>Opérations PXE</h2><div class="form-actions">"#);
    write!(
        output,
        r#"<a class="button button--danger" href="/admin/inventaire/{id}/wipe-disks">Effacer des disques</a>"#
    )?;
    if device.status == "testing" {
        write!(
            output,
            r#"<form method="post" action="/admin/inventaire/{id}/disktest-cancel"><button class="button--quiet">Annuler le diagnostic</button></form>"#
        )?;
    } else {
        write!(
            output,
            r#"<a class="button button--quiet" href="/admin/inventaire/{id}/disktest">Programmer un diagnostic de disque</a>"#
        )?;
    }
    let mut dialogs = String::new();
    let mut confirm = |route, label, effect, submit| {
        let (trigger, dialog) = confirmation(id, title, route, label, effect, submit);
        output.push_str(&trigger);
        dialogs.push_str(&dialog);
    };
    confirm(
        "reboot",
        "Redémarrer",
        "sera redémarré dès que la commande aura été traitée. Les services qui s’y exécutent et les sessions ouvertes seront interrompus.",
        "Redémarrer l’appareil",
    );
    confirm(
        "shutdown",
        "Arrêter",
        "sera éteint dès que la commande aura été traitée. Les services qui s’y exécutent seront interrompus et l’appareil restera éteint tant que vous ne l’aurez pas rallumé.",
        "Arrêter l’appareil",
    );
    if device.rescue {
        write!(
            output,
            r#"<form method="post" action="/admin/inventaire/{id}/rescue/exit"><button class="button--quiet">Quitter le mode récupération</button></form>"#
        )?;
    } else {
        confirm(
            "rediscover",
            "Redémarrer pour refaire l’inventaire",
            "redémarrera sur l’environnement PXE pour relever de nouveau son matériel. Les services qui s’y exécutent seront interrompus.",
            "Redémarrer l’appareil",
        );
        confirm(
            "rescue",
            "Redémarrer en mode récupération",
            "redémarrera sur l’environnement de récupération PXE. Il y reviendra à chaque démarrage tant que vous n’aurez pas quitté ce mode. Les services qui s’y exécutent seront interrompus.",
            "Redémarrer en mode récupération",
        );
    }
    output.push_str("</div>");
    output.push_str(&dialogs);
    output.push_str("</section>");
    super::device_settings::form(db, id, &mut output)?;
    write!(
        output,
        r#"<details><summary>Supprimer cet appareil</summary>
<form method="post" action="/admin/inventaire/{id}">
<input type="hidden" name="_method" value="DELETE">
<p>La suppression efface la fiche et son historique. Une opération déjà lancée peut continuer sur l’appareil.</p>
<label>Saisissez SUPPRIMER <input name="confirm" required autocomplete="off"></label>
<button class="button--danger">Supprimer l’appareil</button></form></details>"#
    )?;
    device_ansible::form(db, id, &mut output)?;
    output.push_str(&history);
    output.push_str("</div>");
    Ok(page(ConsoleSection::Devices, title, &output))
}

// Power commands queue straight away, so each one opens a dialog that names the device and what
// will happen to it. The `#confirm-…` link falls back to the static `:target` dialog without JavaScript.
fn confirmation(
    id: i64,
    name: &str,
    route: &str,
    label: &str,
    effect: &str,
    submit: &str,
) -> (String, String) {
    let trigger = format!(
        r##"<a class="button button--quiet" href="#confirm-{route}" aria-haspopup="dialog" data-form-open>{label}</a>"##
    );
    let mut dialog = format!(
        r##"<dialog class="account-dialog" id="confirm-{route}" aria-labelledby="confirm-{route}-title">
<form method="post" action="/admin/inventaire/{id}/{route}">
<header class="account-dialog-header"><h2 id="confirm-{route}-title" tabindex="-1" autofocus>{label}&nbsp;?</h2></header>
<div class="account-dialog-body form-stack"><p><strong>"##
    );
    escape(&mut dialog, name);
    write!(
        dialog,
        r##"</strong> {effect}</p></div>
<footer class="account-dialog-actions"><a class="button button--quiet" href="#operations" data-form-close>Annuler</a>
<button type="submit">{submit}</button></footer></form></dialog>"##
    )
    .expect("write to String");
    (trigger, dialog)
}

fn install_form(db: &Connection, id: i64, device: &Device, can_ansible: bool) -> Result<Reply, ErrorBox> {
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(plain(StatusCode::CONFLICT, "Inventaire PXE requis\n"));
    };
    let mut output = format!(
        r#"<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/install">
<div class="field"><label for="install-hostname">Nom d’hôte</label><input id="install-hostname" name="hostname" maxlength="63" required value=""#
    );
    escape(&mut output, &device.hostname);
    output.push_str(r#""></div><div class="field"><label for="install-disk">Disque vérifié</label><select id="install-disk" name="disk" required><option value="">Sélectionner</option>"#);
    for (path, serial, _) in device.disks() {
        output.push_str("<option value=\"");
        escape(&mut output, &format!("{path}:{serial}"));
        output.push_str("\">");
        escape(&mut output, &device.disk_label(&path, &serial));
        output.push_str("</option>");
    }
    output.push_str(r#"</select></div><div class="field"><label for="install-image">Image Debian</label><select id="install-image" name="image" data-deploy-image required><option value="">Sélectionner</option>"#);
    image_options(db, &mut output, arch)?;
    output.push_str(r#"</select></div><div class="field"><label for="install-preset">Modèle Debian</label><select id="install-preset" name="preset" data-deploy-preset required><option value="">Sélectionner</option>"#);
    debian_model_options(db, &mut output, GUIDED)?;
    output.push_str(r#"</select><small><a href="/presets">Gérer les modèles</a></small></div>"#);
    image_recovery(&mut output, "debian")?;
    output.push_str(r#"<div class="field"><label for="install-network">Réseau de l’appareil</label><select id="install-network" name="network_mode"><option value="">Utiliser le modèle</option><option value="dhcp">DHCP automatique</option><option value="static">IPv4 fixe dans Debian</option>"#);
    let reservations = dhcp_server::configured(db)?.is_some();
    if reservations {
        output.push_str(r#"<option value="reservation">Réservation DHCP par PXE Tools</option>"#);
    }
    output.push_str("</select></div>");
    if reservations {
        output.push_str(r#"<div class="field install-dhcp-reservation"><label for="install-reserved-ip">Adresse IPv4 à réserver</label><input id="install-reserved-ip" name="reserved_ip" maxlength="15" autocomplete="off" spellcheck="false" aria-describedby="install-reservation-help" value=""#);
        if let Some(address) = dhcp_server::reserved_address(db, id)? {
            write!(output, "{address}")?;
        }
        output.push_str(r#""><small id="install-reservation-help">Choisissez une adresse libre du réseau, hors de la plage dynamique. Champ vide, PXE Tools reprend l’adresse IPv4 du modèle. Debian utilise DHCP sur la MAC de cet appareil.</small></div>"#);
    }
    output.push_str(r#"
<details><summary>Paramètres IPv4 statiques</summary>
<p><label>Adresse IPv4 <input name="static_ip"></label></p>
<p><label>Préfixe réseau <input name="static_cidr" type="number" min="1" max="32" value="24"></label></p>
<p><label>Passerelle IPv4 <input name="static_gateway"></label></p>
<p><label>DNS IPv4 <input name="static_dns" value=""#);
    let defaults = crate::migrations::dns_list(&Value::String(setting(db, "default_dns")?));
    escape(&mut output, &defaults.join(" "));
    output.push_str(r#""></label></p></details>"#);
    if can_ansible {
        preset_ansible::deployment(db, &mut output)?;
    }
    if device.status == "testing" {
        output.push_str(r#"<label class="check-label"><input type="checkbox" name="after_diagnostic" value="yes" required> Attendre la qualification du disque avant d’autoriser le prochain démarrage PXE</label>"#);
    }
    output.push_str(r#"<label class="check-label"><input type="checkbox" name="confirm" value="yes" required> Confirmer le repartitionnement du disque sélectionné au prochain démarrage PXE</label><div class="form-actions"><button>Programmer l’installation</button></div></form>"#);
    write!(
        output,
        r#"<p><a href="/admin/inventaire/{id}/install/advanced">Ouvrir le configurateur Debian avancé</a></p>"#
    )?;
    Ok(page(
        ConsoleSection::Devices,
        "Installation Debian guidée",
        &output,
    ))
}

#[derive(serde::Deserialize)]
struct Selection {
    hostname: String,
    disk: String,
    image: i64,
    preset: i64,
    confirm: String,
    #[serde(default)]
    replace_image: String,
    #[serde(default)]
    after_diagnostic: String,
    #[serde(default)]
    network_mode: String,
    #[serde(default)]
    reserved_ip: String,
    #[serde(default)]
    static_ip: String,
    #[serde(default)]
    static_cidr: String,
    #[serde(default)]
    static_gateway: String,
    #[serde(default)]
    static_dns: String,
    #[serde(flatten)]
    ansible: preset_ansible::Override,
}

impl Selection {
    fn network(&self, db: &Connection) -> rusqlite::Result<Option<Value>> {
        if matches!(self.network_mode.as_str(), "" | "dhcp" | "reservation") {
            return Ok(Some(json!({"network_mode":"dhcp"})));
        }
        if self.network_mode != "static" {
            return Ok(None);
        }
        let Ok(address) = self.static_ip.trim().parse::<Ipv4Addr>() else {
            return Ok(None);
        };
        let Ok(cidr @ 1..=32) = self.static_cidr.trim().parse::<u8>() else {
            return Ok(None);
        };
        let gateway = match self.static_gateway.trim() {
            "" => None,
            raw => {
                let Ok(gateway) = raw.parse::<Ipv4Addr>() else {
                    return Ok(None);
                };
                Some(gateway)
            }
        };
        let dns = crate::migrations::dns_list(&Value::String(self.static_dns.clone()));
        if dns.iter().any(|value| value.parse::<Ipv4Addr>().is_err()) {
            return Ok(None);
        }
        if !static_pxe_address(db, address, cidr, gateway)? {
            return Ok(None);
        }
        Ok(Some(
            json!({"network_mode":"static", "static_ip":address, "static_cidr":cidr,
            "static_gateway":gateway,"static_dns":dns}),
        ))
    }
}

fn static_ipv4_host(ip: Ipv4Addr, address: Ipv4Addr, cidr: u8) -> bool {
    let ip = u32::from(ip);
    let mask = u32::MAX.checked_shl(32 - u32::from(cidr)).unwrap_or(0);
    let network = u32::from(address) & mask;
    ip & mask == network && (cidr > 30 || (ip != network && ip != (network | !mask)))
}

fn static_pxe_address(
    db: &Connection,
    address: Ipv4Addr,
    cidr: u8,
    gateway: Option<Ipv4Addr>,
) -> rusqlite::Result<bool> {
    let validate = |network: &str, server: Ipv4Addr| {
        let Some((network, mask)) = pxe::parse_subnet(network) else {
            return false;
        };
        static_ipv4_host(address, Ipv4Addr::from(network), mask.count_ones() as u8)
            && address != server
            && static_ipv4_host(address, address, cidr)
            && match gateway {
                Some(gateway) => gateway != address && static_ipv4_host(gateway, address, cidr),
                None => static_ipv4_host(server, address, cidr),
            }
    };
    if let Some(networks) = crate::boot_networks::configured(db)? {
        return Ok(networks
            .iter()
            .any(|item| validate(&item.subnet, item.address)));
    }
    let Ok(server) = setting(db, "pxe_ip")?.parse::<Ipv4Addr>() else {
        return Ok(false);
    };
    Ok(validate(&setting(db, "pxe_subnet")?, server))
}

fn selection(form: &[u8]) -> Option<Selection> {
    let mut fields = serde_json::Map::new();
    for (key, value) in form_urlencoded::parse(form) {
        let value = match key.as_ref() {
            "image" | "preset" => json!(value.parse::<i64>().ok().filter(|id| *id > 0)?),
            "hostname" | "disk" | "confirm" | "replace_image" | "after_diagnostic" | "network_mode" | "static_ip" | "reserved_ip"
            | "static_cidr" | "static_dns" | "static_gateway" => json!(value),
            key if preset_ansible::Override::accepts(key) => json!(value),
            _ => return None,
        };
        if fields.insert(key.into_owned(), value).is_some() {
            return None;
        }
    }
    serde_json::from_value(Value::Object(fields)).ok()
}

fn schedule(path: &Path, id: i64, form: &[u8], username: &str, can_ansible: bool) -> Result<Reply, ErrorBox> {
    let Some(selection) = selection(form) else {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Sélection incomplète\n",
        ));
    };
    let hostname = selection.hostname.trim().to_ascii_lowercase();
    if selection.confirm != "yes"
        || !matches!(selection.after_diagnostic.as_str(), "" | "yes")
        || !valid_hostname(&hostname)
    {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Nom ou confirmation invalide\n",
        ));
    }

    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    };
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(plain(StatusCode::CONFLICT, "Inventaire PXE requis\n"));
    };
    let Some((disk, serial, proof)) = device
        .disks()
        .find(|(path, serial, _)| selection.disk == format!("{path}:{serial}"))
    else {
        return Ok(plain(
            StatusCode::CONFLICT,
            "Le disque sélectionné ne correspond plus à l’inventaire\n",
        ));
    };
    let diagnostic = if selection.after_diagnostic == "yes" && device.status == "testing" {
        active_disk_diagnostic(&tx, id, &disk, &serial, &proof)?
    } else {
        None
    };
    if (selection.after_diagnostic == "yes" && diagnostic.is_none())
        || !schedule_allowed(&tx, id, &device, diagnostic)?
    {
        return Ok(plain(
            StatusCode::CONFLICT,
            "Appareil ou PXE indisponible, ou le disque sélectionné n’est pas couvert par le diagnostic actif\n",
        ));
    }
    let Some((series, version)) = image_version(&tx, selection.image, arch)? else {
        return missing_image("debian", "L’image sélectionnée n’est plus disponible pour cet appareil.");
    };
    if !debian_model_matches(&tx, selection.preset, GUIDED, &series, &version, arch, selection.replace_image == "yes")? {
        return missing_image("debian", "Le modèle ne correspond pas à cette image. Récupérez son image ou choisissez une image de remplacement lorsque celle du modèle est indisponible.");
    }
    let Some(mut snapshot) = crate::migrations::snapshot_for_preset(&tx, selection.preset)? else {
        return Ok(plain(StatusCode::CONFLICT, "Modèle incompatible ou indisponible\n"));
    };
    if !valid_install_account(&snapshot) {
        return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Compte d’installation du modèle invalide\n"));
    }
    let role = snapshot["ansible_role"].as_str();
    let role = role
        .as_deref()
        .map(str::trim)
        .filter(|role| !role.is_empty());
    if role.is_some_and(|role| !valid_playbook(role)) {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Playbook Ansible du modèle invalide\n",
        ));
    }
    let Some(Value::Object(network)) = selection.network(&tx)? else {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Adresse, préfixe ou DNS IPv4 invalides pour le réseau PXE\n",
        ));
    };
    let reservation = if selection.network_mode == "reservation" {
        let Some((link, dhcp)) = dhcp_server::configured(&tx)? else {
            return Ok(plain(StatusCode::CONFLICT, "Activez le serveur DHCP de PXE Tools avant de créer une réservation.\n"));
        };
        let ip = match selection.reserved_ip.trim() {
            "" => {
                let network = &snapshot["network"];
                let primary = crate::migrations::integer(&network["primary"])
                    .and_then(|index| usize::try_from(index).ok()).unwrap_or_default();
                pxe::array_values(&network["interfaces"]).nth(primary)
                    .filter(|interface| interface["mode"] == "static")
                    .and_then(|interface| interface["static"]["ip"].as_str())
                    .or_else(|| snapshot["static_ip"].as_str())
                    .and_then(|address| address.parse().ok())
            }
            entered => entered.parse().ok(),
        };
        let Some(ip) = ip else {
            return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Indiquez l’adresse IPv4 à réserver.\n"));
        };
        if !dhcp.reservable(ip, &link) {
            return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Choisissez une adresse libre du sous-réseau DHCP, hors de la plage dynamique, de la passerelle, des DNS et de l’adresse du serveur.\n"));
        }
        if dhcp_server::used_by_other(&tx, id, &link, ip)?
            || dhcp_server::static_in_use(&tx, Some(id), |address| address == ip)?
        {
            return Ok(plain(StatusCode::CONFLICT, "Cette adresse est déjà réservée ou configurée en IPv4 fixe pour un autre appareil.\n"));
        }
        Some((link, ip))
    } else {
        None
    };
    let advanced: Option<String> = tx.query_row(
        "SELECT advanced_config_json FROM presets WHERE id=?1", [selection.preset], |row| row.get(0),
    )?;
    if let Some(raw) = advanced.filter(|raw| !matches!(raw.as_str(), "" | "{}" | "[]")) {
        snapshot["advanced_config_json"] = json!(raw);
    }
    snapshot["codename"] = json!(series);
    snapshot["version_full"] = json!(version);
    snapshot["hostname"] = json!(hostname);
    if let Some(domain) = device.domain.as_ref() {
        snapshot["domain"] = json!(domain);
    }
    snapshot["system_disk_path"] = json!(disk);
    snapshot["system_disk_identity"] = proof;
    if !selection.network_mode.is_empty() {
        // A single-interface override takes precedence over the saved plan.
        snapshot["network"] = Value::Null;
        snapshot.as_object_mut().expect("installation object").extend(network);
    } else if snapshot["network_mode"] == "static" && !advanced::bind_network(&tx, &device, &mut snapshot["network"])? {
        return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, "Le plan réseau du modèle ne correspond pas à l’inventaire.\n"));
    }
    if let Some((_, ip)) = &reservation {
        for field in ["static_ip", "static_cidr", "static_gateway", "static_dns", "static_netmask"] {
            snapshot[field] = Value::Null;
        }
        snapshot["dhcp_reserved_ip"] = json!(ip);
        snapshot["network"] = json!({"interfaces": [{
            "match_by":"mac", "match":{"mac": device.mac}, "mode":"dhcp"
        }], "primary":0});
    }
    if let Err(reason) = selection.ansible.apply(&tx, &mut snapshot, can_ansible) {
        return Ok(advanced::rejected(StatusCode::UNPROCESSABLE_ENTITY, &reason.to_string()));
    }
    let candidate =
        crate::install::machine(&tx, &device.mac, false)?.ok_or("Missing device for plan")?;
    if let Err(reason) = preseed::validate_plan(&tx, &candidate, &snapshot)? {
        return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, reason));
    }
    if let Some((link, ip)) = &reservation {
        tx.execute(
            "INSERT INTO dhcp_reservations(machine_id,interface,subnet,address) VALUES(?1,?2,?3,?4)
             ON CONFLICT(machine_id) DO UPDATE SET interface=excluded.interface,subnet=excluded.subnet,address=excluded.address",
            params![id, link.interface, link.subnet, ip.to_string()],
        )?;
    } else if selection.network_mode == "dhcp" || snapshot["network_mode"] == "static" {
        tx.execute("DELETE FROM dhcp_reservations WHERE machine_id=?1", [id])?;
    }
    let action = record_plan(
        &tx,
        id,
        username,
        Some(selection.preset),
        snapshot,
        diagnostic,
    )?;
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}")))
}

fn remove_reservation(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if device_operations::busy(&tx, id, false)? {
        return Ok(plain(StatusCode::CONFLICT, "Attendez la fin de l’opération en cours sur cet appareil.\n"));
    }
    tx.execute("DELETE FROM dhcp_reservations WHERE machine_id=?1", [id])?;
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}")))
}

pub(super) fn valid_hostname(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub(super) const DEBIAN_IMAGES: &str =
    "distro='debian' AND codename IN ('bullseye','bookworm','trixie','forky')
     AND extract_method IN ('direct','iso_extract') AND enabled=1 AND status='downloaded'
     AND NULLIF(version_full,'') IS NOT NULL
     AND NOT EXISTS(SELECT 1 FROM init_jobs deletion WHERE deletion.job_type='image:delete:' || os_images.id
                    AND deletion.status IN ('pending','running'))";

fn image_options(db: &Connection, html: &mut String, arch: &str) -> Result<(), ErrorBox> {
    let mut images = db.prepare(&format!(
        "SELECT id,version_full,codename FROM os_images WHERE arch=?1 AND {DEBIAN_IMAGES}
         ORDER BY codename,id DESC"
    ))?;
    let mut rows = images.query([arch])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if !crate::images::downloaded_assets_ready(db, id)? {
            continue;
        }
        let version: String = row.get(1)?;
        let series: String = row.get(2)?;
        write!(html, r#"<option value="{}" data-system="debian" data-version=""#, id)?;
        escape(html, &version);
        html.push_str(r#"" data-series=""#);
        escape(html, &series);
        html.push_str(r#"">"#);
        escape(html, &version);
        html.push_str(" · ");
        escape(html, &series);
        write!(html, " · {arch}</option>")?;
    }
    Ok(())
}

fn debian_model_options(db: &Connection, html: &mut String, models: &str) -> Result<(), ErrorBox> {
    let mut query = db.prepare(&format!(
        "SELECT id,name,COALESCE(version_full,''),COALESCE(codename,'') FROM presets WHERE {models} ORDER BY name,id"
    ))?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        write!(html, r#"<option value="{}" data-system="debian" data-version=""#, row.get::<_, i64>(0)?)?;
        escape(html, &row.get::<_, String>(2)?);
        html.push_str(r#"" data-series=""#);
        escape(html, &row.get::<_, String>(3)?);
        html.push_str(r#"">"#);
        escape(html, &row.get::<_, String>(1)?);
        html.push_str("</option>");
    }
    Ok(())
}

fn debian_model_matches(
    db: &Connection, id: i64, models: &str, series: &str, version: &str, arch: &str, replace: bool,
) -> Result<bool, ErrorBox> {
    let pins: Option<(String, String)> = db.query_row(
        &format!("SELECT COALESCE(codename,''),COALESCE(version_full,'')
                  FROM presets WHERE id=?1 AND {models}"),
        [id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    let Some((pinned_series, pinned_version)) = pins else { return Ok(false) };
    if (pinned_series.is_empty() || pinned_series == series)
        && (pinned_version.is_empty() || pinned_version == version)
    {
        return Ok(true);
    }
    if !replace {
        return Ok(false);
    }
    let mut query = db.prepare(&format!(
        "SELECT id FROM os_images WHERE arch=?1 AND {DEBIAN_IMAGES}
         AND (?2='' OR codename=?2) AND (?3='' OR version_full=?3)"
    ))?;
    let matches = query.query_map(params![arch, pinned_series, pinned_version], |row| row.get(0))?;
    for candidate in matches {
        if crate::images::downloaded_assets_ready(db, candidate?)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn image_catalog_link(system: &str) -> String {
    let tab = match system {
        "rhel" => "rhel9",
        system if crate::deployment_model::system(system).is_some() => system,
        _ => "",
    };
    if tab.is_empty() {
        super::images::CATALOG.into()
    } else {
        format!("{}#catalog-panel-{tab}", super::images::CATALOG)
    }
}

fn image_recovery(html: &mut String, system: &str) -> std::fmt::Result {
    write!(html, r#"<div class="deploy-media-notice" data-deploy-media-notice hidden>
<p role="status" data-deploy-media-message></p>
<a data-deploy-media-link href="{}">Récupérer l’image dans le catalogue</a>
<label class="check-label" data-deploy-replace hidden><input type="checkbox" name="replace_image" value="yes" disabled>
Utiliser une autre image pour cette installation</label></div>"#, image_catalog_link(system))
}

fn missing_image(system: &str, message: &str) -> Result<Reply, ErrorBox> {
    let mut html = String::from(r#"<section class="panel panel--form" role="alert"><p>"#);
    escape(&mut html, message);
    write!(html, r#"</p><div class="form-actions"><a class="button button--quiet" href="{}">Ouvrir le catalogue des images</a></div></section>"#, image_catalog_link(system))?;
    let mut reply = page(ConsoleSection::Devices, "Image d’installation indisponible", &html);
    *reply.status_mut() = StatusCode::CONFLICT;
    Ok(reply)
}

fn image_version(db: &Connection, id: i64, arch: &str) -> Result<Option<(String, String)>, ErrorBox> {
    let image = db.query_row(
        &format!("SELECT codename,version_full FROM os_images WHERE id=?1 AND arch=?2 AND {DEBIAN_IMAGES}"),
        params![id, arch],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    if image.is_some() && crate::images::downloaded_assets_ready(db, id)? {
        Ok(image)
    } else {
        Ok(None)
    }
}

fn valid_install_account(config: &Value) -> bool {
    let hash = config["admin_user_pwhash"].as_str().unwrap_or_default();
    let keys = config["admin_user_pubkeys"].as_str().unwrap_or_default();
    config["admin_user_login"].as_str().is_some_and(preseed::technical_account)
        && if hash.is_empty() {
            !keys.trim().is_empty() && keys.lines().filter(|key| !key.trim().is_empty())
                .all(|key| preseed::public_key(key.trim()))
        } else {
            hash.starts_with("$6$") && preseed::sanitized_hash(hash).is_some()
        }
}

fn active_disk_diagnostic(
    db: &Connection,
    id: i64,
    path: &str,
    serial: &str,
    proof: &Value,
) -> rusqlite::Result<Option<(i64, i64)>> {
    if proof["kind"] != "serial" {
        return Ok(None);
    }
    let active: Option<(i64, i64, String)> = db
        .query_row(
            "SELECT t.id,a.id,t.jobs_json FROM disk_tests t
             JOIN actions a ON a.id=t.action_id AND a.machine_id=t.machine_id
             WHERE t.machine_id=?1 AND t.job_status IN ('pending','running')
             AND a.type='disktest' AND a.status IN ('pending','running')
             ORDER BY t.id DESC LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((test, action, raw)) = active else {
        return Ok(None);
    };
    let jobs: Value = serde_json::from_str(&raw).unwrap_or_default();
    let matches_disk = pxe::array_values(&jobs).any(|job| {
        job["disk"]
            .as_str()
            .is_some_and(|disk| disk == path || path.strip_prefix("/dev/") == Some(disk))
            && pxe::disk_test::job_serial(job).as_deref() == Some(serial)
    });
    Ok(matches_disk.then_some((test, action)))
}

fn schedule_allowed(
    db: &Connection,
    id: i64,
    device: &Device,
    diagnostic: Option<(i64, i64)>,
) -> rusqlite::Result<bool> {
    let refreshing: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type='bootstrap:auto_refresh_catalog_v2' AND status='running')",
        [], |row| row.get(0),
    )?;
    Ok(setting(db, "pxe_enabled")? == "on"
        && !refreshing
        && !device.rescue
        && !device_operations::busy_except_diagnostic(db, id, false, diagnostic)?
        && (diagnostic.is_some()
            || matches!(
                device.status.as_str(),
                "discovered" | "tested" | "wiped" | "installed" | "provisioned"
            )))
}

fn record_plan(
    tx: &Transaction<'_>,
    id: i64,
    username: &str,
    preset: Option<i64>,
    mut snapshot: Value,
    diagnostic: Option<(i64, i64)>,
) -> Result<i64, ErrorBox> {
    windows::revoke(tx, id)?;
    let token = crate::random_hex::<32>()?;
    tx.execute("INSERT INTO actions(machine_id,type,status,token,created_by) VALUES(?,'install_only','pending',?,?)",
               params![id, token, username])?;
    let action = tx.last_insert_rowid();
    approved_sources::bind(tx, action, id, &mut snapshot)?;
    snapshot["_pending_action_id"] = json!(action);
    if let Some((test, _)) = diagnostic {
        snapshot["wake_now"] = json!(true);
        tx.execute(
            "UPDATE disk_tests SET post_action=CASE WHEN in_session=1 THEN 'wait' ELSE 'poweroff' END WHERE id=?1",
            [test],
        )?;
    }
    let hostname = snapshot["hostname"]
        .as_str()
        .ok_or("A validated hostname is required")?;
    let state = if diagnostic.is_some() {
        "testing"
    } else {
        "configured"
    };
    tx.execute("UPDATE machines SET status=?1,hostname=?2,install_config_json=?3,preset_id=?4,next_action=NULL WHERE id=?5",
               params![state, hostname, snapshot.to_string(), preset, id])?;
    if preset.is_some() {
        tx.execute(
            "INSERT INTO init_jobs(job_type,status) VALUES(?,'pending'),('bootstrap:render_templates','pending')",
            [format!("action:render_postboot:{action}")],
        )?;
    } else {
        pxe::enqueue_menus(tx)?;
    }
    tx.execute(
        "INSERT INTO machine_events(machine_id,level,message,action_id) VALUES(?1,'action',?2,?3)",
        params![id, if diagnostic.is_some() {
            "Installation programmée après qualification du disque, au prochain démarrage PXE manuel."
        } else {
            "Installation programmée au prochain démarrage PXE."
        }, action],
    )?;
    Ok(action)
}

fn review_fingerprint(plan: Value) -> Result<String, ErrorBox> {
    Ok(Sha256::digest(serde_json::to_vec(&plan)?)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn record_reinstall(
    tx: &Transaction<'_>,
    id: i64,
    username: &str,
    preset: i64,
    mut snapshot: Value,
    current_status: &str,
    wipe: &[Value],
) -> Result<i64, ErrorBox> {
    let token = crate::random_hex::<32>()?;
    tx.execute(
        "INSERT INTO actions(machine_id,type,status,token,created_by)
                VALUES(?1,'reinstall','pending',?2,?3)",
        params![id, token, username],
    )?;
    let action = tx.last_insert_rowid();
    approved_sources::bind(tx, action, id, &mut snapshot)?;
    snapshot["_pending_action_id"] = json!(action);
    let chain = json!({"hostname":snapshot["hostname"],"domain":snapshot["domain"],"install_config":snapshot});
    wipe::track(tx, id, action, wipe, "reboot", Some(&chain))?;
    pxe::set_machine_status(tx, id, current_status, "wiping")?;
    tx.execute(
        "UPDATE machines SET preset_id=?2,next_action=NULL WHERE id=?1",
        params![id, preset],
    )?;
    tx.execute(
        "INSERT INTO init_jobs(job_type,status) VALUES(?1,'pending')",
        [format!("action:render_postboot:{action}")],
    )?;
    pxe::log_event(
        tx,
        id,
        "action",
        "Effacement et installation programmés au prochain démarrage PXE.",
        None,
        Some(action),
    )?;
    Ok(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(inventory: Value) -> Device {
        Device {
            mac: "02:00:00:00:00:01".into(),
            hostname: "srv-demo.invalid".into(),
            domain: None,
            status: "discovered".into(),
            arch: Some("amd64".into()),
            rescue: false,
            inventory,
        }
    }

    #[test]
    fn disk_label_adds_capacity_and_model_when_the_inventory_knows_them() {
        let device = device(json!({"disks": [
            {"name": "/dev/nvme0n1", "size_bytes": 512110190592_u64, "model": " DEMO NVMe ", "serial": "S1"},
            {"name": "sda", "size_bytes": 256060514304_u64, "model": "  ", "serial": "S2"},
            {"name": "/dev/sdb", "model": "Sans taille", "serial": "S3"},
            {"name": "/dev/sdc", "serial": "S4"},
        ]}));
        assert_eq!(
            device.disk_label("/dev/nvme0n1", "S1"),
            "/dev/nvme0n1 · 476,9 Gio · DEMO NVMe · S1"
        );
        assert_eq!(
            device.disk_label("/dev/sda", "S2"),
            "/dev/sda · 238,5 Gio · S2"
        );
        assert_eq!(
            device.disk_label("/dev/sdb", "S3"),
            "/dev/sdb · Sans taille · S3"
        );
        assert_eq!(device.disk_label("/dev/sdc", "S4"), "/dev/sdc · S4");
        assert_eq!(device.disk_label("/dev/sdz", "S5"), "/dev/sdz · S5");
    }

    #[test]
    fn disk_label_skips_details_when_two_entries_share_a_name() {
        let device = device(json!({"disks": [
            {"name": "/dev/sda", "size_bytes": 1_000_000_000_u64, "model": "A", "serial": "S1"},
            {"name": "sda", "size_bytes": 2_000_000_000_u64, "model": "B", "serial": "S2"},
        ]}));
        assert_eq!(device.disk_label("/dev/sda", "S1"), "/dev/sda · S1");
    }

    #[test]
    fn install_form_keeps_the_posted_disk_value_and_escapes_the_label() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        let device = device(json!({"disks": [
            {"name": "/dev/sda", "size_bytes": 1000204886016_u64, "model": "<b>X</b> & \"Q\"", "serial": "S1"},
        ]}));
        let reply = install_form(&db, 7, &device, false).unwrap();
        let body = futures_util::FutureExt::now_or_never(http_body_util::BodyExt::collect(
            reply.into_body(),
        ))
        .expect("complete body")
        .unwrap()
        .to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains(
            r#"<option value="/dev/sda:S1">/dev/sda · 931,5 Gio · &lt;b&gt;X&lt;/b&gt; &amp; &quot;Q&quot; · S1</option>"#
        ));
    }

    #[test]
    fn confirmation_names_the_device_and_posts_to_the_confirmed_route() {
        let (trigger, dialog) = confirmation(
            7,
            "<srv>&",
            "reboot",
            "Redémarrer",
            "sera redémarré.",
            "Redémarrer l’appareil",
        );
        assert!(
            trigger.contains(r##"href="#confirm-reboot""##) && trigger.contains("data-form-open")
        );
        assert!(dialog.contains(r#"id="confirm-reboot""#));
        assert!(dialog.contains(r#"<form method="post" action="/admin/inventaire/7/reboot">"#));
        assert!(dialog.contains("<strong>&lt;srv&gt;&amp;</strong> sera redémarré."));
        assert!(dialog.contains(
            r##"<a class="button button--quiet" href="#operations" data-form-close>Annuler</a>"##
        ));
        assert!(dialog.contains(r#"<button type="submit">Redémarrer l’appareil</button>"#));
    }
}
