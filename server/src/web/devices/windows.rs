// SPDX-License-Identifier: AGPL-3.0-only

use super::{approved_sources, schedule_allowed, Device, Refusal};
use crate::{
    connect, deployment_model,
    imported_media::{self, MediaKey},
    preseed, pxe, setting,
    web::{
        admin::escape,
        preset_ansible::{self, Override},
        setup::redirect,
        ui::{page, ConsoleSection},
        winpe::{BootEdition, Editions, Unattended, LOCALES},
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fmt::Write,
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

const BINDING: &str = "winpe_model_target";
const UNAVAILABLE: &str = "Relancez la découverte en UEFI amd64 sur un réseau servi par TWT Deploy, puis sélectionnez un modèle Windows.";

#[derive(Deserialize, Serialize)]
struct Binding {
    device: i64,
    boot_mac: String,
    client: Ipv4Addr,
    edition: String,
    #[serde(default)]
    served: bool,
    #[serde(default)]
    plan: Option<StockPlan>,
}

#[derive(Deserialize, Serialize)]
struct StockPlan {
    serial: String,
    // Nature de `serial` : vide pour un numéro de série, sinon `wwid` ou `single`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    identity: String,
    key: String,
    expires: i64,
    #[serde(default)]
    applied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_boot_key: Option<String>,
    #[serde(default)]
    first_boot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unattended: Option<Unattended>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provisioning: Option<Provisioning>,
}

#[derive(Deserialize, Serialize)]
struct Provisioning {
    role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra_vars: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action: Option<i64>,
    /// Approved sources receipt, checked while the operator scheduled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<String>,
}

/// The account and public key a Windows Server opens to Ansible over SSH.
/// Windows limits local account names to 20 characters; the key comment is dropped.
pub(in crate::web) fn ansible_access(db: &Connection) -> rusqlite::Result<Option<(String, String)>> {
    let key = setting(db, "ansible_ssh_pubkey")?;
    let user = setting(db, "ansible_target_user")?;
    let user = match user.trim() {
        "" => "ansible",
        user => user,
    };
    let key = key.trim();
    Ok((preseed::public_key(key) && preseed::technical_account(user) && user.len() <= 20)
        .then(|| (user.to_owned(), key.split_ascii_whitespace().take(2).collect::<Vec<_>>().join(" "))))
}

// The image is on disk: the installation exists from now on, and the
// playbook waits for Windows to confirm that SSH is open.
fn open_installation(
    tx: &Transaction<'_>,
    machine: i64,
    hostname: &str,
    provisioning: &Provisioning,
) -> Result<i64, ErrorBox> {
    tx.execute(
        "INSERT INTO actions(machine_id,type,status,token) VALUES(?1,'install_only','pending',?2)",
        params![machine, crate::random_hex::<32>()?],
    )?;
    let action = tx.last_insert_rowid();
    let mut config = json!({
        "hostname": hostname, "target_os": "windows",
        "ansible_role": provisioning.role, "ansible_extra_vars": provisioning.extra_vars,
    });
    if let Some(receipt) = &provisioning.receipt {
        approved_sources::attach(tx, action, machine, receipt, &mut config)?;
    }
    config["_pending_action_id"] = json!(action);
    tx.execute(
        "INSERT INTO installations(machine_id,action_id,started_at,ended_at,install_status,ansible_status)
         VALUES(?1,?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,'success','pending')",
        params![machine, action],
    )?;
    let status: String = tx.query_row("SELECT status FROM machines WHERE id=?1", [machine], |row| row.get(0))?;
    tx.execute(
        "UPDATE machines SET hostname=?2,install_config_json=?3 WHERE id=?1",
        params![machine, hostname, config.to_string()],
    )?;
    pxe::set_machine_status(tx, machine, &status, "installed")?;
    pxe::log_event(
        tx,
        machine,
        "info",
        "Ouverture de SSH par Windows attendue avant le playbook Ansible",
        Some("os_first_boot_expected"),
        Some(action),
    )?;
    crate::install::recompute(tx, action)?;
    Ok(action)
}

/// L’appareil dont l’installation a encore besoin de son édition Windows, et cette édition.
pub(crate) fn awaited_edition(db: &Connection) -> rusqlite::Result<Option<(i64, String)>> {
    let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) else {
        return Ok(None);
    };
    // Une archive WinPE ne signale jamais sa fin : elle reste retenue jusqu’au retrait de l’affectation.
    let awaited = binding
        .plan
        .is_none_or(|plan| !plan.applied && plan.expires >= crate::now());
    Ok(awaited.then_some((binding.device, binding.edition)))
}

pub(in crate::web) struct LaunchPlan {
    pub edition: String,
    pub serial: String,
    pub identity: String,
    pub first_boot_key: Option<String>,
    pub unattended: Option<Unattended>,
    pub provisioning: bool,
}

#[derive(Clone, Copy)]
pub(in crate::web) enum Report {
    Applied,
    FirstBoot,
}

fn disks(device: &Device) -> impl Iterator<Item = (String, String, String)> + '_ {
    device.install_disks().filter(|(_, value, identity)| match identity.as_str() {
        "" => !value.is_empty(),
        // WinPE ne compare que les identifiants NAA de type 6, ceux des disques Hyper-V.
        "wwid" => value.starts_with("NAA.6"),
        _ => true,
    })
}

