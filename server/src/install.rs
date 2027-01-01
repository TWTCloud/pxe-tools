// SPDX-License-Identifier: AGPL-3.0-only

use crate::monitoring::Catalog;
use crate::pxe::{
    enqueue_menus, is_php_array, log_event, machine_for_mac, normalize_mac, set_machine_status,
};
use crate::{failure, ApiResult};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::net::IpAddr;
use subtle::ConstantTimeEq;

pub const LOG_CHUNK_MAX: usize = 262_144;
pub const CHECKPOINT_BODY_MAX: usize = 4_096;

pub struct Machine {
    pub id: i64,
    pub mac: String,
    pub status: String,
    pub config: Option<String>,
    pub hostname: Option<String>,
    pub domain: Option<String>,
    pub root_hash: Option<String>,
}

struct Action {
    id: i64,
    machine: i64,
    status: String,
    kind: String,
}

pub fn machine(
    db: &Connection,
    raw_mac: &str,
    secondary: bool,
) -> rusqlite::Result<Option<Machine>> {
    let Some(mac) = normalize_mac(raw_mac) else {
        return Ok(None);
    };
    let mut stmt = db.prepare(
        "SELECT id, mac, status, install_config_json, hostname, domain, root_password_hash
         FROM machines WHERE id = ? OR (? IS NULL AND mac = ?)",
    )?;
    let id = if secondary {
        let Some(id) = machine_for_mac(db, &mac)? else {
            return Ok(None);
        };
        Some(id)
    } else {
        None
    };
    stmt.query_row(params![id, id, mac], |row| {
        Ok(Machine {
            id: row.get(0)?,
            mac: row.get(1)?,
            status: row.get(2)?,
            config: row.get(3)?,
            hostname: row.get(4)?,
            domain: row.get(5)?,
            root_hash: row.get(6)?,
        })
    })
    .optional()
}

fn terminal(status: &str) -> bool {
    matches!(status, "success" | "failed" | "cancelled")
}

fn authorized_action(db: &Connection, token: &str) -> rusqlite::Result<Option<Action>> {
    if !valid_token(token) {
        return Ok(None);
    }
    db.query_row(
        "SELECT id, machine_id, type, status, token FROM actions WHERE token = ?",
        [token],
        |row| {
            let actual: String = row.get(4)?;
            if !bool::from(actual.as_bytes().ct_eq(token.as_bytes())) {
                return Ok(None);
            }
            Ok(Some(Action {
                id: row.get(0)?,
                machine: row.get(1)?,
                kind: row.get(2)?,
                status: row.get(3)?,
            }))
        },
    )
    .optional()
    .map(Option::flatten)
}

pub fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn installation_action(kind: &str) -> bool {
    matches!(kind, "reinstall" | "install_only")
}

pub fn installable_machine(machine: &Machine) -> bool {
    matches!(machine.status.as_str(), "configured" | "installing")
}

pub fn latest_action(db: &Connection, machine: i64) -> rusqlite::Result<Option<(i64, String)>> {
    db.query_row(
        "SELECT id, token FROM actions WHERE machine_id = ? AND type IN ('reinstall','install_only')
           AND status IN ('pending','running') ORDER BY id DESC LIMIT 1",
        [machine],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()
}

pub fn prior_install_actions(db: &Connection, machine: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM actions WHERE machine_id = ? AND type IN ('install_only','reinstall'))",
        [machine], |row| row.get(0),
    )
}

pub(crate) fn boot_action_available(
    db: &Connection,
    machine: i64,
    action: i64,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM actions a JOIN machines m ON m.id=a.machine_id
         WHERE a.id=?2 AND m.id=?1 AND m.status='configured' AND m.rescue_mode=0
         AND a.type IN ('install_only','reinstall') AND a.status IN ('pending','running')
         AND CASE WHEN json_valid(m.install_config_json)
             THEN json_extract(m.install_config_json,'$._pending_action_id')=a.id ELSE 0 END
         AND NOT EXISTS(SELECT 1 FROM boot_sessions b WHERE b.action_id=a.id AND b.selected_menu='install')
         AND NOT EXISTS(SELECT 1 FROM installations i WHERE i.action_id=a.id))",
        params![machine, action],
        |row| row.get(0),
    )
}

pub fn installation_closed(
    db: &Connection,
    machine: i64,
    action: Option<i64>,
) -> rusqlite::Result<bool> {
    let status = db.query_row(
        "SELECT install_status FROM installations WHERE machine_id = ? AND (?2 IS NULL OR action_id = ?2)
         ORDER BY id DESC LIMIT 1", params![machine, action], |row| row.get::<_,Option<String>>(0),
    ).optional()?;
    Ok(status.is_some_and(|s| s.as_deref() != Some("in_progress")))
}

pub fn snapshot_action(
    db: &Connection,
    machine: &Machine,
    config: &Value,
) -> rusqlite::Result<Option<i64>> {
    if let Some(action) = config
        .get("_pending_action_id")
        .filter(|value| !value.is_null())
    {
        return Ok(Some(
            action
                .as_i64()
                .unwrap_or_else(|| crate::decimal(&crate::php_string(action))),
        ));
    }
    db.query_row(
        "SELECT action_id FROM wipes WHERE machine_id = ? ORDER BY id DESC LIMIT 1",
        [machine.id],
        |row| row.get::<_, Option<i64>>(0),
    )
    .optional()
    .map(|id| id.flatten().filter(|id| *id != 0))
}

