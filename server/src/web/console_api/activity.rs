// SPDX-License-Identifier: AGPL-3.0-only

//! L’activité des appareils et le suivi d’une opération, pour la nouvelle console. La liste reprend
//! la table des pages HTML, inventaires compris ; les tâches du serveur ont leur propre liste.

#[cfg(test)]
mod tests;

use super::{
    device_actions::{read, refused},
    devices::{device_id, iso, operation_kind},
    error, method_not_allowed, not_found,
};
use crate::{
    connect, install,
    monitoring::Catalog,
    web::{
        access::{Account, Permission},
        activity::{self, steps, Closing},
        devices::Refusal,
        failure,
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::{Method, StatusCode};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const PAGE_SIZE: i64 = 30;
const EVENTS: i64 = 100;

// Les inventaires sans action parente n’apparaissent pas dans la table des pages HTML.
const INVENTORIES: &str = "
 UNION ALL
 SELECT d.id,'inventory','discovery',
        CASE d.discovery_status WHEN 'in_progress' THEN 'running' ELSE d.discovery_status END,
        d.machine_id,COALESCE(m.hostname,m.mac),NULL,COALESCE(d.ended_at,d.started_at,d.created_at),NULL
 FROM discoveries d JOIN machines m ON m.id=d.machine_id WHERE d.action_id IS NULL";

const TYPES: &[&str] = &["install", "wipe", "disktest", "inventory"];
const OUTCOMES: &[&str] = &[
    "pending",
    "running",
    "success",
    "failed",
    "cancelled",
    "closed",
    "skipped",
    "aborted",
    "needs_confirmation",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Confirmation {
    #[serde(default)]
    confirm: Value,
}

pub(in crate::web) enum Route {
    List,
    Detail(i64),
    Cancel(i64, Option<super::device_actions::Nothing>),
    Close(i64, Option<Confirmation>),
}

impl Route {
    /// `None` : l’adresse n’est pas une adresse d’activité.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let action = |id| device_id(id).ok_or_else(not_found);
        let segments: Vec<_> = path.split('/').collect();
        let (expected, route) = match segments[..] {
            ["activity"] => (Method::GET, Self::List),
            ["actions", id] => (Method::GET, Self::Detail(action(id)?)),
            ["actions", id, "cancel"] => (Method::POST, Self::Cancel(action(id)?, read(body))),
            ["actions", id, "close"] => (Method::POST, Self::Close(action(id)?, read(body))),
            _ => return Ok(None),
        };
        if *method == expected || (expected == Method::GET && readable) {
            Ok(Some(route))
        } else {
            Err(method_not_allowed())
        }
    }

    pub(in crate::web) fn permission(&self) -> Permission {
        match self {
            Self::List | Self::Detail(_) => Permission::ActivityRead,
            Self::Cancel(..) => Permission::Deploy,
            Self::Close(..) => Permission::ActivityClose,
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        catalog: &Catalog,
        query: &str,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::List => list(db, &Filter::parse(query)),
            // Une lecture enchaîne plusieurs requêtes : elles doivent voir le même instant.
            Self::Detail(id) => {
                let snapshot = db.unchecked_transaction()?;
                detail(&snapshot, account, catalog, *id)
            }
            Self::Cancel(id, Some(_)) => cancel(path, *id),
            Self::Close(id, Some(confirmation)) if confirmation.confirm == Value::Bool(true) => {
                close(path, *id)
            }
            Self::Close(_, Some(_)) => Ok(refused(&Refusal::unconfirmed(
                "Confirmez la clôture du suivi.",
            ))),
            Self::Cancel(_, None) | Self::Close(_, None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
        }
    }
}

#[derive(Default)]
struct Filter {
    kind: &'static str,
    outcome: &'static str,
    device: i64,
    pattern: String,
    page: i64,
}

impl Filter {
    fn parse(query: &str) -> Self {
        let mut filter = Self {
            page: 1,
            ..Self::default()
        };
        let known = |values: &[&'static str], value: &str| {
            values.iter().copied().find(|known| *known == value)
        };
        for (name, value) in form_urlencoded::parse(query.as_bytes()) {
            match name.as_ref() {
                "type" => filter.kind = known(TYPES, &value).unwrap_or_default(),
                "status" => filter.outcome = known(OUTCOMES, &value).unwrap_or_default(),
                "device" => filter.device = device_id(&value).unwrap_or_default(),
                "page" => filter.page = value.parse().unwrap_or(1).clamp(1, i64::from(u32::MAX)),
                "q" => {
                    let search: String = value.trim().chars().take(120).collect();
                    filter.pattern = if search.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "%{}%",
                            search
                                .replace('!', "!!")
                                .replace('%', "!%")
                                .replace('_', "!_")
                        )
                    };
                }
                _ => {}
            }
        }
        filter
    }
}

/// Un jalon est enregistré `checkpoint:<code> <charge JSON>` : la console n’en montre que le motif
/// d’erreur, s’il y en a un. Les autres messages passent tels quels.
fn readable(message: String) -> Option<String> {
    let Some(checkpoint) = message.strip_prefix("checkpoint:") else {
        return Some(message);
    };
    let (_, payload) = checkpoint.split_once(' ')?;
    let payload: Value = serde_json::from_str(payload).ok()?;
    payload["error"]
        .as_str()
        .or_else(|| payload["raison"].as_str())
        .map(str::to_owned)
}

/// Les opérations des appareils qui répondent au filtre, les plus récentes d’abord.
fn entries(
    db: &Connection,
    kind: &str,
    outcome: &str,
    device: i64,
    pattern: &str,
    limit: i64,
    offset: i64,
) -> rusqlite::Result<Vec<Value>> {
    let closed = activity::closed_sql("activity.id", "activity.machine_id");
    let (created, updated, ended) = (
        iso("x.created_at"),
        iso("e.updated_at"),
        iso("x.ended_at"),
    );
    let sql = format!(
        "{}, entry AS (
           SELECT activity.*,CASE WHEN source='action' AND status='cancelled' AND {closed}
                  THEN 'closed' ELSE status END AS outcome
           FROM activity WHERE source<>'job'
         )
         SELECT e.source,e.id,e.kind,e.outcome,e.machine_id,COALESCE(NULLIF(m.hostname,''),m.mac),
                e.author,e.message,{created},{updated},{ended}
         FROM entry e JOIN machines m ON m.id=e.machine_id
         LEFT JOIN actions x ON e.source='action' AND x.id=e.id
         WHERE (?1='' OR e.outcome=?1)
           AND (?2='' OR (?2='install' AND e.kind IN ('install','install_only','reinstall'))
                OR (?2='wipe' AND e.kind IN ('wipe','wipe_only'))
                OR (?2='disktest' AND e.kind='disktest')
                OR (?2='inventory' AND e.kind='discovery'))
           AND (?3=0 OR e.machine_id=?3)
           AND (?4='' OR m.hostname LIKE ?4 ESCAPE '!' OR m.mac LIKE ?4 ESCAPE '!'
                OR e.author LIKE ?4 ESCAPE '!' OR e.message LIKE ?4 ESCAPE '!')
         ORDER BY e.updated_at DESC,e.source,e.id DESC LIMIT ?5 OFFSET ?6",
        activity::sources(INVENTORIES)
    );
    db.prepare(&sql)?
        .query_map(
            params![outcome, kind, device, pattern, limit, offset],
            |row| {
                Ok(json!({
                    "source": row.get::<_, String>(0)?,
                    "id": row.get::<_, i64>(1)?.to_string(),
                    "kind": operation_kind(&row.get::<_, String>(2)?),
                    "outcome": row.get::<_, String>(3)?,
                    "device": {
                        "id": row.get::<_, i64>(4)?.to_string(),
                        "name": row.get::<_, String>(5)?,
                    },
                    "author": row.get::<_, Option<String>>(6)?.filter(|author| !author.is_empty()),
                    "message": row.get::<_, Option<String>>(7)?.and_then(readable)
                        .filter(|message| !message.is_empty()),
                    "created_at": row.get::<_, Option<String>>(8)?,
                    "updated_at": row.get::<_, Option<String>>(9)?,
                    "ended_at": row.get::<_, Option<String>>(10)?,
                }))
            },
        )?
        .collect()
}