// Le disque programmé est-il toujours dans l’inventaire, avec la même identité ?
fn holds(device: &Device, plan: &StockPlan) -> bool {
    disks(device).any(|(_, value, identity)| value == plan.serial && identity == plan.identity)
}

// Once the image is applied, the installation's own action keeps the target
// busy: that action, not a free schedule, keeps the binding alive.
fn still_scheduled(db: &Connection, binding: &Binding, device: &Device) -> rusqlite::Result<bool> {
    let action = binding.plan.as_ref().and_then(|plan| plan.provisioning.as_ref()?.action);
    match action {
        Some(action) => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM actions WHERE id=?1 AND machine_id=?2 AND status IN ('pending','running'))",
            params![action, binding.device],
            |row| row.get(0),
        ),
        None => schedule_allowed(db, binding.device, device, None),
    }
}

fn active_binding(
    db: &Connection,
    key: &str,
    peer: IpAddr,
    report: Report,
) -> Result<Option<Binding>, ErrorBox> {
    let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) else {
        return Ok(None);
    };
    let Some(plan) = binding.plan.as_ref().filter(|plan| match report {
        Report::Applied => plan.key == key && plan.expires >= crate::now(),
        Report::FirstBoot => {
            plan.applied
                && plan.first_boot_key.as_deref() == Some(key)
                && plan.expires.saturating_add(5 * 3600) >= crate::now()
        }
    }) else {
        return Ok(None);
    };
    if !binding.served || peer != IpAddr::V4(binding.client) {
        return Ok(None);
    }
    let Some(device) = Device::get(db, binding.device)? else {
        return Ok(None);
    };
    Ok((target(&device, Some(binding.client))
        .is_some_and(|(_, current)| current == binding.boot_mac)
        && still_scheduled(db, &binding, &device)?
        && crate::boot_networks::contains_client(db, binding.client)?
        && holds(&device, plan))
    .then_some(binding))
}

pub(in crate::web) fn launcher(
    db: &Connection,
    key: &str,
    peer: IpAddr,
) -> Result<Option<LaunchPlan>, ErrorBox> {
    Ok(active_binding(db, key, peer, Report::Applied)?.and_then(|binding| {
        let plan = binding.plan?;
        (!plan.applied).then_some(LaunchPlan {
            edition: binding.edition,
            serial: plan.serial,
            identity: plan.identity,
            first_boot_key: plan.first_boot_key,
            unattended: plan.unattended,
            provisioning: plan.provisioning.is_some(),
        })
    }))
}

pub(in crate::web) fn report(
    db: &mut Connection,
    key: &str,
    peer: IpAddr,
    report: Report,
) -> Result<bool, ErrorBox> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(mut binding) = active_binding(&tx, key, peer, report)? else {
        return Ok(false);
    };
    let Some(plan) = binding.plan.as_mut() else {
        return Ok(false);
    };
    if matches!(report, Report::FirstBoot) && plan.provisioning.is_some() {
        return Ok(false);
    }
    let (recorded, message) = match report {
        Report::Applied => (&mut plan.applied, "Image Windows appliquée. Redémarrage sur disque demandé."),
        Report::FirstBoot => (&mut plan.first_boot, "Premier démarrage de Windows sur disque confirmé."),
    };
    if !*recorded {
        *recorded = true;
        if matches!(report, Report::Applied) {
            if let Some(provisioning) = plan.provisioning.as_mut().filter(|provisioning| provisioning.action.is_none()) {
                let hostname = plan.unattended.as_ref().map(Unattended::computer_name).unwrap_or_default();
                provisioning.action = Some(open_installation(&tx, binding.device, hostname, provisioning)?);
            }
            if let Some(settings) = plan.unattended.as_mut() {
                settings.forget_secrets();
            }
        }
        crate::web::onboarding::store(&tx, BINDING, &serde_json::to_string(&binding)?)?;
        pxe::log_event(&tx, binding.device, "info", message, None, None)?;
    }
    tx.commit()?;
    Ok(true)
}

const SSH_STEPS: [(&str, &str); 6] = [
    ("account", "création du compte Ansible"),
    ("key", "dépôt de la clé publique Ansible"),
    ("sshd", "installation ou démarrage du service OpenSSH"),
    ("shell", "choix de PowerShell comme shell SSH"),
    ("firewall", "limitation du port 22 au serveur TWT Deploy"),
    ("hostkey", "lecture de la clé d’hôte SSH"),
];

enum SshReport {
    Ready(String),
    Failed(&'static str),
}

// One status line, then the Ed25519 host key or the failed step.
fn ssh_report(body: &[u8]) -> Option<SshReport> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (status, value) = std::str::from_utf8(body).ok()?.strip_suffix('\n')?.split_once('\n')?;
    if value.contains(['\r', '\n']) {
        return None;
    }
    match status {
        "ready" => value
            .strip_prefix("ssh-ed25519 ")
            .and_then(|encoded| STANDARD.decode(encoded).ok())
            .filter(|blob| blob.len() == 51 && blob.starts_with(b"\0\0\0\x0bssh-ed25519\0\0\0\x20"))
            .map(|_| SshReport::Ready(value.to_owned())),
        "failed" => SSH_STEPS
            .iter()
            .find(|(code, _)| *code == value)
            .map(|(_, step)| SshReport::Failed(step)),
        _ => None,
    }
}

