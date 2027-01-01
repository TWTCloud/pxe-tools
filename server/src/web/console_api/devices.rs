// SPDX-License-Identifier: AGPL-3.0-only

mod inventory;
#[cfg(test)]
mod tests;

use super::{error, method_not_allowed, not_found};
use crate::{
    ansible_hosts, connect, deployment_model, grub, install,
    pxe::normalize_mac,
    web::{
        access::{Account, Permission},
        activity, device_ansible,
        device_operations::Operation,
        device_settings::{self, boot_hint, Presence, PRESENCE},
        devices::{
            self,
            command_status::{self, Kind, Phase},
            diagnostics, disk_history,
            readiness::Blocker,
            scheduling, valid_hostname, wipe, Device,
        },
        fleet,
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::{
    header::{HeaderValue, CONTENT_DISPOSITION},
    Method, StatusCode,
};
use inventory::{known, text};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{collections::HashMap, path::Path};

pub(super) fn device_id(id: &str) -> Option<i64> {
    id.parse().ok().filter(|id| *id > 0)
}

pub(in crate::web) enum Route {
    List,
    Create(Value),
    Detail(i64),
    History(i64),
    Inventory(i64),
}

impl Route {
    /// `body` est absent d’une lecture.
    pub(super) fn find(path: &str, method: &Method, body: Option<Value>) -> Result<Self, Reply> {
        let device = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let read = match segments[..] {
            ["devices"] => match body {
                Some(body) if *method == Method::POST => return Ok(Self::Create(body)),
                _ => Self::List,
            },
            ["devices", id] => Self::Detail(device(id)?),
            ["devices", id, "history"] => Self::History(device(id)?),
            ["devices", id, "inventory.json"] => Self::Inventory(device(id)?),
            _ => return Err(not_found()),
        };
        if matches!(*method, Method::GET | Method::HEAD) {
            Ok(read)
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::List | Self::Detail(_) | Self::History(_) => Permission::DevicesRead,
            Self::Create(_) => Permission::DevicesEdit,
            Self::Inventory(_) => Permission::Admin,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        query: &str,
    ) -> Result<Reply, ErrorBox> {
        // Une lecture enchaîne plusieurs requêtes : elles doivent voir le même instant.
        let db = &db.unchecked_transaction()?;
        match self {
            Self::List => list(db, account, &Filter::parse(query)),
            Self::Create(body) => create(path, body),
            Self::Detail(id) => detail(db, *id, account),
            Self::History(id) => history(db, *id, account),
            Self::Inventory(id) => raw_inventory(db, *id),
        }
    }
}

/// Les états affichés, dans l’ordre du tri par état, avec les groupes qui les comptent.
const STATES: &[(&str, &[&str])] = &[
    ("echec", &["attention", "failed"]),
    ("inconnu", &["attention"]),
    ("aInventorier", &["attention"]),
    ("programmee", &["attention"]),
    ("installation", &["running"]),
    ("inventaire", &["running"]),
    ("effacement", &["running"]),
    ("diagnostic", &["running"]),
    ("pret", &["ready"]),
    ("attendu", &[]),
    ("installe", &["installed"]),
];
const ALL: &str = "all";
const GROUPS: &[&str] = &[ALL, "ready", "attention", "running", "installed", "failed"];
const ORDERS: &[(&str, &str)] = &[
    ("state", "wanted.key,d.name COLLATE NOCASE,d.id"),
    ("name", "d.name COLLATE NOCASE,d.id"),
    ("recent", "d.created_at DESC,d.id DESC"),
    // Dernière apparition : l’inventaire ou le démarrage réseau, le plus récent des deux.
    (
        "seen",
        "MAX(COALESCE(d.last_seen_at,''),
             COALESCE((SELECT MAX(served_at) FROM boot_sessions WHERE machine_id=d.id),'')) DESC,d.id DESC",
    ),
];
const SIZES: &[i64] = &[25, 50, 100];

fn states_of(group: &str) -> impl Iterator<Item = &'static str> + '_ {
    STATES
        .iter()
        .filter(move |(_, groups)| group == ALL || groups.contains(&group))
        .map(|(state, _)| *state)
}

pub(super) fn iso(date: &str) -> String {
    format!("strftime('%Y-%m-%dT%H:%M:%SZ',{date})")
}

/// Les appareils avec leur état affiché, défini ici seulement : la liste, la fiche et les compteurs
/// le lisent dans cette table.
fn fleet_sql() -> String {
    let closed = install::CLOSED;
    format!(
        "WITH device AS (
           SELECT id,NULLIF(hostname,'') AS hostname,mac,status,created_at,last_seen_at,awaiting_action_until,
                  CASE WHEN json_valid(inventory_json) THEN inventory_json ELSE '{{}}' END AS inventory,
                  CASE WHEN json_valid(install_config_json) THEN install_config_json END AS config,
                  {PRESENCE}
           FROM machines
         ), observed AS (
           SELECT *,json_type(inventory,'$.inventory') IS NOT NULL
                    OR json_type(inventory,'$.disks') IS NOT NULL AS inventoried
           FROM device
         ), fleet AS (
           SELECT *,COALESCE(hostname,mac) AS name,
                  COALESCE(CAST(json_extract(inventory,'$.discovery_ip') AS TEXT),'') AS ip,
                  COALESCE(CAST(json_extract(inventory,'$.inventory.vendor') AS TEXT),'') AS vendor,
                  COALESCE(CAST(json_extract(inventory,'$.inventory.product') AS TEXT),'') AS model,
                  COALESCE(CAST(json_extract(inventory,'$.inventory.serial') AS TEXT),'') AS serial,
                  CASE status
                    WHEN 'installing' THEN iif(json_type(config,'$.{closed}') IS NULL,'installation','inconnu')
                    WHEN 'inventorying' THEN 'inventaire'
                    WHEN 'wiping' THEN 'effacement'
                    WHEN 'testing' THEN 'diagnostic'
                    WHEN 'failed' THEN 'echec'
                    WHEN 'configured' THEN 'programmee'
                    WHEN 'installed' THEN 'installe'
                    WHEN 'provisioned' THEN 'installe'
                    ELSE CASE
                      WHEN inventoried THEN iif(status='unknown','aInventorier','pret')
                      WHEN last_seen_at IS NULL
                        AND NOT EXISTS(SELECT 1 FROM boot_sessions WHERE machine_id=observed.id) THEN 'attendu'
                      ELSE 'aInventorier' END
                  END AS display_state
           FROM observed
         )"
    )
}

/// Ce que `summary` lit pour un appareil `d`.
fn summary_columns() -> String {
    let (until, created, boot, ended, at) = (
        iso("d.awaiting_action_until"),
        iso("d.created_at"),
        iso("MAX(served_at)"),
        iso("ended_at"),
        iso("COALESCE(a.ended_at,a.created_at)"),
    );
    let closed = activity::closed_sql("a.id", "a.machine_id");
    format!(
        "d.*,{until} AS until,{created} AS created,
         (SELECT {boot} FROM boot_sessions WHERE machine_id=d.id) AS last_boot,
         (SELECT {ended} FROM installations WHERE machine_id=d.id AND install_status='success'
          ORDER BY id DESC LIMIT 1) AS installed,
         a.id AS action,a.type AS action_type,a.status AS action_status,{at} AS action_at,
         {closed} AS action_closed"
    )
}

const LAST_ACTION: &str =
    "LEFT JOIN actions a ON a.id=(SELECT MAX(id) FROM actions WHERE machine_id=d.id)";

struct Filter {
    /// Absent pour `#42`, qui désigne un appareil et lui seul.
    pattern: Option<String>,
    /// Le numéro d’appareil saisi, avec ou sans `#` : il passe en tête des résultats.
    number: Option<i64>,
    group: &'static str,
    state: Option<&'static str>,
    order: &'static str,
    size: i64,
    page: i64,
}

impl Filter {
    fn parse(query: &str) -> Self {
        let mut search = String::new();
        let mut filter = Self {
            pattern: None,
            number: None,
            group: ALL,
            state: None,
            order: ORDERS[0].1,
            size: SIZES[0],
            page: 1,
        };
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let number = value.parse::<i64>().ok();
            match key.as_ref() {
                "q" => search = value.trim().chars().take(120).collect(),
                "group" => {
                    if let Some(group) = GROUPS.iter().find(|group| **group == value) {
                        filter.group = group;
                    }
                }
                "state" => filter.state = states_of(ALL).find(|state| *state == value),
                "sort" => {
                    if let Some((_, order)) = ORDERS.iter().find(|(key, _)| *key == value) {
                        filter.order = order;
                    }
                }
                "per_page" => {
                    if let Some(size) = number.filter(|size| SIZES.contains(size)) {
                        filter.size = size;
                    }
                }
                "page" => filter.page = number.unwrap_or(1).max(1),
                _ => {}
            }
        }
        let digits = search.strip_prefix('#').unwrap_or(&search);
        filter.number = Some(digits)
            .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(device_id);
        let exact = filter.number.is_some() && search.starts_with('#');
        filter.pattern = (!exact).then(|| fleet::like_pattern(&search));
        filter
    }

    fn states(&self) -> Vec<&'static str> {
        states_of(self.group)
            .filter(|state| self.state.is_none_or(|wanted| wanted == *state))
            .collect()
    }
}