pub fn eligible(db: &Connection, machine: &Machine, action: Option<i64>) -> rusqlite::Result<bool> {
    if !installable_machine(machine) {
        return Ok(false);
    }
    if let Some(action) = action {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM actions WHERE id = ? AND machine_id = ? AND type IN ('install_only','reinstall')
             AND status IN ('pending','running'))",
            params![action, machine.id], |row| row.get(0),
        )
    } else {
        Ok(!prior_install_actions(db, machine.id)?)
    }
}

pub fn start_row(db: &Connection, machine: &Machine, action: Option<i64>) -> rusqlite::Result<i64> {
    let id = db.query_row(
        "SELECT id FROM installations WHERE machine_id = ? AND install_status = 'in_progress' ORDER BY id DESC LIMIT 1",
        [machine.id], |row| row.get::<_,i64>(0),
    ).optional()?;
    let id = if let Some(id) = id {
        if let Some(action) = action {
            db.execute("UPDATE installations SET action_id = ? WHERE id = ? AND COALESCE(action_id, 0) = 0",
                       params![action, id])?;
        }
        id
    } else {
        db.execute(
            "INSERT INTO installations (machine_id,started_at,install_status,action_id)
             VALUES (?,CURRENT_TIMESTAMP,'in_progress',?)",
            params![machine.id, action],
        )?;
        db.last_insert_rowid()
    };
    set_machine_status(db, machine.id, &machine.status, "installing")?;
    Ok(id)
}

pub fn start(db: &mut Connection, local: bool, mac: &str) -> ApiResult {
    if !local {
        return failure(404, "not found");
    }
    if normalize_mac(mac).is_none() {
        return failure(400, "mac required");
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(machine) = machine(&tx, mac, true)? else {
        return failure(404, "machine not found");
    };
    let config: Value = machine
        .config
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    if config.get("linux_deployment").is_some() {
        return failure(409, "installation not available");
    }
    let action = snapshot_action(&tx, &machine, &config)?;
    if !eligible(&tx, &machine, action)? {
        return failure(409, "installation not available");
    }
    if other_active_install(&tx, machine.id, action)? {
        return failure(409, "installation not available");
    }
    if installation_closed(&tx, machine.id, action)? {
        return failure(409, "installation already finished");
    }
    let id = start_row(&tx, &machine, action)?;
    tx.commit()?;
    Ok((200, json!({"status":"ok","installation_id":id})))
}

#[derive(Default)]
pub(crate) struct EndReport<'a> {
    pub status: &'a str,
    pub source: Option<IpAddr>,
    pub expect_first_boot: bool,
    pub ssh_fingerprint: Option<&'a str>,
    pub anaconda_log: Option<&'a str>,
}

fn contest_identity(db: &Connection, action: &Action) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO machine_events(machine_id,level,message,checkpoint,action_id)
         SELECT ?1,'warning','Identité de l’appareil contestée.', 'install_identity_contested',?2
         WHERE NOT EXISTS(SELECT 1 FROM machine_events WHERE action_id=?2
                          AND checkpoint='install_identity_contested')",
        params![action.machine, action.id],
    )?;
    Ok(())
}