/// Windows confirms over pinned HTTPS that SSH is open, with its host key,
/// or reports the step that failed.
pub(in crate::web) fn ready(
    db: &mut Connection,
    key: &str,
    peer: IpAddr,
    body: &[u8],
) -> Result<bool, ErrorBox> {
    let Some(report) = ssh_report(body) else {
        return Ok(false);
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(mut binding) = active_binding(&tx, key, peer, Report::FirstBoot)? else {
        return Ok(false);
    };
    let device = binding.device;
    let Some(plan) = binding.plan.as_mut() else {
        return Ok(false);
    };
    let Some(action) = plan.provisioning.as_ref().and_then(|provisioning| provisioning.action) else {
        return Ok(false);
    };
    if plan.first_boot {
        return Ok(true);
    }
    plan.first_boot = true;
    match report {
        SshReport::Ready(host_key) => {
            let payload = json!({"ssh_host_key": host_key, "_observed_remote_ip": peer.to_string()});
            pxe::log_event(
                &tx,
                device,
                "info",
                &format!("checkpoint:os_first_boot {payload}"),
                Some("os_first_boot"),
                Some(action),
            )?;
        }
        SshReport::Failed(step) => {
            let message = format!("Windows n’a pas ouvert SSH à TWT Deploy : échec à l’étape « {step} ».");
            tx.execute(
                "UPDATE installations SET ansible_status='failed',ansible_log=COALESCE(ansible_log,'')||?2
                 WHERE action_id=?1 AND ansible_status='pending'",
                params![action, format!("[TWT Deploy] {message}\n")],
            )?;
            let status: String = tx.query_row("SELECT status FROM machines WHERE id=?1", [device], |row| row.get(0))?;
            pxe::set_machine_status(&tx, device, &status, "failed")?;
            pxe::log_event(&tx, device, "error", &message, None, Some(action))?;
            crate::install::recompute(&tx, action)?;
        }
    }
    crate::web::onboarding::store(&tx, BINDING, &serde_json::to_string(&binding)?)?;
    tx.commit()?;
    Ok(true)
}

pub(in crate::web) fn route(path: &str) -> Option<i64> {
    path.strip_prefix("/admin/inventaire/")?
        .strip_suffix("/install/windows")?
        .parse()
        .ok()
        .filter(|id| *id > 0)
}

fn target(device: &Device, client: Option<Ipv4Addr>) -> Option<(Ipv4Addr, String)> {
    let observed = device.inventory["discovery_ip"]
        .as_str()?
        .parse::<Ipv4Addr>()
        .ok()?;
    let mac = pxe::normalize_mac(device.inventory["boot_mac"].as_str()?)?;
    (device.arch.as_deref() == Some("amd64")
        && device.inventory["inventory"]["boot_mode"] == "UEFI"
        && client.is_none_or(|required| observed == required))
        .then_some((observed, mac))
}

/// La machine que le démarrage réseau doit diriger vers Windows.
pub(crate) struct BootTarget {
    pub client: Ipv4Addr,
    pub mac: String,
    pub script_nonce: String,
    /// L’ISO à installer, ou rien une fois l’image appliquée : la suite est sur le disque.
    pub media: Option<String>,
}

pub(in crate::web) fn boot_target(db: &Connection) -> Result<Option<BootTarget>, ErrorBox> {
    let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) else {
        return Ok(None);
    };
    let Some(plan) = binding.plan.as_ref() else {
        return Ok(None);
    };
    // A playbook may restart Windows: still_scheduled ends the provisioning case.
    let provisioning = plan.provisioning.as_ref().is_some_and(|provisioning| provisioning.action.is_some());
    let active = if plan.applied {
        provisioning || (!plan.first_boot && plan.expires.saturating_add(5 * 3600) >= crate::now())
    } else {
        plan.expires >= crate::now()
    };
    if !active {
        return Ok(None);
    }
    let Some(device) = Device::get(db, binding.device)? else {
        return Ok(None);
    };
    let Some((client, mac)) = target(&device, Some(binding.client)) else {
        return Ok(None);
    };
    Ok((mac == binding.boot_mac
        && still_scheduled(db, &binding, &device)?
        && holds(&device, plan))
    .then(|| BootTarget {
        client,
        mac,
        script_nonce: crate::web::winpe::script_signature::nonce(&plan.key),
        media: (!plan.applied)
            .then(|| deployment_model::windows_iso_edition(&binding.edition))
            .flatten()
            .map(|(media, _)| media.to_owned()),
    }))
}

