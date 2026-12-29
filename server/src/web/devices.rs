// SPDX-License-Identifier: AGPL-3.0-only

mod advanced;
pub(super) mod approved_sources;
pub(super) mod bulk;
#[cfg(test)]
mod cancel_tests;
#[cfg(test)]
mod close_tests;
pub(super) mod diagnostics;
pub(super) mod command_status;
pub(super) mod disk_history;
mod inventory;
pub(super) use inventory::planned_access;
mod manual;
mod model;
mod network;
mod overrides;
pub(super) mod readiness;
mod recipe;
mod refusal;
mod saved;
#[cfg(test)]
mod refusal_tests;
#[cfg(test)]
mod install_tests;
#[cfg(test)]
mod readiness_tests;
pub(super) mod deployment;
pub(super) mod linux;
pub(super) mod systems;
pub(super) mod windows;
pub(super) mod removal;
pub(super) mod scheduling;
pub(super) mod wipe;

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
    ui::{copy_word, page, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{ansible_hosts, connect, dhcp_server, disk_identity, preseed, pxe, setting};
use overrides::Overrides;
use saved::Saved;
pub(super) use refusal::{Draft, Refusal, DISK_CHANGED};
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
    if let Some(name) = hostname.as_deref() {
        let db = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        if ansible_hosts::names_other_hosts(&db, name)? {
            return Ok(plain(StatusCode::UNPROCESSABLE_ENTITY, ansible_hosts::RULE));
        }
    }
    Ok(match add(path, &mac, hostname.as_deref())? {
        Some(id) => redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}")),
        None => plain(
            StatusCode::CONFLICT,
            "Cette adresse MAC est déjà enregistrée\n",
        ),
    })
}

// Rend `None` quand l’adresse appartient déjà à un appareil.
pub(super) fn add(
    path: &Path,
    mac: &str,
    hostname: Option<&str>,
) -> Result<Option<i64>, ErrorBox> {
    let db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    Ok(insert(&db, mac, hostname)?)
}

pub(super) fn insert(
    db: &Connection,
    mac: &str,
    hostname: Option<&str>,
) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "INSERT INTO machines(mac,hostname,status) VALUES(?1,?2,'discovered')
         ON CONFLICT(mac) DO NOTHING RETURNING id",
        params![mac, hostname],
        |row| row.get(0),
    )
    .optional()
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
    Partition,
    Model,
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
        "install/partition" => Section::Partition,
        "install/model" => Section::Model,
        "install-preview" => Section::Advanced(advanced::Route::Review),
        "disktest" => Section::Diagnostics(diagnostics::Route::Start),
        "wipe" | "wipe-disks" => Section::Wipe,
        "disktest-cancel" => Section::Diagnostics(diagnostics::Route::Cancel),
        "disktest-post-action" => Section::Diagnostics(diagnostics::Route::After),
        "disktest-repair" => Section::Diagnostics(diagnostics::Route::Repair),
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
            Section::DeployChoice
            | Section::Install
            | Section::RemoveReservation
            | Section::Partition
            | Section::Advanced(_) => Deploy,
            Section::Model => PresetsEdit,
            Section::Command(Operation::Rescue | Operation::ExitRescue) => Admin,
            Section::Command(_) => Power,
            Section::Ansible(_) => Ansible,
            Section::Wipe => Wipe,
            Section::Diagnostics(diagnostics::Route::Start)
                if form.is_some_and(diagnostics::writes) =>
            {
                Wipe
            }
            Section::Diagnostics(diagnostics::Route::Repair) => Wipe,
            Section::Diagnostics(_) => Disks,
        }
    }

    pub(super) fn lists_systems(&self) -> bool {
        matches!(self.section, Section::DeployChoice)
    }

    pub(super) fn form_limit(&self, method: &hyper::Method) -> Option<usize> {
        match (&self.section, method) {
            (Section::Diagnostics(diagnostics::Route::Start), &hyper::Method::POST) => Some(24 * 1024),
            // SSH keys, key addresses and playbook variables, once URL encoded.
            (
                Section::Install | Section::Advanced(_) | Section::Model,
                &hyper::Method::POST,
            ) => Some(96 * 1024),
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
        library: Option<&systems::Library>,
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
                    let destructive = account.allows(Permission::Wipe);
                    diagnostics::submit(route, path, self.id, form, username, destructive)
                }
                Section::Advanced(route) => advanced::submit(route, path, self.id, form, username, can_ansible),
                Section::Command(operation) => operation.run(path, self.id, form),
                Section::Model => model::save(path, self.id, form),
                Section::Ansible(action) => action.run(path, self.id, form),
                Section::Live
                | Section::DeployChoice
                | Section::Partition
                | Section::HardwareContext => Ok(plain(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "Méthode non autorisée\n",
                )),
                Section::Detail | Section::Status => match super::device_settings::update(
                    path,
                    self.id,
                    method,
                    form,
                    matches!(self.section, Section::Status),
                )? {
                    Ok(reply) => Ok(reply),
                    Err(refusal) => match Device::get(db, self.id)? {
                        Some(device) => detail(db, self.id, &device, account, &Draft::new(form, refusal)),
                        None => Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n")),
                    },
                },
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
            Section::DeployChoice => match library {
                Some(library) => systems::choose(db, self.id, &device, library),
                None => Err("The image folders are required to list the systems".into()),
            },
            Section::Install => install_form(db, self.id, &device, can_ansible),
            Section::Wipe => wipe::form(&device, self.id),
            Section::Diagnostics(diagnostics::Route::Start) => diagnostics::form(&device, self.id, account.allows(Permission::Wipe), &Draft::default()),
            Section::Advanced(advanced::Route::Form) => advanced::form(db, self.id, &device, can_ansible, &Draft::default()),
            Section::Partition => manual::form(db, self.id, &device, can_ansible, &Draft::default()),
            Section::Model => model::form(db, self.id, &device, &Draft::default()),
            Section::Detail => detail(db, self.id, &device, account, &Draft::default()),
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
                "Méthode non autorisée\n",
            )),
        }
    }
}