fn clean_anaconda_log(log: &str) -> Option<String> {
    if log.len() > 13 * 1024 {
        return None;
    }
    let text: String = log
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let safe = text
        .lines()
        .filter(|line| {
            let line = line.to_ascii_lowercase();
            ![
                "passw",
                "pwhash",
                "rootpw",
                "iscrypted",
                "secret",
                "token",
                "credential",
                "authorization",
                "://",
                "$",
            ]
            .iter()
            .any(|marker| line.contains(marker))
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!safe.trim().is_empty()).then_some(safe)
}

pub(crate) fn end(
    db: &mut Connection,
    client_allowed: bool,
    raw_mac: &str,
    token: &str,
    report: EndReport<'_>,
) -> ApiResult {
    if normalize_mac(raw_mac).is_none() {
        return failure(400, "mac required");
    }
    if !client_allowed {
        return failure(404, "not found");
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(machine) = machine(&tx, raw_mac, true)? else {
        return failure(404, "machine not found");
    };
    let Some(action) = authorized_action(&tx, token)?
        .filter(|a| a.machine == machine.id && installation_action(&a.kind))
    else {
        return failure(404, "not found");
    };
    if crate::pxe::neighbor::foreign(&tx, report.source, machine.id)? {
        tx.commit()?;
        return failure(403, "unknown network card");
    }
    let latest = tx.query_row(
        "SELECT id, action_id, install_status FROM installations WHERE machine_id = ? ORDER BY id DESC LIMIT 1",
        [machine.id], |row| Ok((row.get::<_,i64>(0)?, row.get::<_,Option<i64>>(1)?, row.get::<_,Option<String>>(2)?)),
    ).optional()?.filter(|(_, parent, _)| *parent == Some(action.id));
    let Some((id, _, prior_status)) = latest else {
        return failure(409, "no matching installation");
    };
    let status = match report.status {
        "failed" => "failed",
        "aborted" => "aborted",
        _ => "success",
    };
    let fingerprint = report.ssh_fingerprint.filter(|value| {
        value.strip_prefix("SHA256:").is_some_and(|digest| {
            digest.len() == 43
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"+/".contains(&byte))
        })
    });
    if status == "success" && prior_status.as_deref() == Some("success") {
        if let Some(fingerprint) = fingerprint {
            let previous: Option<String> = tx
                .query_row(
                    "SELECT message FROM machine_events WHERE action_id=?1
                     AND (checkpoint='install_ssh_identity'
                          OR message GLOB 'Empreinte SSH déclarée par Debian Installer : *')
                     ORDER BY id DESC LIMIT 1",
                    [action.id],
                    |row| row.get(0),
                )
                .optional()?;
            if previous
                .as_deref()
                .and_then(|message| message.rsplit_once(" : "))
                .is_some_and(|(_, retained)| retained != fingerprint)
            {
                contest_identity(&tx, &action)?;
            }
        }
        tx.commit()?;
        if matches!(machine.status.as_str(), "installed" | "provisioned") {
            return Ok((
                200,
                json!({"status":"ok","machine_status":machine.status,"installation_id":id}),
            ));
        }
        return failure(409, "no installation in progress");
    }
    if prior_status.as_deref() != Some("in_progress")
        && !(prior_status.as_deref() == Some("aborted")
            && machine.status == "installing"
            && reopen_closed(&tx, machine.id, action.id, status)?)
    {
        return failure(409, "no installation in progress");
    }
    let ansible_status = (status == "success").then_some("pending");
    let machine_status = if status == "success" {
        "installed"
    } else {
        "failed"
    };
    let diagnostic = report
        .anaconda_log
        .filter(|_| status == "failed")
        .and_then(|log| {
            let config: Value = serde_json::from_str(machine.config.as_deref()?).ok()?;
            let source: crate::linux_install::Source =
                serde_json::from_value(config["linux_deployment"]["source"].clone()).ok()?;
            source
                .kickstart()
                .then(|| clean_anaconda_log(log))
                .flatten()
        });
    tx.execute(
        "UPDATE installations SET ended_at = CURRENT_TIMESTAMP, install_status = ?, ansible_status = ? WHERE id = ?",
        params![status, ansible_status, id],
    )?;
    if let Some(log) = diagnostic {
        tx.execute(
            "UPDATE installations SET install_log=COALESCE(install_log,'')||?1 WHERE id=?2",
            params![log, id],
        )?;
    }
    set_machine_status(&tx, machine.id, &machine.status, machine_status)?;
    if status == "failed" {
        recompute(&tx, action.id)?;
    } else if status == "success" {
        if tx.execute(
            "UPDATE machines SET local_boot_source = 'pxe' WHERE id = ? AND local_boot_source != 'pxe'",
            [machine.id],
        )? != 0 {
            log_event(&tx, machine.id, "action", "Démarrage local : activé après installation PXE réussie", None, None)?;
            enqueue_menus(&tx)?;
        }
        if report.expect_first_boot {
            log_event(
                &tx,
                machine.id,
                "info",
                "Confirmation du premier démarrage attendue",
                Some("os_first_boot_expected"),
                Some(action.id),
            )?;
        }
        if let Some(fingerprint) = fingerprint {
            let config: Value = serde_json::from_str(machine.config.as_deref().unwrap_or_default())
                .unwrap_or_default();
            if config["linux_deployment"].is_object() {
                log_event(
                    &tx,
                    machine.id,
                    "info",
                    &format!("Empreinte SSH déclarée par l’installateur : {fingerprint}"),
                    Some("install_ssh_identity"),
                    Some(action.id),
                )?;
            } else {
                log_event(
                    &tx,
                    machine.id,
                    "info",
                    &format!("Empreinte SSH déclarée par Debian Installer : {fingerprint}"),
                    None,
                    Some(action.id),
                )?;
            }
        }
    }
    tx.commit()?;
    Ok((
        200,
        json!({"status":"ok","machine_status":machine_status,"installation_id":id}),
    ))
}

pub fn machine_ready(db: &mut Connection, raw_mac: &str) -> ApiResult {
    let Some(mac) = normalize_mac(raw_mac) else {
        return failure(400, "mac required");
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(machine) = machine_for_mac(&tx, &mac)? else {
        return failure(404, "machine not found");
    };
    tx.execute(
        "UPDATE machines SET last_seen_at = CURRENT_TIMESTAMP WHERE id = ?",
        [machine],
    )?;
    log_event(
        &tx,
        machine,
        "info",
        "Appareil signalé en ligne (post-reboot, sshd up)",
        None,
        None,
    )?;
    tx.commit()?;
    Ok((200, json!({"status":"ok"})))
}

pub(crate) fn cancel_pending(db: &Connection, id: i64) -> rusqlite::Result<()> {
    close_action(db, id, true)?;
    Ok(())
}

// The machine's state before a plan, kept inside the plan so that cancelling can restore it.
pub(crate) const PREVIOUS: &str = "_previous";

pub(crate) fn remember_previous(
    db: &Connection,
    machine: i64,
    plan: &mut Value,
) -> rusqlite::Result<()> {
    plan[PREVIOUS] = db.query_row(
        "SELECT status,hostname,preset_id,local_boot_source,
                CASE WHEN json_valid(install_config_json)
                     THEN json_remove(install_config_json,'$.'||?2) ELSE install_config_json END,
                domain
         FROM machines WHERE id=?1",
        params![machine, PREVIOUS],
        |row| {
            Ok(json!({
                "status": row.get::<_, String>(0)?,
                "hostname": row.get::<_, Option<String>>(1)?,
                "preset_id": row.get::<_, Option<i64>>(2)?,
                "local_boot_source": row.get::<_, String>(3)?,
                "config": row.get::<_, Option<String>>(4)?,
                "domain": row.get::<_, Option<String>>(5)?,
            }))
        },
    )?;
    Ok(())
}

// The installation still waiting for its PXE boot: neither the installer nor a disk wipe is running.
pub(crate) fn scheduled(db: &Connection, machine: i64) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT a.id FROM actions a JOIN machines m ON m.id=a.machine_id
         WHERE m.id=?1 AND m.status IN ('configured','testing','wiping')
         AND (a.type IN ('install_only','reinstall') AND a.status='pending'
              OR a.type='reinstall' AND a.status='running')
         AND NOT EXISTS(SELECT 1 FROM installations WHERE action_id=a.id)
         AND NOT EXISTS(SELECT 1 FROM wipes WHERE action_id=a.id AND wipe_status='running')
         ORDER BY a.id DESC LIMIT 1",
        [machine],
        |row| row.get(0),
    )
    .optional()
}