pub(in crate::web) fn bootstrap_failed(
    db: &mut Connection,
    mac: &str,
    nonce: &str,
    peer: IpAddr,
) -> Result<bool, ErrorBox> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(target) = boot_target(&tx)? else {
        return Ok(false);
    };
    if target.media.is_none()
        || peer != IpAddr::V4(target.client)
        || pxe::normalize_mac(mac).as_deref() != Some(target.mac.as_str())
        || nonce != target.script_nonce
    {
        return Ok(false);
    }
    let binding: Binding = serde_json::from_str(&setting(&tx, BINDING)?)?;
    pxe::log_event(
        &tx,
        binding.device,
        "warning",
        "WinPE n’a pas pu recevoir ou vérifier le script d’installation.",
        Some("winpe_script_failed"),
        None,
    )?;
    tx.commit()?;
    Ok(true)
}

pub(in crate::web) fn stock_access(
    db: &Connection,
    peer: IpAddr,
    path: &str,
) -> Result<bool, ErrorBox> {
    let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) else {
        return Ok(false);
    };
    let Some((media, _)) = deployment_model::windows_iso_edition(&binding.edition) else {
        return Ok(false);
    };
    let Some(plan) = &binding.plan else {
        return Ok(false);
    };
    if peer != IpAddr::V4(binding.client)
        || !crate::boot_networks::contains_client(db, binding.client)?
    {
        return Ok(false);
    }
    if matches!(path, "/boot.ipxe" | crate::web::winpe::BOOT) {
        return Ok(plan.applied || crate::now() <= plan.expires);
    }
    if path.starts_with(crate::web::winpe::NATIVE) {
        return Ok(!plan.applied && crate::now() <= plan.expires);
    }
    if path.starts_with(crate::web::winpe::LAUNCHER) {
        // The launcher checks the stage, time window and per-operation token.
        return Ok(binding.served);
    }
    Ok(binding.served
        && !plan.applied
        && crate::now() <= plan.expires
        && path
            .strip_prefix(crate::web::winpe::STOCK)
            .and_then(|path| path.split_once('/'))
            .is_some_and(|(digest, _)| digest == media))
}

pub(in crate::web) fn selected(
    db: &Connection,
    editions: &Editions,
    raw: &str,
    peer: IpAddr,
    mac: Option<&str>,
    head: bool,
) -> Result<Option<BootEdition>, ErrorBox> {
    let Ok(mut binding) = serde_json::from_str::<Binding>(raw) else {
        return Ok(None);
    };
    if peer != IpAddr::V4(binding.client)
        || mac.and_then(pxe::normalize_mac).as_deref() != Some(binding.boot_mac.as_str())
        || !editions.contains(&binding.edition)
    {
        return Ok(None);
    }
    let Some(device) = Device::get(db, binding.device)? else {
        return Ok(None);
    };
    if target(&device, Some(binding.client)).as_ref()
        != Some(&(binding.client, binding.boot_mac.clone()))
        || !still_scheduled(db, &binding, &device)?
        || !crate::boot_networks::contains_client(db, binding.client)?
        || (!head && pxe::neighbor::foreign(db, Some(peer), binding.device)?)
    {
        return Ok(None);
    }
    if binding.served {
        return Ok(binding
            .plan
            .filter(|plan| plan.applied)
            .map(|plan| BootEdition::Disk {
                label: crate::web::winpe::esp_label(&plan.key),
            }));
    }
    let selection = if deployment_model::windows_iso_edition(&binding.edition).is_some() {
        let Some(plan) = binding
            .plan
            .as_ref()
            .filter(|plan| plan.expires >= crate::now() && holds(&device, plan))
        else {
            return Ok(None);
        };
        BootEdition::Stock {
            edition: binding.edition.clone(),
            key: plan.key.clone(),
            interactive_answer: plan.first_boot_key.is_some() && plan.unattended.is_none(),
        }
    } else {
        BootEdition::Imported(binding.edition.clone())
    };
    if !head {
        binding.served = true;
        crate::web::onboarding::store(db, BINDING, &serde_json::to_string(&binding)?)?;
        pxe::log_event(
            db,
            binding.device,
            "info",
            "Démarrage WinPE demandé par la cible",
            None,
            None,
        )?;
    }
    Ok(Some(selection))
}

fn render(id: i64, content: &str, status: StatusCode) -> Reply {
    let html = format!(
        r#"<nav class="page-links"><a href="/admin/inventaire/{id}/deploy">Changer de système</a></nav>{content}"#
    );
    let mut reply = page(ConsoleSection::Devices, "Installation · Windows", &html);
    *reply.status_mut() = status;
    reply
}