pub(super) struct Device {
    mac: String,
    hostname: String,
    pub(super) domain: Option<String>,
    pub(super) status: String,
    pub(super) arch: Option<String>,
    pub(super) rescue: bool,
    pub(super) inventory: Value,
}

impl Device {
    pub(super) fn get(db: &Connection, id: i64) -> rusqlite::Result<Option<Self>> {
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

    fn name(&self) -> &str {
        if self.hostname.is_empty() {
            &self.mac
        } else {
            &self.hostname
        }
    }

    pub(super) fn disks(&self) -> impl Iterator<Item = (String, String, Value)> {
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

    // Un modèle peut exiger un numéro de série : les autres identités n’y répondent pas.
    fn serial_disks(&self) -> impl Iterator<Item = (String, String)> {
        self.disks()
            .filter(|(_, _, identity)| identity["kind"] == "serial")
            .map(|(path, serial, _)| (path, serial))
    }

    // Les disques qu’un installateur Linux ou Windows peut viser : chemin, identité, et sa nature,
    // vide pour un numéro de série, sinon `wwid` ou `single`.
    fn install_disks(&self) -> impl Iterator<Item = (String, String, String)> + '_ {
        self.disks().filter_map(|(path, value, proof)| {
            let kind = match proof["kind"].as_str()? {
                "serial" => "",
                kind => kind,
            };
            value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                .then(|| (path, value.clone(), kind.to_owned()))
        })
    }

    // Ce que lit l’utilisateur à la place de l’identité : la taille d’un disque seul n’en dit rien.
    fn identity_label<'a>(&self, value: &'a str) -> &'a str {
        let alone = self.disks().any(|(_, found, proof)| {
            found == value && proof["kind"] == disk_identity::SOLE_DISK
        });
        if alone {
            "sans identifiant, seul disque de la machine"
        } else {
            value
        }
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
        parts.push(self.identity_label(serial).to_owned());
        parts.join(" · ")
    }

    fn target(&self, selected: &str) -> Option<(&str, Value)> {
        let mut candidates = self
            .disks()
            .filter(|(path, value, _)| selected == format!("{path}:{value}"));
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

fn detail(db: &Connection, id: i64, device: &Device, account: &Account, draft: &Draft) -> Result<Reply, ErrorBox> {
    let mut output = String::new();
    draft.unsaved_notice(&mut output);
    output.push_str(r#"<p class="record-meta"><code>"#);
    escape(&mut output, &device.mac);
    output.push_str(r#"</code></p><nav class="device-actions" aria-label="Actions de l’inventaire">"#);
    if account.allows(Permission::Deploy) {
        write!(output, r#"<a class="button" href="/admin/inventaire/{id}/deploy">Programmer une installation</a>"#)?;
    }
    if account.allows(Permission::ActivityRead) {
        write!(output, r#"<a class="button button--quiet" href="/activity?appareil={id}">Activité</a>"#)?;
    }
    if account.allows(Permission::PresetsEdit) && model::reusable(&inventory::planned(db, id)?) {
        write!(output, r#"<a class="button button--quiet" href="/admin/inventaire/{id}/install/model">Enregistrer comme modèle</a>"#)?;
    }
    let access = inventory::access(db, id)?;
    output.push_str(r##"<a class="button button--quiet" href="/admin/inventaire">Retour à l’inventaire</a></nav><nav class="device-sections" aria-label="Sur cette fiche"><a href="#suivi">Suivi</a>"##);
    if !access.is_empty() {
        output.push_str(r##"<a href="#acces">Accès</a>"##);
    }
    output.push_str(r##"<a href="#materiel">Matériel</a>"##);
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
    output.push_str(&access);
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
    let repair = account.allows(Permission::Wipe).then_some(id);
    disk_history::render(db, &mut output, device, account.allows(Permission::Logs), repair)?;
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
    super::device_settings::form(db, id, &mut output, draft)?;
    write!(
        output,
        r#"<details><summary>Supprimer cet appareil</summary>
<form method="post" action="/admin/inventaire/{id}">
<input type="hidden" name="_method" value="DELETE">
<p>La suppression efface la fiche et son historique. Une opération déjà lancée peut continuer sur l’appareil.</p>
<div class="field"><label for="delete-confirm">Saisissez {}</label>
<input id="delete-confirm" name="confirm" required autocomplete="off"></div>
<button class="button--danger">Supprimer l’appareil</button></form></details>"#,
        copy_word("SUPPRIMER")
    )?;
    device_ansible::form(db, id, &mut output)?;
    output.push_str(&history);
    output.push_str("</div>");
    let mut reply = page(ConsoleSection::Devices, title, &output);
    *reply.status_mut() = draft.status();
    Ok(reply)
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

// Un test en cours ne bloque pas : l’installation peut attendre sa fin.
pub(super) fn install_blockers(
    db: &Connection,
    id: i64,
    device: &Device,
) -> rusqlite::Result<Vec<readiness::Blocker>> {
    let diagnostic = if device.status == "testing" {
        active_diagnostic(db, id)?.map(|(test, action, _)| (test, action))
    } else {
        None
    };
    let mut blockers = readiness::device(db, id, device, diagnostic)?;
    if !matches!(device.arch.as_deref(), Some("amd64" | "arm64")) {
        blockers.push(readiness::architecture(id));
    }
    if device.disks().next().is_none() {
        blockers.push(readiness::disk(id));
    }
    Ok(blockers)
}

fn install_form(db: &Connection, id: i64, device: &Device, can_ansible: bool) -> Result<Reply, ErrorBox> {
    install_form_with(db, id, device, can_ansible, &Draft::default())
}

fn install_form_with(
    db: &Connection,
    id: i64,
    device: &Device,
    can_ansible: bool,
    draft: &Draft,
) -> Result<Reply, ErrorBox> {
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(readiness::refused(id, &[readiness::architecture(id)])?);
    };
    let saved = Saved::get(db, id)?.filter(Saved::guided);
    let prefilled;
    let draft = match &saved {
        Some(saved) if draft.first_opening() => {
            prefilled = saved.prefill(db, device, arch)?;
            &prefilled
        }
        _ => draft,
    };
    let mut blockers = install_blockers(db, id, device)?;
    let mut images = String::new();
    image_options(db, &mut images, arch)?;
    draft.select(&mut images, "image");
    if images.is_empty() {
        blockers.push(readiness::debian_image(arch));
    }
    let mut models = saved.as_ref().map(Saved::option).unwrap_or_default();
    debian_model_options(db, &mut models, GUIDED, |_, _| Ok(()))?;
    draft.select(&mut models, "preset");
    if models.is_empty() {
        blockers.push(readiness::debian_model(true));
    }
    let mut output = format!(
        r#"<nav class="page-links"><a href="/admin/inventaire/{id}/deploy">Changer de système</a></nav>"#
    );
    readiness::notice(&mut output, &blockers)?;
    draft.notice(&mut output);
    write!(
        output,
        r#"
<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/install">
<div class="field"><label for="install-hostname">Nom d’hôte</label><input id="install-hostname" name="hostname" maxlength="63" autocapitalize="none" spellcheck="false"{} required value=""#,
        draft.attributes("hostname", "install-hostname-help")
    )?;
    escape(&mut output, draft.value("hostname", &device.hostname));
    output.push_str(r#"">"#);
    draft.problem(&mut output, "hostname");
    output.push_str(r#"<small id="install-hostname-help">Lettres sans accent, chiffres et tirets. Exemple : srv-web-01</small></div>"#);
    overrides::domain_field(&mut output, draft, device.domain.as_deref().unwrap_or_default())?;
    write!(
        output,
        r#"
<div class="field"><label for="install-disk">Disque cible</label><select id="install-disk" name="disk" data-erase-disk{} required><option value="">Sélectionner</option>"#,
        draft.attributes("disk", "install-disk-help")
    )?;
    for (path, serial, _) in device.disks() {
        output.push_str("<option value=\"");
        escape(&mut output, &format!("{path}:{serial}"));
        output.push_str("\">");
        escape(&mut output, &device.disk_label(&path, &serial));
        output.push_str("</option>");
    }
    draft.select(&mut output, "disk");
    output.push_str("</select>");
    draft.problem(&mut output, "disk");
    write!(
        output,
        r#"<small id="install-disk-help">Le disque est reconnu par son numéro de série ou son WWID, relevé pendant l’inventaire. Sans l’un ni l’autre, il doit être le seul de la machine.</small></div>
<div class="field"><label for="install-image">Image Debian</label><select id="install-image" name="image" data-deploy-image{} required><option value="">Sélectionner</option>{images}</select>"#,
        draft.attributes("image", "")
    )?;
    draft.problem(&mut output, "image");
    write!(
        output,
        r#"</div>
<div class="field"><label for="install-preset">Modèle Debian</label><select id="install-preset" name="preset" data-deploy-preset{} required><option value="">Sélectionner</option>{models}</select>"#,
        draft.attributes("preset", "")
    )?;
    draft.problem(&mut output, "preset");
    if saved.is_some() {
        output.push_str(saved::HELP);
    }
    output.push_str(r#"<small><a href="/presets">Gérer les modèles</a></small></div>"#);
    image_recovery(&mut output, "debian")?;
    // The override of this installation may open root for a model that keeps it closed.
    let root = match draft.value("root_login_mode", "") {
        "enabled" => true,
        "disabled" => false,
        _ => models.contains(r#" data-root="yes""#),
    };
    root_password_fields(&mut output, draft, root)?;
    let reservations = dhcp_server::configured(db)?.is_some();
    let mut modes = String::from(r#"<option value="">Utiliser le modèle</option><option value="dhcp">DHCP automatique</option><option value="static">IPv4 fixe dans Debian</option>"#);
    if reservations {
        modes.push_str(r#"<option value="reservation">Réservation DHCP par TWT Deploy</option>"#);
    }
    draft.select(&mut modes, "network_mode");
    write!(
        output,
        r#"<div class="field"><label for="install-network">Réseau de l’appareil</label><select id="install-network" name="network_mode"{}>{modes}</select>"#,
        draft.attributes("network_mode", "")
    )?;
    draft.problem(&mut output, "network_mode");
    output.push_str("</div>");
    if reservations {
        let reserved = dhcp_server::reserved_address(db, id)?.map(|address| address.to_string());
        write!(
            output,
            r#"<div class="field install-dhcp-reservation"><label for="install-reserved-ip">Adresse IPv4 à réserver</label><input id="install-reserved-ip" name="reserved_ip" maxlength="15" autocomplete="off" spellcheck="false"{} value=""#,
            draft.attributes("reserved_ip", "install-reservation-help")
        )?;
        escape(
            &mut output,
            draft.value("reserved_ip", reserved.as_deref().unwrap_or_default()),
        );
        output.push_str(r#"">"#);
        draft.problem(&mut output, "reserved_ip");
        output.push_str(r#"<small id="install-reservation-help">Choisissez une adresse libre du réseau, hors de la plage dynamique. Champ vide, TWT Deploy reprend l’adresse IPv4 du modèle. Debian utilise DHCP sur la MAC de cet appareil.</small></div>"#);
    }
    let open = if draft.value("network_mode", "") == "static" { " open" } else { "" };
    write!(output, r#"
<details{open}><summary>Paramètres IPv4 statiques</summary>"#)?;
    let servers = crate::migrations::dns_list(&Value::String(setting(db, "default_dns")?)).join(" ");
    for (field, label, kind, default) in [
        ("static_ip", "Adresse IPv4", "", ""),
        ("static_cidr", "Préfixe réseau", r#" type="number" min="1" max="32""#, "24"),
        ("static_gateway", "Passerelle IPv4", "", ""),
        ("static_dns", "DNS IPv4", "", servers.as_str()),
    ] {
        write!(output, r#"
<p><label>{label} <input name="{field}" value=""#)?;
        escape(&mut output, draft.value(field, default));
        write!(output, r#""{kind}{}></label>"#, draft.attributes(field, ""))?;
        draft.problem(&mut output, field);
        output.push_str("</p>");
    }
    output.push_str("</details>");
    overrides::fields(&mut output, draft, true, false)?;
    if can_ansible {
        preset_ansible::deployment(db, &mut output, |field| draft.value(field, ""))?;
    }
    if device.status == "testing" {
        output.push_str(r#"<label class="check-label"><input type="checkbox" name="after_diagnostic" value="yes" required> Attendre la qualification du disque avant d’autoriser le prochain démarrage PXE</label>"#);
    }
    start_now_choice(&mut output, draft, if device.status == "testing" {
        "Démarrer maintenant : redémarrer vers l’installation dès que le diagnostic réussit"
    } else {
        "Démarrer maintenant : redémarrer l’appareil, ou le réveiller par le réseau"
    });
    erasure_consent(&mut output, device, "du disque cible", draft);
    write!(
        output,
        r#"<div class="form-actions"><button class="button--danger"{}>Programmer l’installation</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>
<p><a href="/admin/inventaire/{id}/install/advanced">Ouvrir le configurateur Debian avancé</a> · <a href="/admin/inventaire/{id}/install/partition">Partitionner à la main</a></p>"#,
        readiness::disabled(&blockers)
    )?;
    let mut reply = page(
        ConsoleSection::Devices,
        "Installation Debian guidée",
        &output,
    );
    *reply.status_mut() = draft.status();
    Ok(reply)
}

fn start_now_choice(html: &mut String, draft: &Draft, label: &str) {
    let checked = if draft.keeps_checked("start_now") { " checked" } else { "" };
    html.push_str(r#"<label class="check-label"><input type="checkbox" name="start_now" value="yes""#);
    html.push_str(checked);
    html.push('>');
    html.push_str(label);
    html.push_str("</label>");
}

// Neither field ever carries a value: a refused password is typed again.
fn root_password_fields(html: &mut String, draft: &Draft, open: bool) -> std::fmt::Result {
    let closed = if open { "" } else { " hidden disabled" };
    write!(html, r#"<fieldset class="form-stack" data-root-password{closed}><legend>Compte root</legend>"#)?;
    for (name, label, help) in [
        ("root_password", "Mot de passe root", "root-password-help"),
        ("root_password_confirm", "Confirmer le mot de passe root", ""),
    ] {
        write!(
            html,
            r#"<div class="field"><label for="{name}">{label}</label><input id="{name}" name="{name}" type="password" autocomplete="new-password" maxlength="128"{}>"#,
            draft.attributes(name, help)
        )?;
        draft.problem(html, name);
        if !help.is_empty() {
            write!(html, r#"<small id="{help}">Demandé quand l’installation autorise root : 12 à 128 caractères. Il ne sera plus affiché.</small>"#)?;
        }
        html.push_str("</div>");
    }
    html.push_str("</fieldset>");
    Ok(())
}

// A password typed for this installation: 12 to 128 characters, confirmed, hashed.
fn typed_password_hash(
    password: &str,
    confirmation: &str,
    [field, confirm_field]: [&'static str; 2],
    rule: &'static str,
) -> Result<Result<String, Refusal>, ErrorBox> {
    if !(12..=128).contains(&password.len()) || password.chars().any(char::is_control) {
        return Ok(Err(Refusal::invalid(field, rule)));
    }
    if password != confirmation {
        return Ok(Err(Refusal::invalid(confirm_field, "Les deux mots de passe sont différents.")));
    }
    Ok(Ok(preseed::hash_installation_password(password)?))
}

// Root opens only with the password typed for this installation, never with one the device already had.
fn root_password_hash(
    snapshot: &Value,
    password: &str,
    confirmation: &str,
) -> Result<Result<Option<String>, Refusal>, ErrorBox> {
    if snapshot["root_login_mode"] == "disabled" {
        return Ok(Ok(None));
    }
    Ok(typed_password_hash(
        password,
        confirmation,
        ["root_password", "root_password_confirm"],
        "Cette installation autorise root : saisissez un mot de passe root de 12 à 128 caractères.",
    )?
    .map(Some))
}

// Installing always replaces the partition table, so the consent states the loss, not the method.
fn erasure_consent(html: &mut String, device: &Device, target: &str, draft: &Draft) {
    html.push_str(r#"<div class="field"><label class="check-label"><input type="checkbox" name="confirm" value="yes""#);
    html.push_str(&draft.attributes("confirm", ""));
    html.push_str(r#" required><span>Toutes les données <span data-erase-target>"#);
    html.push_str(target);
    html.push_str("</span> sur <strong>");
    escape(html, device.name());
    html.push_str("</strong> seront effacées au prochain démarrage PXE</span></label>");
    draft.problem(html, "confirm");
    html.push_str("</div>");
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
    start_now: String,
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
    #[serde(default)]
    root_password: String,
    #[serde(default)]
    root_password_confirm: String,
    #[serde(flatten)]
    ansible: preset_ansible::Override,
    #[serde(skip)]
    overrides: Overrides,
}

impl Selection {
    fn network(&self, db: &Connection) -> rusqlite::Result<Result<Value, Refusal>> {
        if matches!(self.network_mode.as_str(), "" | "dhcp" | "reservation") {
            return Ok(Ok(json!({"network_mode":"dhcp"})));
        }
        if self.network_mode != "static" {
            return Ok(Err(Refusal::invalid("network_mode", "Choisissez un mode réseau de la liste.")));
        }
        let Ok(address) = self.static_ip.trim().parse::<Ipv4Addr>() else {
            return Ok(Err(Refusal::invalid("static_ip", "Indiquez une adresse IPv4, par exemple 192.0.2.80.")));
        };
        let Ok(cidr @ 1..=32) = self.static_cidr.trim().parse::<u8>() else {
            return Ok(Err(Refusal::invalid("static_cidr", "Indiquez un préfixe réseau entre 1 et 32.")));
        };
        let gateway = match self.static_gateway.trim() {
            "" => None,
            raw => {
                let Ok(gateway) = raw.parse::<Ipv4Addr>() else {
                    return Ok(Err(Refusal::invalid("static_gateway", "Indiquez une passerelle IPv4 ou laissez le champ vide.")));
                };
                Some(gateway)
            }
        };
        let dns = crate::migrations::dns_list(&Value::String(self.static_dns.clone()));
        if dns.iter().any(|value| value.parse::<Ipv4Addr>().is_err()) {
            return Ok(Err(Refusal::invalid("static_dns", "Indiquez des adresses IPv4 séparées par un espace.")));
        }
        if !static_pxe_address(db, address, cidr, gateway)? {
            return Ok(Err(Refusal::invalid("static_ip", "Cette adresse ne convient pas au réseau PXE. Choisissez une adresse du sous-réseau PXE, différente de celle du serveur, et une passerelle du même réseau.")));
        }
        Ok(Ok(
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
    let mut overrides = Overrides::default();
    for (key, value) in form_urlencoded::parse(form) {
        if Overrides::accepts(&key) {
            if !overrides.insert(key.into_owned(), value.into_owned()) {
                return None;
            }
            continue;
        }
        let value = match key.as_ref() {
            "image" => json!(value.parse::<i64>().ok().filter(|id| *id > 0)?),
            "preset" => json!(value.parse::<i64>().ok().filter(|id| *id >= saved::CHOICE)?),
            "hostname" | "disk" | "confirm" | "replace_image" | "after_diagnostic" | "start_now" | "network_mode" | "static_ip" | "reserved_ip"
            | "static_cidr" | "static_dns" | "static_gateway" | "root_password" | "root_password_confirm" => json!(value),
            key if preset_ansible::Override::accepts(key) => json!(value),
            _ => return None,
        };
        if fields.insert(key.into_owned(), value).is_some() {
            return None;
        }
    }
    let mut selection: Selection = serde_json::from_value(Value::Object(fields)).ok()?;
    selection.overrides = overrides;
    Some(selection)
}

fn schedule(path: &Path, id: i64, form: &[u8], username: &str, can_ansible: bool) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    };
    match plan_installation(&tx, id, &device, form, username, can_ansible, false)? {
        Ok(action) => {
            tx.commit()?;
            Ok(redirect(StatusCode::SEE_OTHER, format!("/tasks/{action}")))
        }
        Err(refusal) => {
            drop(tx);
            install_form_with(&db, id, &device, can_ansible, &Draft::new(form, refusal))
        }
    }
}

fn unreadable(form: &[u8]) -> Refusal {
    let draft: std::collections::HashMap<_, _> = form_urlencoded::parse(form).collect();
    for (field, message) in [
        ("hostname", "Indiquez le nom d’hôte."),
        ("disk", "Choisissez le disque cible."),
        ("image", "Choisissez une image Debian."),
        ("preset", "Choisissez un modèle Debian."),
        ("confirm", CONSENT),
    ] {
        let value = draft.get(field).map(|value| value.trim()).unwrap_or_default();
        let lowest = match field {
            "image" => Some(1),
            "preset" => Some(saved::CHOICE),
            _ => None,
        };
        if value.is_empty() || lowest.is_some_and(|lowest| !value.parse::<i64>().is_ok_and(|id| id >= lowest)) {
            return Refusal::invalid(field, message);
        }
    }
    Refusal::invalid("", "Le formulaire n’a pas pu être lu. Vérifiez votre saisie.")
}

const CONSENT: &str = "Cochez la case pour confirmer l’effacement des données.";
const HOSTNAME_RULE: &str = "Utilisez uniquement des lettres sans accent, des chiffres et des tirets, 63 caractères au plus. Le nom ne peut pas commencer ni finir par un tiret.";

fn debian_application_refusal(db: &Connection, version: &str) -> Result<Option<Refusal>, ErrorBox> {
    if let Some(reason) = crate::applications::unavailable("debian", version) {
        return Ok(Some(Refusal::invalid("applications", reason)));
    }
    // L’enregistrement de l’application signalera le module désactivé.
    if setting(db, "ansible_enabled")? != "on" {
        return Ok(None);
    }
    match preseed::AnsibleAccess::read(db) {
        Ok(Some(_)) => Ok(None),
        Ok(None) | Err(preseed::ProfileError::Invalid(_)) => Ok(Some(Refusal::invalid(
            "applications",
            "Dans les réglages Ansible, renseignez la clé publique SSH qui correspond à la clé privée du service et vérifiez le compte technique.",
        ))),
        Err(preseed::ProfileError::Db(error)) => Err(error.into()),
    }
}

fn plan_installation(
    tx: &Transaction<'_>,
    id: i64,
    device: &Device,
    form: &[u8],
    username: &str,
    can_ansible: bool,
    applications: bool,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let Some(selection) = selection(form) else {
        return Ok(Err(unreadable(form)));
    };
    let hostname = selection.hostname.trim().to_ascii_lowercase();
    if !valid_hostname(&hostname) {
        return Ok(Err(Refusal::invalid("hostname", HOSTNAME_RULE)));
    }
    if ansible_hosts::names_other_hosts(tx, &hostname)? {
        return Ok(Err(Refusal::invalid("hostname", ansible_hosts::RULE)));
    }
    if selection.disk.is_empty()
        || !matches!(selection.after_diagnostic.as_str(), "" | "yes")
        || !matches!(selection.start_now.as_str(), "" | "yes")
    {
        return Ok(Err(unreadable(form)));
    }
    if selection.confirm != "yes" {
        return Ok(Err(Refusal::invalid("confirm", CONSENT)));
    }
    let Some(arch @ ("amd64" | "arm64")) = device.arch.as_deref() else {
        return Ok(Err(Refusal::conflict("", "")));
    };
    let Some((disk, serial, proof)) = device
        .disks()
        .find(|(path, serial, _)| selection.disk == format!("{path}:{serial}"))
    else {
        return Ok(Err(Refusal::conflict("disk", "Ce disque ne correspond plus à l’inventaire. Choisissez à nouveau le disque cible.")));
    };
    let diagnostic = if selection.after_diagnostic == "yes" && device.status == "testing" {
        active_disk_diagnostic(tx, id, &disk, &serial, &proof)?
    } else {
        None
    };
    if selection.after_diagnostic == "yes" && device.status == "testing" && diagnostic.is_none() {
        return Ok(Err(Refusal::conflict("disk", "Le diagnostic en cours ne couvre pas ce disque. Choisissez un disque testé ou attendez la fin du diagnostic.")));
    }
    if !schedule_allowed(tx, id, device, diagnostic)? {
        // The form explains every blocker by itself.
        return Ok(Err(Refusal::conflict("", "")));
    }
    let Some((series, version)) = image_version(tx, selection.image, arch)? else {
        return Ok(Err(Refusal::conflict("image", "Cette image n’est plus disponible pour cet appareil. Choisissez une autre image.")));
    };
    if applications {
        if let Some(refusal) = debian_application_refusal(tx, &version)? {
            return Ok(Err(refusal));
        }
    }
    let replace = selection.replace_image == "yes";
    let saved = if selection.preset == saved::CHOICE {
        let Some(saved) = Saved::get(tx, id)?.filter(Saved::guided) else {
            return Ok(Err(Refusal::conflict("preset", "La dernière configuration de cet appareil ne peut plus être reprise ici. Choisissez un modèle.")));
        };
        Some(saved)
    } else {
        None
    };
    let matches = match &saved {
        Some(saved) => image_matches(tx, (saved.series(), ""), (&series, &version), arch, replace)?,
        None => debian_model_matches(tx, selection.preset, GUIDED, &series, &version, arch, replace)?,
    };
    if !matches {
        return Ok(Err(Refusal::conflict("preset", "Ce modèle ne correspond pas à l’image choisie. Récupérez son image ou choisissez une image de remplacement lorsque celle du modèle est indisponible.")));
    }
    let preset = saved.as_ref().map_or(selection.preset, |saved| saved.preset);
    let snapshot = match &saved {
        Some(saved) => Some(saved.config.clone()),
        None => crate::migrations::snapshot_for_preset(tx, preset)?,
    };
    let Some(mut snapshot) = snapshot else {
        return Ok(Err(Refusal::conflict("preset", "Ce modèle n’est plus disponible. Choisissez un autre modèle.")));
    };
    // Overrides come first: the account and root rules below judge their result.
    if let Err(refusal) = selection.overrides.apply(&mut snapshot, device.domain.as_deref()) {
        return Ok(Err(refusal));
    }
    if let Err(refusal) = selection.overrides.set_password(&mut snapshot)? {
        return Ok(Err(refusal));
    }
    let blank = |key: &str| snapshot[key].as_str().unwrap_or_default().trim().is_empty();
    if blank("admin_user_pwhash") && blank("admin_user_pubkeys") {
        return Ok(Err(Refusal::invalid("admin_user_password", "Ce modèle n’a ni mot de passe ni clé SSH : saisissez le mot de passe du compte.")));
    }
    if !valid_install_account(&snapshot) {
        return Ok(Err(Refusal::invalid("preset", "Le compte d’installation de ce modèle est invalide. Corrigez le modèle ou choisissez-en un autre.")));
    }
    match root_password_hash(&snapshot, &selection.root_password, &selection.root_password_confirm)? {
        Ok(Some(hash)) => snapshot["root_password_hash"] = json!(hash),
        Ok(None) => {}
        Err(refusal) => return Ok(Err(refusal)),
    }
    let role = snapshot["ansible_role"].as_str();
    let role = role
        .as_deref()
        .map(str::trim)
        .filter(|role| !role.is_empty());
    if role.is_some_and(|role| !valid_playbook(role)) {
        return Ok(Err(Refusal::invalid("preset", "Le playbook Ansible de ce modèle est invalide. Corrigez le modèle ou choisissez-en un autre.")));
    }
    let network = match selection.network(tx)? {
        Ok(network) => network,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let reservation = if selection.network_mode == "reservation" {
        let Some((link, dhcp)) = dhcp_server::configured(tx)? else {
            return Ok(Err(Refusal::conflict("network_mode", "Activez le serveur DHCP de TWT Deploy avant de créer une réservation.")));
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
            return Ok(Err(Refusal::invalid("reserved_ip", "Indiquez l’adresse IPv4 à réserver.")));
        };
        if !dhcp.reservable(ip, &link) {
            return Ok(Err(Refusal::invalid("reserved_ip", "Choisissez une adresse libre du sous-réseau DHCP, hors de la plage dynamique, de la passerelle, des DNS et de l’adresse du serveur.")));
        }
        if dhcp_server::used_by_other(tx, id, &link, ip)?
            || dhcp_server::static_in_use(tx, Some(id), |address| address == ip)?
        {
            return Ok(Err(Refusal::conflict("reserved_ip", "Cette adresse est déjà réservée ou configurée en IPv4 fixe pour un autre appareil.")));
        }
        Some((link, ip))
    } else {
        None
    };
    // A saved configuration keeps its own copy of the model's sections.
    if saved.is_none() {
        let advanced: Option<String> = tx.query_row(
            "SELECT advanced_config_json FROM presets WHERE id=?1", [preset], |row| row.get(0),
        )?;
        if let Some(raw) = advanced.filter(|raw| !matches!(raw.as_str(), "" | "{}" | "[]")) {
            snapshot["advanced_config_json"] = json!(raw);
        }
    }
    snapshot["codename"] = json!(series);
    snapshot["version_full"] = json!(version);
    snapshot["hostname"] = json!(hostname);
    snapshot["system_disk_path"] = json!(disk);
    snapshot["system_disk_identity"] = proof;
    if !selection.network_mode.is_empty() {
        // A single-interface override takes precedence over the saved plan.
        snapshot["network"] = Value::Null;
        snapshot.as_object_mut().expect("installation object").remove("dhcp_reserved_ip");
        snapshot.as_object_mut().expect("installation object")
            .extend(network.as_object().expect("network object").clone());
    } else if snapshot["network_mode"] == "static" && !advanced::bind_network(tx, device, &mut snapshot["network"])? {
        return Ok(Err(Refusal::invalid("preset", "Le plan réseau de ce modèle ne correspond pas à l’inventaire de l’appareil.")));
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
    if let Err(reason) = selection.ansible.apply(tx, &mut snapshot, can_ansible) {
        return Ok(Err(Refusal::invalid("", reason.to_string())));
    }
    if !approved_sources::variables_approved(tx, &snapshot)? {
        return Ok(Err(Refusal::conflict("", approved_sources::VARIABLES_REFUSED)));
    }
    if approved_sources::selected(tx, &snapshot).is_err() {
        return Ok(Err(Refusal::conflict("", "Les sources Ansible de ce modèle ne sont pas approuvées. Approuvez-les dans les réglages Ansible, puis recommencez.")));
    }
    let candidate =
        crate::install::machine(tx, &device.mac, false)?.ok_or("Missing device for plan")?;
    if let Err(reason) = preseed::validate_plan(tx, &candidate, &snapshot)? {
        return Ok(Err(Refusal::invalid("", reason)));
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
        tx,
        id,
        username,
        Some(preset),
        snapshot,
        diagnostic,
        selection.start_now == "yes",
    )?;
    save_domain(tx, id, &selection.overrides)?;
    Ok(Ok(action))
}

// After the plan, which keeps the previous domain for a cancellation.
fn save_domain(tx: &Transaction<'_>, id: i64, overrides: &Overrides) -> rusqlite::Result<()> {
    if let Some(domain) = overrides.domain() {
        tx.execute(
            "UPDATE machines SET domain=NULLIF(?2,'') WHERE id=?1",
            params![id, domain],
        )?;
    }
    Ok(())
}

pub(super) fn reservation_refusal(
    db: &Connection,
    id: i64,
) -> rusqlite::Result<Option<&'static str>> {
    Ok(device_operations::busy(db, id, false)?
        .then_some("Attendez la fin de l’opération en cours sur cet appareil.\n"))
}

// Partagé avec l’API de la nouvelle console : `Some` porte la phrase du refus.
pub(super) fn release_reservation(path: &Path, id: i64) -> Result<Option<&'static str>, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(refusal) = reservation_refusal(&tx, id)? {
        return Ok(Some(refusal));
    }
    tx.execute("DELETE FROM dhcp_reservations WHERE machine_id=?1", [id])?;
    tx.commit()?;
    Ok(None)
}

fn remove_reservation(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    Ok(match release_reservation(path, id)? {
        Some(refusal) => plain(StatusCode::CONFLICT, refusal),
        None => redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}")),
    })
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

// `extra` ajoute des attributs à l’option d’un modèle.
fn debian_model_options(
    db: &Connection,
    html: &mut String,
    models: &str,
    mut extra: impl FnMut(i64, &mut String) -> Result<(), ErrorBox>,
) -> Result<(), ErrorBox> {
    let mut query = db.prepare(&format!(
        "SELECT id,name,COALESCE(version_full,''),COALESCE(codename,''),COALESCE(hostname_pattern,''),
                COALESCE(root_login_mode,'enabled')<>'disabled'
         FROM presets WHERE {models} ORDER BY name,id"
    ))?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        write!(html, r#"<option value="{}" data-system="debian" data-version=""#, row.get::<_, i64>(0)?)?;
        escape(html, &row.get::<_, String>(2)?);
        html.push_str(r#"" data-series=""#);
        escape(html, &row.get::<_, String>(3)?);
        let hostname: String = row.get(4)?;
        if !hostname.is_empty() {
            html.push_str(r#"" data-hostname=""#);
            escape(html, &hostname);
        }
        if row.get::<_, bool>(5)? {
            html.push_str(r#"" data-root="yes"#);
        }
        extra(row.get(0)?, html)?;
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
    image_matches(db, (&pinned_series, &pinned_version), (series, version), arch, replace)
}

// An image of the wanted series and version, or a replacement asked for when none is ready.
fn image_matches(
    db: &Connection,
    (pinned_series, pinned_version): (&str, &str),
    (series, version): (&str, &str),
    arch: &str,
    replace: bool,
) -> Result<bool, ErrorBox> {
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

fn active_diagnostic(
    db: &Connection,
    id: i64,
) -> rusqlite::Result<Option<(i64, i64, String)>> {
    db.query_row(
        "SELECT t.id,a.id,t.jobs_json FROM disk_tests t
         JOIN actions a ON a.id=t.action_id AND a.machine_id=t.machine_id
         WHERE t.machine_id=?1 AND t.job_status IN ('pending','running')
         AND a.type='disktest' AND a.status IN ('pending','running')
         ORDER BY t.id DESC LIMIT 1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
}

fn active_disk_diagnostic(
    db: &Connection,
    id: i64,
    path: &str,
    serial: &str,
    proof: &Value,
) -> rusqlite::Result<Option<(i64, i64)>> {
    // Sans numéro de série, aucun relevé SMART n’est rattaché au disque : l’installation en attente
    // serait annulée à la fin du test, faute de qualification.
    if proof["kind"] != "serial" {
        return Ok(None);
    }
    let Some((test, action, raw)) = active_diagnostic(db, id)? else {
        return Ok(None);
    };
    let jobs: Value = serde_json::from_str(&raw).unwrap_or_default();
    let matches_disk = pxe::array_values(&jobs).any(|job| {
        job["disk"]
            .as_str()
            .is_some_and(|disk| disk == path || path.strip_prefix("/dev/") == Some(disk))
            && pxe::disk_test::job_identity(job).as_deref() == Some(serial)
    });
    Ok(matches_disk.then_some((test, action)))
}

fn schedule_allowed(
    db: &Connection,
    id: i64,
    device: &Device,
    diagnostic: Option<(i64, i64)>,
) -> rusqlite::Result<bool> {
    Ok(readiness::device(db, id, device, diagnostic)?.is_empty())
}

fn record_plan(
    tx: &Transaction<'_>,
    id: i64,
    username: &str,
    preset: Option<i64>,
    mut snapshot: Value,
    diagnostic: Option<(i64, i64)>,
    start_now: bool,
) -> Result<i64, ErrorBox> {
    windows::revoke(tx, id)?;
    let token = crate::random_hex::<32>()?;
    tx.execute("INSERT INTO actions(machine_id,type,status,token,created_by) VALUES(?,'install_only','pending',?,?)",
               params![id, token, username])?;
    let action = tx.last_insert_rowid();
    approved_sources::bind(tx, action, id, &mut snapshot)?;
    snapshot["_pending_action_id"] = json!(action);
    crate::install::remember_previous(tx, id, &mut snapshot)?;
    if let Some((test, _)) = diagnostic {
        // Read when the test succeeds: true means "wait for a manual boot", despite its name.
        snapshot["wake_now"] = json!(!start_now);
        if !start_now {
            tx.execute(
                "UPDATE disk_tests SET post_action=CASE WHEN in_session=1 THEN 'wait' ELSE 'poweroff' END WHERE id=?1",
                [test],
            )?;
        }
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
    // Un plan Debian partitionné à la main n’a pas forcément de modèle, mais toujours un premier démarrage.
    if preset.is_some() || snapshot["linux_deployment"].is_null() {
        tx.execute(
            "INSERT INTO init_jobs(job_type,status) VALUES(?,'pending'),('bootstrap:render_templates','pending')",
            [format!("action:render_postboot:{action}")],
        )?;
    } else {
        pxe::enqueue_menus(tx)?;
    }
    tx.execute(
        "INSERT INTO machine_events(machine_id,level,message,action_id) VALUES(?1,'action',?2,?3)",
        params![id, match (diagnostic.is_some(), start_now) {
            (true, true) => "Installation programmée après qualification du disque : le redémarrage suivra un test réussi.",
            (true, false) => "Installation programmée après qualification du disque, au prochain démarrage PXE manuel.",
            (false, true) => "Installation et redémarrage demandés.",
            (false, false) => "Installation programmée au prochain démarrage PXE.",
        }, action],
    )?;
    // A running test must not be interrupted: its success asks for the reboot.
    if start_now && diagnostic.is_none() {
        request_start(tx, id, action)?;
    }
    Ok(action)
}

// Reaches a device that is polling, and lets the worker reboot or wake any other.
fn request_start(db: &Connection, id: i64, action: i64) -> rusqlite::Result<()> {
    db.execute("UPDATE machines SET next_action='reboot' WHERE id=?1", [id])?;
    db.execute(
        "INSERT INTO init_jobs(job_type,status) VALUES(?1,'pending')",
        [format!("action:reboot:{action}")],
    )?;
    Ok(())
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
    preset: Option<i64>,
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
    crate::install::remember_previous(tx, id, &mut snapshot)?;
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
    fn the_planned_access_names_the_account_and_no_secret() {
        let db = crate::web::testing::database();
        db.execute_batch(
            r#"INSERT INTO machines(id,mac,install_config_json) VALUES(7,'02:00:00:00:00:07',
                 '{"admin_user_login":"technique","admin_user_pwhash":"$6$secret","root_login_mode":"disabled",
                   "admin_user_pubkeys":"ssh-ed25519 AAAA demo"}');
               INSERT INTO machines(id,mac) VALUES(8,'02:00:00:00:00:08');"#,
        )
        .unwrap();

        let section = inventory::access(&db, 7).unwrap();

        for shown in ["technique", "Désactivée", "Clés SSH publiques (1)", "ssh-ed25519 AAAA demo"] {
            assert!(section.contains(shown), "{shown}");
        }
        assert!(!section.contains("$6$"));
        assert!(inventory::access(&db, 8).unwrap().is_empty());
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