pub(crate) fn cancel_scheduled(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    let Some((machine, status, wiped, plan)) = db
        .query_row(
            "SELECT m.id,m.status,
                    EXISTS(SELECT 1 FROM wipes WHERE action_id=a.id AND wipe_status='success'),
                    COALESCE((SELECT json_extract(chain_install_config_json,'$.install_config')
                              FROM wipes WHERE action_id=a.id ORDER BY id DESC LIMIT 1),
                             m.install_config_json)
             FROM actions a JOIN machines m ON m.id=a.machine_id WHERE a.id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(false);
    };
    if scheduled(db, machine)? != Some(id) {
        return Ok(false);
    }
    close_action(db, id, false)?;
    let plan: Value = plan
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let previous = &plan[PREVIOUS];
    if previous.is_object() {
        db.execute(
            "UPDATE machines SET hostname=?2,preset_id=(SELECT id FROM presets WHERE id=?3),
                    install_config_json=?4 WHERE id=?1",
            params![
                machine,
                previous["hostname"].as_str(),
                previous["preset_id"].as_i64(),
                previous["config"].as_str()
            ],
        )?;
        // A plan recorded before the domain was kept here leaves the device's one.
        if let Some(domain) = previous.get("domain") {
            db.execute(
                "UPDATE machines SET domain=?2 WHERE id=?1",
                params![machine, domain.as_str()],
            )?;
        }
    }
    let restored = match previous["status"].as_str() {
        _ if wiped => "wiped",
        Some("testing") if status != "testing" => "tested",
        Some(previous) => previous,
        None => "discovered",
    };
    set_machine_status(db, machine, &status, restored)?;
    db.execute(
        "UPDATE machines SET next_action=NULL,
                local_boot_source=CASE WHEN ?2 THEN local_boot_source
                                       ELSE COALESCE(?3,local_boot_source) END WHERE id=?1",
        params![machine, wiped, previous["local_boot_source"].as_str()],
    )?;
    log_event(
        db,
        machine,
        "action",
        "Installation programmée annulée. L’appareil ne sera pas réinstallé au prochain démarrage PXE.",
        None,
        Some(id),
    )
    .map(|()| true)
}

// The action whose tracking an administrator closed during its installation. The tables alone
// cannot tell this apart from a state correction, after which the installer's end is refused.
pub(crate) const CLOSED: &str = "_closed_action_id";

pub(crate) fn force_complete(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.execute(
        "UPDATE machines SET install_config_json=json_set(install_config_json,'$.'||?2,?1)
         WHERE json_valid(install_config_json) AND id IN
             (SELECT machine_id FROM installations WHERE action_id=?1 AND install_status='in_progress')",
        params![id, CLOSED],
    )?;
    close_action(db, id, false)
}