fn list(db: &Connection, filter: &Filter) -> Result<Reply, ErrorBox> {
    let mut items = entries(
        db,
        filter.kind,
        filter.outcome,
        filter.device,
        &filter.pattern,
        PAGE_SIZE + 1,
        (filter.page - 1) * PAGE_SIZE,
    )?;
    let has_more = items.len() > PAGE_SIZE as usize;
    items.truncate(PAGE_SIZE as usize);
    json_reply(
        StatusCode::OK,
        json!({"items": items, "page": filter.page, "has_more": has_more}),
    )
}

/// La date de SQLite, en ISO 8601.
pub(super) fn utc(date: &str) -> String {
    format!("{}Z", date.replacen(' ', "T", 1))
}

fn state_name(state: steps::State) -> &'static str {
    match state {
        steps::State::Done => "done",
        steps::State::Current => "current",
        steps::State::Waiting => "waiting",
        steps::State::Failed => "failed",
        steps::State::Unreported => "unreported",
        steps::State::Upcoming => "upcoming",
        steps::State::Unreached => "unreached",
    }
}

fn detail(
    db: &Connection,
    account: &Account,
    catalog: &Catalog,
    id: i64,
) -> Result<Reply, ErrorBox> {
    let closed = activity::closed_sql("a.id", "a.machine_id");
    let (created, ended) = (iso("a.created_at"), iso("a.ended_at"));
    let Some((action_type, status, closed, machine, name, author, created, ended)) = db
        .query_row(
            &format!(
                "SELECT a.type,a.status,{closed},m.id,COALESCE(NULLIF(m.hostname,''),m.mac),
                        a.created_by,{created},{ended}
                 FROM actions a JOIN machines m ON m.id=a.machine_id WHERE a.id=?1"
            ),
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(not_found());
    };
    let kind = operation_kind(&action_type);
    let catalog_steps = catalog.get(&action_type).map_or(&[][..], Vec::as_slice);
    let progress = steps::Progress::read(db, id, catalog_steps, &status)?;
    let entries = progress.entries();
    let ansible_failed = status == "failed" && activity::ansible_failed(db, id)?;

    let failure = if status == "failed" {
        let step = progress.failed_step().filter(|_| !ansible_failed);
        let cause = failure::explain(step.map(|step| step.code()), ansible_failed);
        let reported: Option<String> = db
            .query_row(
                "SELECT message FROM machine_events WHERE action_id=?1 AND level='error'
                 ORDER BY id DESC LIMIT 1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .and_then(readable);
        // Le signal de partitionnement peut précéder la première écriture.
        let (partitioning_reported, disk_erased): (bool, bool) = if kind == "install" {
            db.query_row(
                "SELECT
                    EXISTS(SELECT 1 FROM machine_events
                           WHERE action_id=?1 AND checkpoint='partitioning_started' AND level='info'),
                    EXISTS(SELECT 1 FROM wipes WHERE action_id=?1 AND wipe_status='success')",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
        } else {
            (false, false)
        };
        Some(json!({
            "step": step.map(|step| step.code()),
            "message": cause.message,
            "explanation": cause.explanation,
            "remedies": cause.remedies,
            "reported": reported,
            "partitioning_reported": partitioning_reported,
            "disk_erased": disk_erased,
        }))
    } else {
        None
    };

    let steps: Vec<_> = entries
        .iter()
        .map(|entry| {
            json!({
                "code": entry.step.code(),
                "label": entry.step.label(),
                "state": state_name(entry.state),
                "long": entry.step.starts_work(),
                "assumed": entry.assumed,
                "at": entry.at.map(utc),
            })
        })
        .collect();

    let (event_at, events_limit) = (iso("created_at"), EVENTS);
    let events = db
        .prepare(&format!(
            "SELECT {event_at},level,message FROM machine_events WHERE action_id=?1
             ORDER BY id DESC LIMIT {events_limit}"
        ))?
        .query_map([id], |row| {
            Ok(json!({
                "at": row.get::<_, Option<String>>(0)?,
                "level": row.get::<_, String>(1)?,
                "message": row.get::<_, String>(2)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let logs = account.allows(Permission::Logs);
    let (install_log, ansible_log) = if logs {
        activity::journals(db, id)?
    } else {
        (false, false)
    };
    let downloads: Vec<_> = [(install_log, "install"), (ansible_log, "ansible")]
        .into_iter()
        .filter_map(|(available, name)| available.then_some(name))
        .collect();

    let terminal = matches!(status.as_str(), "success" | "failed" | "cancelled");
    let scheduled = install::scheduled(db, machine)? == Some(id);
    let reschedule = match (status.as_str(), ansible_failed) {
        ("failed", true) => account.allows(Permission::Ansible).then_some("ansible"),
        ("failed", false) => steps::reschedule(&action_type)
            .filter(|(permission, ..)| account.allows(*permission))
            .map(|_| kind),
        _ => None,
    };

    json_reply(
        StatusCode::OK,
        json!({
            "id": id.to_string(),
            "kind": kind,
            "outcome": match status.as_str() {
                "cancelled" if closed => "closed",
                other => other,
            },
            "device": {"id": machine.to_string(), "name": name},
            "author": author.filter(|author| !author.is_empty()),
            "created_at": created,
            "ended_at": ended,
            "last_signal_at": progress.last_signal().map(utc),
            "steps": steps,
            "failure": failure,
            "ansible_failed": ansible_failed,
            "events": events,
            "disks": disks(db, id, kind)?,
            "log": if logs { log(db, id, kind)? } else { None },
            "downloads": downloads,
            "actions": {
                "cancel": scheduled && account.allows(Permission::Deploy),
                "close": !terminal && !scheduled && account.allows(Permission::ActivityClose),
                "reschedule": reschedule,
            },
        }),
    )
}

fn disks(db: &Connection, action: i64, kind: &str) -> Result<Vec<Value>, ErrorBox> {
    if kind == "disktest" {
        let test: Option<i64> = db
            .query_row(
                "SELECT id FROM disk_tests WHERE action_id=?1 ORDER BY id DESC LIMIT 1",
                [action],
                |row| row.get(0),
            )
            .optional()?;
        let Some(test) = test else {
            return Ok(Vec::new());
        };
        return Ok(activity::disk_measures(db, test)?
            .into_iter()
            .map(|measure| {
                json!({
                    "disk": measure.disk,
                    "mode": measure.mode,
                    "percent": measure.percent,
                    "pass": measure.pass,
                    "bad_blocks": measure.bad_blocks,
                    "eta_seconds": measure.eta_seconds,
                })
            })
            .collect());
    }
    if kind != "wipe" {
        return Ok(Vec::new());
    }
    let wipe: Option<(String, String, String)> = db
        .query_row(
            "SELECT disks_json,wipe_mode,COALESCE(log,'') FROM wipes WHERE action_id=?1 ORDER BY id DESC LIMIT 1",
            [action],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((disks, overall, log)) = wipe else {
        return Ok(Vec::new());
    };
    let disks: Value = serde_json::from_str(&disks).unwrap_or_default();
    let mut progress = wipe_progress(&log).into_iter();
    Ok(crate::pxe::array_values(&disks)
        .filter_map(|disk| {
            // Les lignes héritées de PHP peuvent ne porter que le chemin, sans mode par disque.
            let name = disk.as_str().or_else(|| disk["name"].as_str())?;
            let mode = match disk["mode"].as_str().unwrap_or(&overall) {
                "full" => "Effacement complet",
                _ => "Effacement rapide",
            };
            Some(json!({
                "disk": name,
                "mode": mode,
                "percent": progress.next().flatten(),
                "pass": null, "bad_blocks": null, "eta_seconds": null,
            }))
        })
        .collect())
}

// Début et fin d’un effacement rapide, en Mo, comme dans `wipe.sh`.
const WIPED_START: u64 = 10_240;
const WIPED_END: u64 = 4_096;

/// L’avancement de chaque disque, dans l’ordre de la demande. `wipe.sh` ne l’écrit que dans son
/// journal, et un disque peut y avoir changé de nom depuis l’inventaire : seul l’ordre le désigne.
fn wipe_progress(log: &str) -> Vec<Option<u64>> {
    let mut disks = Vec::new();
    let mut lines = log
        .lines()
        .map(|line| line.split_once("] ").map_or(line, |(_, text)| text).trim())
        .peekable();
    while let Some(text) = lines.next() {
        if let Some((disk, _)) = text
            .strip_prefix("Disque ")
            .and_then(|header| header.split_once(" (mode="))
        {
            // wipe.sh annonce le disque juste avant de signaler que sa taille est illisible.
            let unreadable = lines.peek().is_some_and(|next| {
                next.strip_prefix("[BLOCKED] ")
                    .and_then(|blocked| blocked.strip_suffix(" : taille illisible"))
                    == Some(disk)
            });
            if unreadable {
                lines.next();
            }
            disks.push((!unreadable).then_some(0));
        } else if text.starts_with("[SKIP] /dev/") || text.starts_with("[BLOCKED] ") {
            disks.push(None);
        } else if let Some(current) = disks.last_mut() {
            if text.starts_with('✓') {
                *current = Some(100);
            } else if let Some(percent) = written(text) {
                *current = Some(percent.min(99));
            }
        }
    }
    disks
}

/// `partial-end (/dev/sda) : 1024 / 4096 MB (25%)`
fn written(text: &str) -> Option<u64> {
    let (label, measure) = text.rsplit_once(" : ")?;
    let (done, total) = measure.split_once(" MB (")?.0.split_once(" / ")?;
    let (done, total): (u64, u64) = (done.parse().ok()?, total.parse().ok()?);
    let (done, total) = if label.starts_with("partial-start") {
        (done, WIPED_START + WIPED_END)
    } else if label.starts_with("partial-end") {
        (WIPED_START + done, WIPED_START + WIPED_END)
    } else {
        (done, total)
    };
    (done * 100).checked_div(total)
}

// La fin du journal d’un effacement ou d’un test : les autres se téléchargent.
fn log(db: &Connection, action: i64, kind: &str) -> rusqlite::Result<Option<String>> {
    let table = match kind {
        "wipe" => "wipes",
        "disktest" => "disk_tests",
        _ => return Ok(None),
    };
    Ok(db
        .query_row(
            &format!(
                "SELECT COALESCE(substr(log,-65536),'') FROM {table} WHERE action_id=?1
                 ORDER BY id DESC LIMIT 1"
            ),
            [action],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .filter(|log| !matches!(log.as_str(), "" | "0")))
}

fn writer(path: &Path) -> rusqlite::Result<Connection> {
    connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
}

fn device_status(db: &Connection, machine: i64) -> rusqlite::Result<String> {
    db.query_row("SELECT status FROM machines WHERE id=?1", [machine], |row| {
        row.get(0)
    })
}

fn cancel(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    let mut db = writer(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(machine) = tx
        .query_row("SELECT machine_id FROM actions WHERE id=?1", [id], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    else {
        return Ok(not_found());
    };
    if !install::cancel_scheduled(&tx, id)? {
        return Ok(refused(&Refusal::conflict(
            "",
            "Cette installation a déjà commencé ou n’est plus en attente. Rien n’a été annulé.",
        )));
    }
    let status = device_status(&tx, machine)?;
    tx.commit()?;
    json_reply(StatusCode::OK, json!({"device_status": status}))
}

fn close(path: &Path, id: i64) -> Result<Reply, ErrorBox> {
    let mut db = writer(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some((machine, closing)) = activity::close_tracking(&tx, id)? else {
        return Ok(not_found());
    };
    let outcome_unknown = match closing {
        Closing::Cancelled => false,
        Closing::Closed => true,
        Closing::Finished => {
            return Ok(refused(&Refusal::conflict(
                "",
                "Cette opération est déjà terminée.",
            )))
        }
    };
    let status = device_status(&tx, machine)?;
    tx.commit()?;
    json_reply(
        StatusCode::OK,
        json!({"device_status": status, "outcome_unknown": outcome_unknown}),
    )
}