fn list(db: &Connection, account: &Account, filter: &Filter) -> Result<Reply, ErrorBox> {
    let fleet = fleet_sql();
    let tally = db
        .prepare(&format!(
            "{fleet} SELECT display_state,COUNT(*) FROM fleet GROUP BY display_state"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<HashMap<String, i64>>>()?;
    let counts: Map<_, _> = GROUPS
        .iter()
        .map(|group| {
            let count: i64 = states_of(group).filter_map(|state| tally.get(state)).sum();
            ((*group).to_owned(), count.into())
        })
        .collect();
    // La position d’un état dans la liste reçue donne aussi son rang dans le tri.
    let states = json!(filter.states()).to_string();
    let matching = "FROM fleet d JOIN json_each(?1) wanted ON wanted.value=d.display_state";
    let search = "WHERE ?2='%%' OR d.id=?3 OR d.name LIKE ?2 ESCAPE '!' OR d.mac LIKE ?2 ESCAPE '!'
        OR d.ip LIKE ?2 ESCAPE '!' OR d.vendor||' '||d.model LIKE ?2 ESCAPE '!' OR d.serial LIKE ?2 ESCAPE '!'";
    let total: i64 = db.query_row(
        &format!("{fleet} SELECT COUNT(*) {matching} {search}"),
        params![states, filter.pattern, filter.number],
        |row| row.get(0),
    )?;
    let page = filter.page.min(((total + filter.size - 1) / filter.size).max(1));
    let devices = db
        .prepare(&format!(
            "{fleet} SELECT {} {matching} {LAST_ACTION} {search} ORDER BY (d.id IS ?3) DESC,{} LIMIT ?4 OFFSET ?5",
            summary_columns(),
            filter.order
        ))?
        .query_map(
            params![states, filter.pattern, filter.number, filter.size, (page - 1) * filter.size],
            |row| summary(row, account),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    json_reply(
        StatusCode::OK,
        json!({
            "devices": devices,
            "total": total,
            "page": page,
            "per_page": filter.size,
            "counts": counts,
        }),
    )
}

fn summary(row: &Row<'_>, account: &Account) -> rusqlite::Result<Value> {
    let hardware = |column: &str| -> rusqlite::Result<_> {
        let value: String = row.get(column)?;
        Ok(known(&value).map(str::to_owned))
    };
    let status: String = row.get("status")?;
    let state: String = row.get("display_state")?;
    let config = stored_config(row)?;
    let system = match state.as_str() {
        "installe" => system(&config, row.get("installed")?),
        _ => None,
    };
    let last_operation = match row.get::<_, Option<i64>>("action")? {
        Some(action) if account.allows(Permission::ActivityRead) => Some(json!({
            "id": action.to_string(),
            "kind": operation_kind(&row.get::<_, String>("action_type")?),
            "outcome": match row.get::<_, String>("action_status")?.as_str() {
                "pending" => "pending",
                "running" => "running",
                "success" => "success",
                "failed" => "failed",
                _ if row.get::<_, bool>("action_closed")? => "closed",
                _ => "cancelled",
            },
            "at": row.get::<_, Option<String>>("action_at")?,
        })),
        _ => None,
    };
    Ok(json!({
        "id": row.get::<_, i64>("id")?.to_string(),
        "number": row.get::<_, i64>("id")?,
        "hostname": row.get::<_, Option<String>>("hostname")?,
        "mac": row.get::<_, String>("mac")?,
        "ip": hardware("ip")?,
        "vendor": hardware("vendor")?.unwrap_or_default(),
        "model": hardware("model")?.unwrap_or_default(),
        "serial": hardware("serial")?.unwrap_or_default(),
        "display_state": state,
        "presence": match Presence::read(row, &status)? {
            Some(Presence::Rescue) => Some(json!({"kind": "rescue"})),
            Some(Presence::Waiting) => {
                Some(json!({"kind": "waiting", "until": row.get::<_, Option<String>>("until")?}))
            }
            // Un appareil installé garde la date de sa dernière attente : qu’elle soit passée ne dit
            // pas qu’il est éteint.
            Some(Presence::Offline) if state != "installe" => Some(json!({"kind": "offline"})),
            _ => None,
        },
        "last_boot_at": row.get::<_, Option<String>>("last_boot")?,
        "created_at": row.get::<_, Option<String>>("created")?,
        "system": system,
        "last_operation": last_operation,
    }))
}

pub(super) fn operation_kind(action_type: &str) -> &'static str {
    match action_type {
        "install" | "install_only" | "reinstall" => "install",
        "wipe" | "wipe_only" => "wipe",
        "disktest" => "disktest",
        "discovery" => "inventory",
        _ => "other",
    }
}

fn stored_config(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(row
        .get::<_, Option<String>>("config")?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Le système d’une configuration enregistrée, qui contient aussi des mots de passe : rien d’autre
/// n’en sort. Une configuration Debian ancienne n’a pas de `distro`, ou y garde son nom de code.
fn system(config: &Value, installed_at: Option<String>) -> Option<Value> {
    config.as_object().filter(|fields| !fields.is_empty())?;
    let family = if config["target_os"] == "windows" {
        "windows"
    } else {
        match config["distro"].as_str().map(str::trim).unwrap_or_default() {
            "" => "debian",
            crate::catalog::xcp_ng::FAMILY => crate::catalog::xcp_ng::FAMILY,
            distro => deployment_model::system(distro)
                .or_else(|| grub::codename(distro).map(|_| "debian"))?,
        }
    };
    let version = text(&config["version_full"]).filter(|_| family != "windows");
    Some(json!({"family": family, "version": version, "installed_at": installed_at}))
}

fn detail(db: &Connection, id: i64, account: &Account) -> Result<Reply, ErrorBox> {
    let Some(device) = Device::get(db, id)? else {
        return Ok(not_found());
    };
    let (mut sheet, config, inventoried, last_action) = db.query_row(
        &format!(
            "{} SELECT {} FROM fleet d {LAST_ACTION} WHERE d.id=?1",
            fleet_sql(),
            summary_columns()
        ),
        [id],
        |row| {
            Ok((
                summary(row, account)?,
                stored_config(row)?,
                row.get::<_, bool>("inventoried")?,
                row.get::<_, Option<String>>("action_type")?,
            ))
        },
    )?;
    let planned = match sheet["display_state"].as_str().unwrap_or_default() {
        "programmee" | "installation" | "inconnu" => true,
        // Un test ou un effacement ne prévoit rien : la configuration est celle du système en place.
        "diagnostic" => install::scheduled(db, id)?.is_some(),
        "echec" => last_action.is_some_and(|action| operation_kind(&action) == "install"),
        _ => false,
    };
    let shows_preset = (planned || sheet["display_state"] == "installe")
        && account.allows(Permission::PresetsRead);
    let blockers = devices::install_blockers(db, id, &device)?;
    let reservation = db
        .query_row(
            "SELECT address,subnet FROM dhcp_reservations WHERE machine_id=?1",
            [id],
            |row| {
                Ok(json!({"address": row.get::<_, String>(0)?, "subnet": row.get::<_, String>(1)?}))
            },
        )
        .optional()?;
    let received = iso(
        "CASE WHEN json_valid(inventory_json) THEN json_extract(inventory_json,'$.discovered_at') END",
    );
    db.query_row(
        &format!(
            "SELECT m.notes,m.boot_mode,m.local_boot_source,{received},p.id,p.name,p.description,
                    m.inventory_json
             FROM machines m LEFT JOIN presets p ON p.id=m.preset_id WHERE m.id=?1"
        ),
        [id],
        |row| {
            sheet["notes"] = row.get::<_, Option<String>>(0)?.into();
            sheet["boot_mode"] = row.get::<_, String>(1)?.into();
            sheet["local_boot_source"] = row.get::<_, String>(2)?.into();
            let received_at = row.get(3)?;
            sheet["boot_hint"] = row
                .get::<_, Option<String>>(7)?
                .filter(|_| inventoried)
                .and_then(|raw| boot_hint(&raw))
                .into();
            sheet["inventory"] = inventoried
                .then(|| inventory::sheet(&device.inventory, received_at))
                .into();
            sheet["preset"] = match row.get::<_, Option<i64>>(4)? {
                Some(preset) if shows_preset => json!({
                    "id": preset.to_string(),
                    "name": row.get::<_, String>(5)?,
                    "description": row.get::<_, Option<String>>(6)?,
                }),
                _ => Value::Null,
            };
            Ok(())
        },
    )?;
    sheet["domain"] = device.domain.as_deref().and_then(known).into();
    sheet["architecture"] = device
        .arch
        .as_deref()
        .filter(|arch| matches!(*arch, "amd64" | "arm64"))
        .into();
    sheet["planned_system"] = planned.then(|| system(&config, None)).flatten().into();
    sheet["access"] = devices::planned_access(db, id)?
        .map(|access| {
            json!({"account": access.login, "root_login": access.root_login, "ssh_keys": access.keys})
        })
        .into();
    sheet["pending_request"] = pending_request(db, id, &device, account)?;
    sheet["actions"] = actions(db, id, &device, account, &blockers, reservation.is_some())?;
    sheet["ansible"] = device_ansible::sheet(
        db,
        id,
        &device.status,
        device.rescue,
        &config,
        account.allows(Permission::Ansible),
    )?;
    sheet["blockers"] = blockers
        .iter()
        .map(|blocker| json!({"code": blocker.code, "message": blocker.reason}))
        .collect();
    sheet["reservation"] = reservation.into();
    json_reply(StatusCode::OK, sheet)
}

fn pending_request(
    db: &Connection,
    id: i64,
    device: &Device,
    account: &Account,
) -> rusqlite::Result<Value> {
    let Some(command) = command_status::last(db, id, device)? else {
        return Ok(Value::Null);
    };
    Ok(json!({
        "kind": match command.kind {
            Kind::Reboot => "reboot",
            Kind::Shutdown => "shutdown",
            Kind::Rediscover => "rediscover",
            Kind::Rescue => "rescue",
        },
        "phase": match command.phase {
            Phase::Queued => "queued",
            Phase::Sending => "sending",
            Phase::WaitingDevice => "waiting_device",
            Phase::Sent => "sent",
            Phase::Failed => "failed",
        },
        "job_id": command.job.filter(|_| account.allows(Permission::JobsRead)).map(|job| job.to_string()),
        "cancellable": command_status::cancellable(command.phase, &device.status)
            && account.allows(Permission::Power),
    }))
}

/// Les actions de la fiche : nulles sans le droit, sinon permises ou refusées avec la raison que le
/// moteur opposerait à la demande.
fn actions(
    db: &Connection,
    id: i64,
    device: &Device,
    account: &Account,
    blockers: &[Blocker],
    reserved: bool,
) -> rusqlite::Result<Value> {
    use Permission::*;
    let action = |permission, refusal: Option<&str>| {
        account.allows(permission).then(
            || json!({"allowed": refusal.is_none(), "reason": refusal.map(str::trim_end)}),
        )
    };
    let operation =
        |operation: Operation| operation.refusal(db, id, &device.status, device.rescue);
    let unscheduled = install::scheduled(db, id)?
        .is_none()
        .then_some("Aucune installation programmée à annuler.");
    let untested = diagnostics::active(db, id)?
        .is_none()
        .then_some(diagnostics::NO_TEST);
    let absent = (!device_settings::discovering(db, id)?).then_some(device_settings::NOT_DISCOVERING);
    let no_disk = device.disks().next().is_none();
    let unreserved = (!reserved).then_some("Aucune adresse n’est réservée pour cet appareil.");
    Ok(json!({
        "install": action(Deploy, blockers.first().map(|blocker| blocker.reason)),
        "cancel_install": action(Deploy, unscheduled),
        "reboot": action(Power, operation(Operation::Reboot)?),
        "shutdown": action(Power, operation(Operation::Shutdown)?),
        "rediscover": action(Power, operation(Operation::Rediscover)?),
        "rescue": action(Admin, operation(Operation::Rescue)?),
        "rescue_exit": action(Admin, operation(Operation::ExitRescue)?),
        "identify": action(Power, absent),
        "disktest": action(Disks, diagnostics::refusal(db, id, device)?.or(no_disk.then_some(diagnostics::NO_DISK))),
        "cancel_disktest": action(Disks, untested),
        "wipe": action(Wipe, wipe::refusal(db, id, device)?.or(no_disk.then_some(wipe::NO_DISK))),
        "remove_reservation": action(Deploy, devices::reservation_refusal(db, id)?.or(unreserved)),
        "save_model": action(PresetsEdit, scheduling::model_refusal(db, id)?),
        "correct_status": action(DevicesEdit, None),
        "delete": action(DevicesDelete, None),
    }))
}

fn history(db: &Connection, id: i64, account: &Account) -> Result<Reply, ErrorBox> {
    let Some(device) = Device::get(db, id)? else {
        return Ok(not_found());
    };
    let rows = |sql: String, row: fn(&Row<'_>) -> rusqlite::Result<Value>| {
        if !account.allows(Permission::ActivityRead) {
            return Ok(None);
        }
        db.prepare(&sql)?
            .query_map([id], row)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map(Some)
    };
    let boots = rows(
        format!(
            "SELECT {},client_ip,default_menu,selected_menu,{} FROM boot_sessions
             WHERE machine_id=?1 ORDER BY id DESC LIMIT 12",
            iso("served_at"),
            iso("selected_at")
        ),
        |row| {
            Ok(json!({
                "served_at": row.get::<_, Option<String>>(0)?,
                "client_ip": row.get::<_, Option<String>>(1)?,
                "default_menu": row.get::<_, String>(2)?,
                "selected_menu": row.get::<_, Option<String>>(3)?,
                "selected_at": row.get::<_, Option<String>>(4)?,
            }))
        },
    )?;
    let events = rows(
        format!(
            "SELECT {},level,message FROM machine_events WHERE machine_id=?1 ORDER BY id DESC LIMIT 25",
            iso("created_at")
        ),
        |row| {
            Ok(json!({
                "at": row.get::<_, Option<String>>(0)?,
                "level": row.get::<_, String>(1)?,
                "message": row.get::<_, String>(2)?,
            }))
        },
    )?;
    let installations = rows(
        format!(
            "SELECT id,action_id,install_status,ansible_status,{},{} FROM installations
             WHERE machine_id=?1 ORDER BY id DESC LIMIT 20",
            iso("started_at"),
            iso("ended_at")
        ),
        |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?.to_string(),
                "action_id": row.get::<_, Option<i64>>(1)?.map(|action| action.to_string()),
                "status": row.get::<_, Option<String>>(2)?,
                "ansible_status": row.get::<_, Option<String>>(3)?,
                "started_at": row.get::<_, Option<String>>(4)?,
                "ended_at": row.get::<_, Option<String>>(5)?,
            }))
        },
    )?;
    let mut date = db.prepare(&format!("SELECT {}", iso("?1")))?;
    let mut disks = Vec::new();
    for disk in disk_history::collect(db, &device)? {
        let mut tests = Vec::new();
        for test in &disk.tests {
            tests.push(json!({
                "id": test.id.to_string(),
                "at": date.query_row([&test.date], |row| row.get::<_, Option<String>>(0))?,
                "mode": test.mode,
                "grade": test.grade.rank.and_then(|rank| ["A", "B", "C", "D"].get(rank)),
                "reasons": test.grade.reasons,
                "slowdowns_measured": test.slowdowns_measured(),
            }));
        }
        disks.push(json!({"serial": disk.serial, "path": disk.path, "tests": tests}));
    }
    json_reply(
        StatusCode::OK,
        json!({
            "boots": boots,
            "events": events,
            "installations": installations,
            "disk_history": disks,
        }),
    )
}