// A success goes back to running: the first boot and Ansible still have to finish.
fn reopen_closed(
    db: &Connection,
    machine: i64,
    action: i64,
    status: &str,
) -> rusqlite::Result<bool> {
    let closed = db.execute(
        "UPDATE machines SET install_config_json=json_remove(install_config_json,'$.'||?3)
         WHERE id=?1 AND CASE WHEN json_valid(install_config_json)
             THEN json_extract(install_config_json,'$.'||?3)=?2 ELSE 0 END
         AND NOT EXISTS(SELECT 1 FROM actions WHERE machine_id=?1 AND id>?2)",
        params![machine, action, CLOSED],
    )? != 0;
    Ok(closed
        && db.execute(
            "UPDATE actions SET status=CASE WHEN ?2 THEN 'running' ELSE 'failed' END,
                 ended_at=CASE WHEN ?2 THEN NULL ELSE CURRENT_TIMESTAMP END
             WHERE id=?1 AND status='cancelled'",
            params![action, status == "success"],
        )? != 0)
}

fn close_action(db: &Connection, id: i64, pending_only: bool) -> rusqlite::Result<bool> {
    let kind: Option<String> = db
        .query_row(
            "UPDATE actions SET status='cancelled',ended_at=CURRENT_TIMESTAMP WHERE id=?1
             AND (status='pending' OR (NOT ?2 AND status NOT IN ('success','failed','cancelled')))
             RETURNING type",
            params![id, pending_only],
            |row| row.get(0),
        )
        .optional()?;
    let Some(kind) = kind else {
        return Ok(false);
    };
    for (table, column, states) in [
        ("wipes", "wipe_status", "'pending','running'"),
        (
            "installations",
            "install_status",
            "'pending','running','installing','in_progress'",
        ),
        (
            "discoveries",
            "discovery_status",
            "'pending','running','in_progress'",
        ),
        ("disk_tests", "job_status", "'pending','running'"),
    ] {
        db.execute(
            &format!("UPDATE {table} SET {column}='aborted',ended_at=CURRENT_TIMESTAMP WHERE action_id=?1 AND {column} IN ({states})"),
            [id],
        )?;
    }
    db.execute(
        "UPDATE installations SET ansible_status='aborted' WHERE action_id=?1
         AND ansible_status IN ('pending','running','in_progress')",
        [id],
    )?;
    db.execute(
        "UPDATE init_jobs SET status='failed',message='Clôture administrative : demande en attente annulée.'
         WHERE status='pending'
         AND job_type IN ('action:reboot:'||?1,'action:ansible_retry:'||?1,'action:render_postboot:'||?1)",
        [id],
    )?;
    if installation_action(&kind) {
        enqueue_menus(db)?;
    }
    Ok(true)
}

pub fn recompute(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute(
        "WITH subjobs(status) AS (
             SELECT wipe_status FROM wipes WHERE action_id = ?1 UNION ALL
             SELECT discovery_status FROM discoveries WHERE action_id = ?1 UNION ALL
             SELECT job_status FROM disk_tests WHERE action_id = ?1 UNION ALL
             SELECT COALESCE(ansible_status, install_status) FROM installations WHERE action_id = ?1
         ), result(status) AS (
             SELECT CASE
               WHEN NOT EXISTS(SELECT 1 FROM subjobs WHERE status <> '') THEN 'pending'
               WHEN EXISTS(SELECT 1 FROM subjobs WHERE status = 'failed') THEN 'failed'
               WHEN EXISTS(SELECT 1 FROM subjobs WHERE status NOT IN ('success','no_role','')) THEN 'running'
               WHEN (SELECT type FROM actions WHERE id = ?1) = 'reinstall'
                 AND NOT EXISTS(SELECT 1 FROM installations WHERE action_id = ?1) THEN 'running'
               ELSE 'success'
             END
         )
         UPDATE actions SET status = result.status,
             ended_at = CASE WHEN result.status IN ('success','failed') THEN CURRENT_TIMESTAMP END
         FROM result WHERE id = ?1 AND actions.status <> 'cancelled'",
        [id],
    )?;
    Ok(())
}

pub struct Checkpoint<'a> {
    pub token: &'a str,
    pub mac: &'a str,
    pub code: &'a str,
    pub level: &'a str,
    pub acknowledge: bool,
    /// Sender's key for one checkpoint: resending it never records it twice.
    pub request_id: Option<&'a str>,
    pub ip: IpAddr,
    pub proxy_headers_seen: bool,
    pub body: &'a [u8],
}