/// Affecte un modèle Windows à la cible, ou retire son affectation avec `preset=clear`.
/// Partagé avec l’API de la nouvelle console.
pub(in crate::web) fn assign(
    path: &Path,
    id: i64,
    editions: &Editions,
    client: Option<Ipv4Addr>,
    can_ansible: bool,
    form: &[u8],
) -> Result<Result<(), Refusal>, ErrorBox> {
    let invalid = || {
        Refusal::invalid("", "Vérifiez le modèle, le mode d’installation, le disque et la confirmation d’effacement.")
    };
    let (mut preset, mut disk, mut confirm) = (None, None, None);
    let (mut mode, mut username, mut computer, mut locale, mut password, mut product_key) =
        (None, None, None, None, None, None);
    let (mut ansible_mode, mut ansible_role, mut ansible_vars) = (None, None, None);
    for (key, value) in form_urlencoded::parse(form) {
        let slot = match key.as_ref() {
            "preset" => &mut preset,
            "disk" => &mut disk,
            "confirm" => &mut confirm,
            "setup_mode" => &mut mode,
            "username" => &mut username,
            "computer_name" => &mut computer,
            "locale" => &mut locale,
            "password" => &mut password,
            "product_key" => &mut product_key,
            "ansible_mode" => &mut ansible_mode,
            "ansible_role" => &mut ansible_role,
            "ansible_extra_vars" => &mut ansible_vars,
            _ => return Ok(Err(invalid())),
        };
        if slot.replace(value).is_some() {
            return Ok(Err(invalid()));
        }
    }
    let has_account_fields = [&username, &computer, &locale, &password, &product_key]
        .iter()
        .any(|field| field.is_some());
    let choice = Override {
        ansible_mode: ansible_mode.map(String::from).unwrap_or_default(),
        ansible_role: ansible_role.map(|role| role.trim().to_owned()).unwrap_or_default(),
        ansible_extra_vars: ansible_vars.map(String::from).unwrap_or_default(),
    };
    let has_ansible_fields = !(choice.ansible_mode.is_empty()
        && choice.ansible_role.is_empty()
        && choice.ansible_extra_vars.is_empty());
    let selection = match preset.as_deref() {
        Some("clear")
            if disk.is_none() && confirm.is_none() && mode.is_none() && !has_account_fields
                && !has_ansible_fields =>
        {
            None
        }
        Some(value) => match value.parse::<i64>() {
            Ok(value) if value > 0 => Some(value),
            _ => return Ok(Err(invalid())),
        },
        None => return Ok(Err(invalid())),
    };
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = serde_json::from_str::<Binding>(&setting(&tx, BINDING)?).ok();
    if let Some(device) = provisioning_active(&tx)? {
        return Ok(Err(Refusal::conflict(
            "",
            format!("L’installation Windows Server de la cible #{device} attend encore son provisionnement Ansible : attendez sa fin ou annulez son action avant de modifier l’affectation Windows."),
        )));
    }
    if let Some(preset) = selection {
        let Some(device) = Device::get(&tx, id)? else {
            return Ok(Err(Refusal {
                message: "Cible introuvable.".into(),
                ..Refusal::missing()
            }));
        };
        let Some((address, boot_mac)) = target(&device, client) else {
            return Ok(Err(Refusal::conflict("", UNAVAILABLE)));
        };
        if !schedule_allowed(&tx, id, &device, None)?
            || !crate::boot_networks::contains_client(&tx, address)?
        {
            return Ok(Err(Refusal::conflict("", "La cible ou le réseau PXE est indisponible.")));
        }
        let model: Option<(String, String, String)> = tx.query_row(
            "SELECT COALESCE(version_full,''),COALESCE(ansible_role,''),COALESCE(ansible_extra_vars,'')
             FROM presets WHERE id=?1 AND distro='windows' AND variant=?2",
            params![preset, deployment_model::VARIANT], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        let Some((edition, model_role, model_vars)) = model else {
            return Ok(Err(Refusal::conflict("preset", "Le média WinPE de ce modèle est indisponible.")));
        };
        let Some(edition) = Some(edition).filter(|edition| {
            editions.contains(edition)
                && (client.is_some() || deployment_model::windows_iso_edition(edition).is_some())
        }) else {
            return Ok(Err(Refusal::conflict("preset", "Le média WinPE de ce modèle est indisponible.")));
        };
        let removing = imported_media::removing(&tx)?;
        if MediaKey::of_edition(&edition).is_some_and(|media| removing.contains(&media)) {
            return Ok(Err(Refusal::conflict("preset", "Le média Windows de ce modèle est en cours de retrait.")));
        }
        let mut plan = if deployment_model::windows_iso_edition(&edition).is_some() {
            let Some((_, serial, identity)) = disks(&device).find(|(path, serial, _)| {
                disk.as_deref() == Some(format!("{path}:{serial}").as_str())
            }) else {
                return Ok(Err(invalid()));
            };
            if confirm.as_deref() != Some("yes") {
                return Ok(Err(invalid()));
            }
            let unattended = match mode.as_deref() {
                None | Some("interactive") if !has_account_fields => None,
                Some("unattended") => {
                    let computer = computer.as_deref().unwrap_or_default();
                    // Le format du nom de poste est vérifié plus bas, avec son propre message.
                    if crate::ansible_hosts::taken(&tx, computer)? {
                        return Ok(Err(Refusal::invalid("computer_name", crate::ansible_hosts::RULE)));
                    }
                    let locale = locale.as_deref().unwrap_or_default();
                    let password = password.as_deref().unwrap_or_default();
                    let (settings, message) = if editions.server(&edition) {
                        if username.is_some() {
                            return Ok(Err(invalid()));
                        }
                        if editions.evaluation(&edition)
                            && product_key.as_deref().is_some_and(|key| !key.trim().is_empty())
                        {
                            return Ok(Err(Refusal::invalid("product_key", "Une ISO d’évaluation n’accepte pas de clé de produit : laissez le champ vide.")));
                        }
                        (
                            Unattended::server(computer, locale, password, product_key.as_deref().unwrap_or_default())?,
                            "Vérifiez le nom du serveur, la langue, la clé de produit et le mot de passe du compte Administrator : au moins huit caractères, dont trois types parmi majuscules, minuscules, chiffres et symboles, sans le nom du compte Administrator.",
                        )
                    } else {
                        if product_key.is_some() {
                            return Ok(Err(invalid()));
                        }
                        (
                            Unattended::new(username.as_deref().unwrap_or_default(), computer, locale, password)?,
                            "Vérifiez le nom du compte, le nom du poste, la langue et le mot de passe de la configuration automatique.",
                        )
                    };
                    let Some(settings) = settings else {
                        return Ok(Err(Refusal::invalid("", message)));
                    };
                    Some(settings)
                }
                _ => return Ok(Err(invalid())),
            };
            Some(StockPlan {
                serial,
                identity,
                key: crate::random_token()?,
                expires: crate::now() + 3600,
                applied: false,
                first_boot_key: Some(crate::random_token()?),
                first_boot: false,
                unattended,
                provisioning: None,
            })
        } else {
            if mode.is_some() || has_account_fields {
                return Ok(Err(invalid()));
            }
            None
        };
        let mut ansible = json!({"ansible_role": model_role, "ansible_extra_vars": model_vars});
        if let Err(error) = choice.apply(&tx, &mut ansible, can_ansible) {
            return Ok(Err(Refusal::invalid("", error.to_string())));
        }
        let role = ansible["ansible_role"].as_str().map(str::trim).filter(|role| !role.is_empty());
        if let Some(role) = role.filter(|_| setting(&tx, "ansible_enabled").is_ok_and(|enabled| enabled == "on")) {
            let Some(plan) = plan.as_mut().filter(|plan| plan.unattended.is_some() && editions.server(&edition)) else {
                return Ok(Err(Refusal::invalid("", "Le playbook Ansible exige la configuration automatique de Windows Server : choisissez ce mode ou « Installer sans Ansible ».")));
            };
            if ansible_access(&tx)?.is_none() {
                return Ok(Err(Refusal::invalid("", "Configurez la clé publique et le compte technique du module Ansible (20 caractères au plus pour Windows), ou choisissez « Installer sans Ansible ».")));
            }
            let receipt = match approved_sources::selected(&tx, &ansible) {
                Ok(receipt) => receipt,
                Err(error) => return Ok(Err(Refusal::invalid("", error.to_string()))),
            };
            plan.provisioning = Some(Provisioning {
                role: role.to_owned(),
                extra_vars: ansible["ansible_extra_vars"].as_str().filter(|vars| !vars.is_empty()).map(str::to_owned),
                action: None,
                receipt,
            });
        }
        let binding = Binding {
            device: id,
            boot_mac,
            client: address,
            edition,
            served: false,
            plan,
        };
        crate::web::onboarding::store(&tx, BINDING, &serde_json::to_string(&binding)?)?;
    } else if current.is_some_and(|binding| binding.device == id) {
        revoke(&tx, id)?;
    }
    tx.commit()?;
    Ok(Ok(()))
}

pub(in crate::web) fn serve(
    db: &Connection,
    path: &Path,
    id: i64,
    editions: &Editions,
    client: Option<Ipv4Addr>,
    can_ansible: bool,
    input: Option<&[u8]>,
) -> Result<Reply, ErrorBox> {
    let unavailable = || render(id, &format!("<p>{UNAVAILABLE}</p>"), StatusCode::CONFLICT);
    let missing = || render(id, "<p>Cible introuvable.</p>", StatusCode::NOT_FOUND);
    if let Some(form) = input {
        return Ok(match assign(path, id, editions, client, can_ansible, form)? {
            Ok(()) => redirect(
                StatusCode::SEE_OTHER,
                format!("/admin/inventaire/{id}/install/windows"),
            ),
            Err(refusal) => {
                let mut message = String::from("<p>");
                escape(&mut message, &refusal.message);
                message.push_str("</p>");
                render(id, &message, refusal.status)
            }
        });
    }

    let Some(device) = Device::get(db, id)? else {
        return Ok(missing());
    };
    let mut html = String::new();
    if let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) {
        if binding.device == id {
            html.push_str(if binding.plan.as_ref().is_some_and(|plan| plan.first_boot) {
                "<p>Premier démarrage sur disque confirmé · <strong>"
            } else if binding.plan.as_ref().is_some_and(|plan| plan.applied) {
                "<p>Image appliquée. Redémarrage sur disque demandé · <strong>"
            } else if binding.served {
                "<p>Dernière édition WinPE servie · <strong>"
            } else {
                "<p>Édition WinPE affectée à cette cible · <strong>"
            });

            escape(&mut html, editions.label(&binding.edition).unwrap_or(&binding.edition));
            html.push_str("</strong></p>");
            if let Some(plan) = &binding.plan {
                html.push_str(if plan.unattended.is_some() {
                    "<p>Mode · Configuration Windows automatique</p>"
                } else {
                    "<p>Mode · Assistant Windows interactif</p>"
                });
                if let Some(provisioning) = &plan.provisioning {
                    html.push_str("<p>Playbook Ansible · <strong>");
                    escape(&mut html, &provisioning.role);
                    html.push_str("</strong> après l’ouverture de SSH au serveur TWT Deploy</p>");
                }
            }
            if !binding.served {
                write!(
                    html,
                    r#"<form method="post" action="/admin/inventaire/{id}/install/windows">
<button class="button--quiet" name="preset" value="clear">Retirer l’affectation</button></form>"#
                )?;
            }
        }
    }
    if target(&device, client).is_none() {
        if html.is_empty() {
            return Ok(unavailable());
        }
        return Ok(render(id, &html, StatusCode::OK));
    }
    let mut statement = db.prepare(
        "SELECT id,name,COALESCE(version_full,'') FROM presets
         WHERE distro='windows' AND variant=?1 ORDER BY name,id",
    )?;
    let mut rows = statement.query([deployment_model::VARIANT])?;
    let mut options = String::new();
    while let Some(row) = rows.next()? {
        let edition: String = row.get(2)?;
        let from_iso = deployment_model::windows_iso_edition(&edition).is_some();
        if editions.contains(&edition) && (from_iso || client.is_some()) {
            let stock = match (from_iso, editions.server(&edition)) {
                (true, true) => " data-winpe-stock data-winpe-server",
                (true, false) => " data-winpe-stock",
                (false, _) => "",
            };
            write!(
                options,
                r#"<option value="{}"{stock}>"#,
                row.get::<_, i64>(0)?
            )?;
            escape(&mut options, &row.get::<_, String>(1)?);
            options.push_str("</option>");
        }
    }
    if options.is_empty() {
        html.push_str(r#"<p>Aucun modèle Windows ne dispose d’un média WinPE prêt.</p><a class="button" href="/presets/new/windows">Créer un modèle Windows</a>"#);
    } else {
        write!(
            html,
            r#"<form class="panel panel--form form-stack" method="post" action="/admin/inventaire/{id}/install/windows">
<label>Modèle d’installation <select name="preset" required data-winpe-preset><option value="">Choisir un modèle</option>{options}</select></label>
<fieldset data-winpe-disk><legend>Disque Windows</legend>
<label>Disque à partitionner <select name="disk"><option value="">Sélectionner un disque</option>"#
        )?;
        for (path, serial, _) in disks(&device) {
            write!(
                html,
                r#"<option value="{path}:{serial}">{path} · {}</option>"#,
                device.identity_label(&serial)
            )?;
        }
        html.push_str(r#"</select></label>
<p>WinPE vérifiera l’identité du disque avant de l’effacer : numéro de série, WWID ou, à défaut, qu’il est le seul présent et de la même taille.</p>
<label class="check-label"><input type="checkbox" name="confirm" value="yes"> Confirmer l’effacement de ce disque</label></fieldset>
<fieldset hidden disabled data-winpe-setup><legend>Configuration initiale de Windows</legend>
<label class="check-label"><input type="radio" name="setup_mode" value="interactive" checked> Laisser l’assistant Windows configurer le poste</label>
<p>L’utilisateur choisira ses réglages et son compte sur le poste au premier démarrage.</p>
<label class="check-label"><input type="radio" name="setup_mode" value="unattended"> Configurer Windows automatiquement</label>
<p>Windows s’installera sans écran de configuration et présentera l’écran de connexion.</p>
<fieldset hidden disabled data-winpe-account><legend>Compte local et poste</legend>
<label>Identifiant <input name="username" type="text" autocomplete="off" maxlength="20" pattern="[A-Za-z0-9._\-]{1,20}"></label>
<label>Mot de passe <input name="password" type="password" autocomplete="new-password" minlength="8" maxlength="127"></label>
<label>Nom du poste <input name="computer_name" type="text" maxlength="15" pattern="[A-Za-z0-9\-]{1,15}"></label>
<label>Langue du média Windows <select name="locale"><option value="">Choisir la langue de l’ISO</option>"#);
        for (code, label) in LOCALES {
            write!(html, r#"<option value="{code}">{label}</option>"#)?;
        }
        html.push_str(r#"</select></label>
</fieldset>
<fieldset hidden disabled data-winpe-server-account><legend>Serveur et compte Administrator</legend>
<label>Nom du serveur <input name="computer_name" type="text" maxlength="15" pattern="[A-Za-z0-9\-]{1,15}"></label>
<label>Mot de passe du compte Administrator <input name="password" type="password" autocomplete="new-password" minlength="8" maxlength="127"></label>
<p>Au moins huit caractères, dont trois types parmi majuscules, minuscules, chiffres et symboles, sans le nom du compte Administrator.</p>
<label>Langue du média Windows <select name="locale"><option value="">Choisir la langue de l’ISO</option>"#);
        for (code, label) in LOCALES {
            write!(html, r#"<option value="{code}">{label}</option>"#)?;
        }
        html.push_str(r#"</select></label>
<label>Clé de produit <input name="product_key" type="text" autocomplete="off" spellcheck="false" maxlength="40" placeholder="XXXXX-XXXXX-XXXXX-XXXXX-XXXXX"></label>
<p>Facultative : laissez vide pour une ISO en licence en volume. Une ISO d’évaluation n’en accepte pas.</p>
</fieldset></fieldset>"#);
        if can_ansible {
            preset_ansible::deployment(db, &mut html, |_| "")?;
        }
        html.push_str(r#"<p>Le média sera proposé au prochain démarrage iPXE compatible.</p>
<button>Affecter le modèle à cette cible</button></form>"#);
    }
    Ok(render(id, &html, StatusCode::OK))
}

/// Ce que la nouvelle console propose à une cible UEFI amd64.
pub(in crate::web) fn options(
    db: &Connection,
    editions: &Editions,
    client: Option<Ipv4Addr>,
    id: i64,
    device: &Device,
) -> Result<Option<serde_json::Value>, ErrorBox> {
    if target(device, client).is_none() {
        return Ok(None);
    }
    let mut models = Vec::new();
    let mut statement = db.prepare(
        "SELECT id,name,COALESCE(version_full,'') FROM presets
         WHERE distro='windows' AND variant=?1 ORDER BY name,id",
    )?;
    let mut rows = statement.query([deployment_model::VARIANT])?;
    while let Some(row) = rows.next()? {
        let edition: String = row.get(2)?;
        let from_iso = deployment_model::windows_iso_edition(&edition).is_some();
        if editions.contains(&edition) && (from_iso || client.is_some()) {
            models.push(json!({
                "id": row.get::<_, i64>(0)?.to_string(),
                "name": row.get::<_, String>(1)?,
                "label": editions.label(&edition).unwrap_or(&edition),
                "server": editions.server(&edition),
                "evaluation": editions.evaluation(&edition),
                "iso": from_iso,
            }));
        }
    }
    // Le serveur ne prépare qu’un Windows à la fois : celui qui attend encore serait remplacé.
    let replaces = match serde_json::from_str::<Binding>(&setting(db, BINDING)?) {
        Ok(binding) if binding.device != id && !binding.served => Device::get(db, binding.device)?
            .map(|other| json!({"id": binding.device.to_string(), "name": other.name()})),
        _ => None,
    };
    let languages: Vec<_> = LOCALES
        .iter()
        .map(|(code, label)| json!({"code": code, "label": label}))
        .collect();
    Ok(Some(json!({"models": models, "languages": languages, "replaces": replaces})))
}

/// L’affectation WinPE de cette cible et son avancement, sans aucun de ses secrets.
pub(in crate::web) fn assignment(
    db: &Connection,
    editions: &Editions,
    id: i64,
) -> Result<serde_json::Value, ErrorBox> {
    let binding = serde_json::from_str::<Binding>(&setting(db, BINDING)?)
        .ok()
        .filter(|binding| binding.device == id);
    let Some(binding) = binding else {
        return Ok(json!({"assignment": null}));
    };
    let plan = binding.plan.as_ref();
    let expires_at = match plan {
        Some(plan) => Some(db.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?1,'unixepoch')",
            [plan.expires],
            |row| row.get::<_, String>(0),
        )?),
        None => None,
    };
    Ok(json!({"assignment": {
        "label": editions.label(&binding.edition).unwrap_or(&binding.edition),
        "unattended": plan.is_some_and(|plan| plan.unattended.is_some()),
        "playbook": plan.and_then(|plan| plan.provisioning.as_ref()).map(|provisioning| provisioning.role.clone()),
        "served": binding.served,
        "applied": plan.is_some_and(|plan| plan.applied),
        "first_boot": plan.is_some_and(|plan| plan.first_boot),
        "expires_at": expires_at,
    }}))
}

pub(in crate::web) fn binding(db: &Connection) -> rusqlite::Result<String> {
    setting(db, BINDING)
}

/// The target whose provisioning action still needs this assignment: its
/// first-boot key and its disk boot steering live only here.
pub(in crate::web) fn provisioning_active(db: &Connection) -> rusqlite::Result<Option<i64>> {
    let Ok(binding) = serde_json::from_str::<Binding>(&setting(db, BINDING)?) else {
        return Ok(None);
    };
    let Some(action) = binding.plan.and_then(|plan| plan.provisioning).and_then(|provisioning| provisioning.action) else {
        return Ok(None);
    };
    let active: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM actions WHERE id=?1 AND status IN ('pending','running'))",
        [action],
        |row| row.get(0),
    )?;
    Ok(active.then_some(binding.device))
}

pub(in crate::web) fn clear(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM settings WHERE key=?1", [BINDING])?;
    Ok(())
}

pub(super) fn revoke(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE settings SET value='revoked',updated_at=CURRENT_TIMESTAMP
         WHERE key=?1 AND CASE WHEN json_valid(value) THEN json_extract(value,'$.device')=?2 ELSE 0 END",
        params![BINDING, id],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