fn raw_inventory(db: &Connection, id: i64) -> Result<Reply, ErrorBox> {
    let raw: Option<String> = db
        .query_row(
            &format!("{} SELECT inventory FROM fleet WHERE id=?1 AND inventoried", fleet_sql()),
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(not_found());
    };
    let mut reply = json_reply(StatusCode::OK, serde_json::from_str::<Value>(&raw)?)?;
    reply.headers_mut().insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"inventaire-{id}.json\""))?,
    );
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewDevice {
    #[serde(default)]
    mac: String,
    hostname: Option<String>,
}

fn create(path: &Path, body: &Value) -> Result<Reply, ErrorBox> {
    let invalid = |code, message, field| {
        Ok(error(StatusCode::UNPROCESSABLE_ENTITY, code, message, field))
    };
    // Un tableau JSON se lirait sinon comme la suite des champs.
    let request = Some(body)
        .filter(|body| body.is_object())
        .and_then(|body| NewDevice::deserialize(body).ok());
    let Some(NewDevice { mac, hostname }) = request else {
        return invalid(
            "invalid_request",
            "La demande doit contenir une adresse MAC et, au besoin, un nom d’hôte, sans autre champ.",
            None,
        );
    };
    let Some(mac) = normalize_mac(&mac) else {
        return invalid(
            "invalid_mac",
            "Cette adresse MAC n’est pas valide. Exemple : 02:00:00:00:00:01.",
            Some("mac"),
        );
    };
    let hostname = hostname.as_deref().map(str::trim).filter(|name| !name.is_empty());
    if hostname.is_some_and(|name| !valid_hostname(name)) {
        return invalid(
            "invalid_hostname",
            "Utilisez uniquement des minuscules sans accent, des chiffres et des tirets, 63 caractères au plus. Le nom ne peut pas commencer ni finir par un tiret.",
            Some("hostname"),
        );
    }
    if let Some(name) = hostname {
        let db = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        if ansible_hosts::names_other_hosts(&db, name)? {
            return invalid("invalid_hostname", ansible_hosts::RULE, Some("hostname"));
        }
    }
    match devices::add(path, &mac, hostname)? {
        Some(id) => json_reply(StatusCode::CREATED, json!({"id": id.to_string()})),
        None => Ok(error(
            StatusCode::CONFLICT,
            "taken",
            "Cette adresse MAC est déjà enregistrée.",
            Some("mac"),
        )),
    }
}