pub fn checkpoint(
    db: &mut Connection,
    catalog: &Catalog,
    input: Checkpoint<'_>,
) -> rusqlite::Result<&'static str> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(action) = authorized_action(&tx, input.token)? else {
        return Ok("");
    };
    let mac = normalize_mac(input.mac);
    if !catalog
        .get(&action.kind)
        .is_some_and(|steps| steps.iter().any(|step| step.has_code(input.code)))
        || match mac {
            Some(mac) => machine_for_mac(&tx, &mac)? != Some(action.machine),
            None => true,
        }
    {
        return Ok("");
    }
    if input.code == "os_first_boot"
        && crate::pxe::neighbor::foreign(&tx, Some(input.ip), action.machine)?
    {
        tx.commit()?;
        return Ok("");
    }
    if let Some(request) = input.request_id {
        if request.len() != 32 || !request.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Ok("");
        }
        // Checked before the terminal state: a resend whose first reply was
        // lost must still be confirmed once the action has closed.
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id = ?1 AND request_id = ?2)",
            params![action.id, request],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok("accepted\n");
        }
    }
    let first_boot_ack = input.acknowledge && input.code == "os_first_boot";
    let acknowledge = first_boot_ack || input.request_id.is_some();
    if first_boot_ack
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id = ? AND checkpoint = 'os_first_boot')",
            [action.id],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok("accepted\n");
    }
    if terminal(&action.status) {
        return Ok(if acknowledge { "closed\n" } else { "" });
    }
    let mut payload =
        serde_json::from_slice::<Value>(&input.body[..input.body.len().min(CHECKPOINT_BODY_MAX)])
            .ok()
            .filter(is_php_array);
    if input.code == "os_first_boot" {
        crate::pxe::boot_events::bios_reboot(&tx, action.machine, action.id, "os_first_boot")?;
        let data = match payload.take() {
            Some(Value::Object(map)) => map,
            Some(Value::Array(items)) => items
                .into_iter()
                .enumerate()
                .map(|(index, item)| (index.to_string(), item))
                .collect(),
            _ => Default::default(),
        };
        let mut data = Value::Object(data);
        data["_observed_remote_ip"] = json!(input.ip.to_string());
        data["_received_at_unix"] = json!(crate::now());
        data["_proxy_headers_seen"] = json!(input.proxy_headers_seen);
        payload = Some(data);
    }
    let mut message = format!("checkpoint:{}", input.code);
    if let Some(data) = payload {
        message.push(' ');
        message.push_str(&data.to_string());
    }
    let level = if input.level == "error" {
        "error"
    } else {
        "info"
    };
    tx.execute(
        "INSERT INTO machine_events (machine_id, level, message, checkpoint, action_id, request_id)
         VALUES (?, ?, ?, ?, ?, ?)",
        params![
            action.machine,
            level,
            message,
            input.code,
            action.id,
            input.request_id
        ],
    )?;
    tx.execute("UPDATE actions SET status = 'running', ended_at = NULL WHERE id = ? AND status = 'pending'",
               [action.id])?;
    tx.commit()?;
    Ok(if acknowledge { "accepted\n" } else { "" })
}

pub fn append_log(
    db: &mut Connection,
    allowed: bool,
    token: &str,
    install: i64,
    seq: i64,
    body: &[u8],
) -> ApiResult {
    const CAP: usize = 5_242_880;
    const MARKER: &[u8] = b"\n[LOG TRUNCATED AT 5MB]\n";
    if !allowed {
        return failure(401, "unauthorized");
    }
    if token.is_empty() {
        return failure(401, "invalid token");
    }
    if install <= 0 {
        return failure(400, "install_id required");
    }

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(action) = authorized_action(&tx, token)? else {
        return failure(401, "invalid token");
    };
    if terminal(&action.status) {
        return failure(410, "action terminated");
    }
    let length = tx.query_row(
        "SELECT COALESCE(length(CAST(install_log AS BLOB)), 0) FROM installations WHERE id = ? AND action_id = ?",
        params![install, action.id], |row| row.get::<_, usize>(0),
    ).optional()?;
    let Some(length) = length else {
        return failure(401, "invalid token");
    };
    if body.len() > LOG_CHUNK_MAX {
        return failure(413, "chunk too large");
    }
    if body.is_empty() {
        return Ok((200, json!({"status":"ok","bytes":0,"appended":0,"seq":seq})));
    }
    let available = CAP.saturating_sub(length);
    let truncated = body.len() > available;
    let reserve = if truncated {
        available.min(MARKER.len())
    } else {
        0
    };
    let appended = body.len().min(available - reserve);
    let payload = [&body[..appended], &MARKER[..reserve]].concat();
    if !payload.is_empty() {
        tx.execute("UPDATE installations SET install_log = COALESCE(install_log, '') || CAST(? AS TEXT) WHERE id = ?",
                   params![payload, install])?;
    }
    tx.commit()?;
    let status = if truncated { "truncated" } else { "ok" };
    Ok((
        200,
        json!({"status":status,"bytes":length + payload.len(),"appended":appended,"seq":seq}),
    ))
}

pub fn ping_phase(
    db: &Connection,
    kind: &str,
    id: i64,
    phase: &str,
    status: &str,
    message: Option<&str>,
) -> rusqlite::Result<()> {
    if !matches!(kind, "install" | "wipe" | "ansible")
        || !matches!(
            status,
            "running" | "success" | "pending" | "failed" | "skipped"
        )
    {
        return Ok(());
    }
    db.execute(
        "INSERT INTO task_phases (task_type,task_id,phase_key,status,started_at,ended_at,message)
         VALUES (?1,?2,?3,?4,
             CASE WHEN ?4 IN ('running','success','failed') THEN CURRENT_TIMESTAMP END,
             CASE WHEN ?4 IN ('success','failed','skipped') THEN CURRENT_TIMESTAMP END,?5)
         ON CONFLICT (task_type,task_id,phase_key) DO UPDATE SET status=excluded.status,
             started_at=COALESCE(NULLIF(task_phases.started_at, ''),excluded.started_at),
             ended_at=COALESCE(NULLIF(task_phases.ended_at, ''),excluded.ended_at),
             message=COALESCE(excluded.message,task_phases.message)",
        params![kind, id, phase, status, message],
    )?;
    Ok(())
}

pub fn phase_for_request(
    db: &Connection,
    token: &str,
    kind: &str,
    mac: &str,
    phase: &str,
    status: &str,
    message: Option<&str>,
) -> rusqlite::Result<u16> {
    if kind.is_empty() || phase.is_empty() {
        return Ok(400);
    }
    let Some(action) = authorized_action(db, token)?.filter(|_| kind == "install") else {
        return Ok(404);
    };
    let machine = match normalize_mac(mac) {
        Some(mac) => machine_for_mac(db, &mac)?,
        None => None,
    };
    if machine != Some(action.machine) {
        return Ok(404);
    }
    let install = db
        .query_row(
            "SELECT id FROM installations WHERE action_id = ? AND install_status = 'in_progress'
             ORDER BY id DESC LIMIT 1",
            [action.id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(install) = install else {
        return Ok(404);
    };
    ping_phase(db, kind, install, phase, status, message)?;
    Ok(204)
}

pub fn application_file_allowed(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM actions WHERE id=?1 AND status NOT IN ('success','failed','cancelled')
           AND (type NOT IN ('reinstall','install_only') OR
               (SELECT install_status FROM installations WHERE action_id=?1 ORDER BY id DESC LIMIT 1)='in_progress'))",
        [id], |row| row.get(0),
    )
}

pub fn other_active_install(
    db: &Connection,
    machine: i64,
    action: Option<i64>,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM installations WHERE machine_id = ?1 AND install_status = 'in_progress'
         AND action_id IS NOT NULL AND action_id IS NOT ?2)", params![machine, action], |row| row.get(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MAC: &str = "02:00:00:00:00:01";
    const FIRST: &str = "0123456789abcdef0123456789abcdef";
    const SECOND: &str = "fedcba9876543210fedcba9876543210";

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(&format!(
            "INSERT INTO machines(id, mac, status) VALUES (1, '{MAC}', 'installing');
             INSERT INTO actions(id, machine_id, type, status, token)
                 VALUES (7, 1, 'install_only', 'running', '{TOKEN}');"
        ))
        .unwrap();
        db
    }

    fn send(db: &mut Connection, code: &str, request_id: Option<&str>) -> &'static str {
        let catalog: Catalog = serde_json::from_str(include_str!("checkpoints.json")).unwrap();
        checkpoint(
            db,
            &catalog,
            Checkpoint {
                token: TOKEN,
                mac: MAC,
                code,
                level: "",
                acknowledge: false,
                request_id,
                ip: IpAddr::from([127, 0, 0, 1]),
                proxy_headers_seen: false,
                body: br#"{"returncode":0}"#,
            },
        )
        .unwrap()
    }

    fn recorded(db: &Connection, code: &str) -> i64 {
        db.query_row(
            "SELECT COUNT(*) FROM machine_events WHERE action_id = 7 AND checkpoint = ?",
            [code],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn deux_empreintes_de_fin_d_installation_contestent_l_identite() {
        let mut db = database();
        db.execute(
            "INSERT INTO installations(machine_id,action_id,install_status) VALUES(1,7,'in_progress')",
            [],
        )
        .unwrap();
        for (fingerprint, contested) in [("A", 0), ("A", 0), ("B", 1), ("B", 1), ("A", 1)] {
            let fingerprint = format!("SHA256:{}", fingerprint.repeat(43));
            let reply = end(
                &mut db,
                true,
                MAC,
                TOKEN,
                EndReport {
                    status: "success",
                    ssh_fingerprint: Some(&fingerprint),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(reply.0, 200);
            assert_eq!(recorded(&db, "install_identity_contested"), contested);
        }
    }

    #[test]
    fn une_autre_carte_de_l_appareil_confirme_aussi_le_premier_demarrage() {
        let mut db = database();
        db.execute(
            r#"UPDATE machines SET inventory_json='{"interfaces":[{"mac":"02:00:00:00:00:02"}]}'"#,
            [],
        )
        .unwrap();
        crate::pxe::neighbor::TABLE.set(
            "192.0.2.10 0x1 0x2 02:00:00:00:00:01 * eth0\n\
             192.0.2.11 0x1 0x2 02:00:00:00:00:01 * eth0\n\
             192.0.2.12 0x1 0x2 02:00:00:00:00:02 * eth0\n"
                .to_owned(),
        );
        let catalog = serde_json::from_str(include_str!("checkpoints.json")).unwrap();
        for last_octet in [10, 11, 13, 12, 12, 10] {
            let receipt = checkpoint(
                &mut db,
                &catalog,
                Checkpoint {
                    token: TOKEN,
                    mac: MAC,
                    code: "os_first_boot",
                    level: "",
                    acknowledge: true,
                    request_id: Some(FIRST),
                    ip: IpAddr::from([192, 0, 2, last_octet]),
                    proxy_headers_seen: false,
                    body: b"{}",
                },
            )
            .unwrap();
            assert_eq!(receipt, "accepted\n");
            assert_eq!(recorded(&db, "os_first_boot"), 1);
            assert_eq!(recorded(&db, "install_identity_contested"), 0);
            db.execute("UPDATE actions SET status='success' WHERE id=7", [])
                .unwrap();
        }
    }

    #[test]
    fn a_finished_operation_leaves_no_step_running() {
        let db = database();
        db.execute_batch(
            "INSERT INTO installations(id,machine_id,action_id,install_status) VALUES(1,1,7,'in_progress');
             INSERT INTO wipes(id,machine_id,action_id,wipe_status,disks_json,wipe_mode) VALUES(1,1,7,'running','[]','quick');",
        )
        .unwrap();
        ping_phase(&db, "install", 1, "late-command", "running", None).unwrap();
        ping_phase(&db, "install", 1, "bootloader", "success", None).unwrap();
        ping_phase(&db, "wipe", 1, "wiping", "running", None).unwrap();
        let state = |key: &str| -> String {
            db.query_row(
                "SELECT status FROM task_phases WHERE phase_key=?1",
                [key],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(state("late-command"), "running");
        db.execute_batch("UPDATE installations SET install_status='success'")
            .unwrap();
        assert_eq!(state("late-command"), "unknown");
        assert_eq!(state("bootloader"), "success");
        assert_eq!(state("wiping"), "running");

        // An installation finished by an earlier version is repaired when the schema is applied.
        db.execute_batch("UPDATE task_phases SET status='running' WHERE phase_key='late-command'")
            .unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        assert_eq!(state("late-command"), "unknown");
        assert_eq!(state("wiping"), "running");
    }

    #[test]
    fn cancelling_an_installation_refreshes_bios_even_when_status_stays_configured() {
        let mut db = database();
        let tx = db.transaction().unwrap();
        tx.execute_batch(
            r#"UPDATE actions SET status='pending' WHERE id=7;
             UPDATE machines SET status='configured',
                 install_config_json='{"_pending_action_id":7,"_previous":{"status":"configured"}}'
             WHERE id=1;
             INSERT INTO init_jobs(job_type,status) VALUES('bootstrap:render_templates','running');"#,
        )
        .unwrap();
        assert!(boot_action_available(&tx, 1, 7).unwrap());
        assert!(cancel_scheduled(&tx, 7).unwrap());
        assert!(!boot_action_available(&tx, 1, 7).unwrap());
        assert!(!cancel_scheduled(&tx, 7).unwrap());
        let status: String = tx
            .query_row("SELECT status FROM machines WHERE id=1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(status, "configured");
        tx.commit().unwrap();

        let pending: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM init_jobs WHERE job_type='bootstrap:render_templates' AND status='pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 1);
    }

    #[test]
    fn a_resent_checkpoint_is_confirmed_and_recorded_once() {
        let mut db = database();
        assert_eq!(send(&mut db, "ansible_finished", Some(FIRST)), "accepted\n");
        assert_eq!(send(&mut db, "ansible_finished", Some(FIRST)), "accepted\n");
        assert_eq!(recorded(&db, "ansible_finished"), 1);
        // A later playbook attempt for the same action is a new checkpoint.
        assert_eq!(
            send(&mut db, "ansible_finished", Some(SECOND)),
            "accepted\n"
        );
        assert_eq!(recorded(&db, "ansible_finished"), 2);
    }

    #[test]
    fn a_resend_is_still_confirmed_after_the_action_closes() {
        let mut db = database();
        assert_eq!(send(&mut db, "ansible_finished", Some(FIRST)), "accepted\n");
        db.execute("UPDATE actions SET status = 'failed' WHERE id = 7", [])
            .unwrap();
        assert_eq!(send(&mut db, "ansible_finished", Some(FIRST)), "accepted\n");
        assert_eq!(send(&mut db, "ansible_started", Some(SECOND)), "closed\n");
        assert_eq!(recorded(&db, "ansible_finished"), 1);
        assert_eq!(recorded(&db, "ansible_started"), 0);
    }

    #[test]
    fn malformed_keys_and_unkeyed_checkpoints_keep_their_reply() {
        let mut db = database();
        for request in ["", "0123", "0123456789abcdef0123456789abcdeg"] {
            assert_eq!(send(&mut db, "ansible_started", Some(request)), "");
        }
        assert_eq!(recorded(&db, "ansible_started"), 0);
        assert_eq!(send(&mut db, "ansible_started", None), "");
        assert_eq!(send(&mut db, "ansible_started", None), "");
        assert_eq!(recorded(&db, "ansible_started"), 2);
    }

    #[test]
    fn the_first_boot_assumed_by_the_worker_is_recorded_for_installations() {
        let mut db = database();
        send(&mut db, "os_first_boot_assumed", None);
        db.execute("UPDATE actions SET type = 'reinstall' WHERE id = 7", [])
            .unwrap();
        send(&mut db, "os_first_boot_assumed", None);
        assert_eq!(recorded(&db, "os_first_boot_assumed"), 2);
        db.execute("UPDATE actions SET type = 'wipe_only' WHERE id = 7", [])
            .unwrap();
        send(&mut db, "os_first_boot_assumed", None);
        assert_eq!(recorded(&db, "os_first_boot_assumed"), 2);
    }
}
