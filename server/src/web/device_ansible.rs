// SPDX-License-Identifier: AGPL-3.0-only

use super::{device_operations, plain, setup::redirect, ErrorBox, Reply};
use crate::{connect, pxe};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::{fmt::Write, path::Path};

pub(super) enum Action {
    Pull,
    Retry,
    Redeploy,
    AutoDeploy,
}

pub(super) enum Outcome {
    /// La tâche demandée, ou celle qui attendait déjà. `action` : l’installation que rejoue un réessai.
    Queued { job: i64, action: Option<i64> },
    NotFound,
    Refused(&'static str),
}

impl Action {
    pub(super) fn run(&self, path: &Path, id: i64, form: &[u8]) -> Result<Reply, ErrorBox> {
        if matches!(self, Self::AutoDeploy) {
            return auto_deploy(path, id, form);
        }
        if !form.is_empty() {
            return Ok(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Demande Ansible invalide\n",
            ));
        }
        Ok(match self.request(path, id)? {
            Outcome::Queued { job, action } => {
                let target = action.map_or_else(
                    || format!("/jobs/{job}"),
                    |action| format!("/tasks/{action}"),
                );
                redirect(StatusCode::SEE_OTHER, target)
            }
            Outcome::NotFound => plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"),
            Outcome::Refused(message) => invalid(message),
        })
    }

    /// Met la tâche en file. `AutoDeploy` est un réglage, pas une tâche : voir `set_auto_deploy`.
    pub(super) fn request(&self, path: &Path, id: i64) -> Result<Outcome, ErrorBox> {
        let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let outcome = self.request_in(&tx, id)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Un refus n’écrit rien. L’appelant enregistre la transaction.
    pub(super) fn request_in(&self, tx: &Transaction<'_>, id: i64) -> Result<Outcome, ErrorBox> {
        let device = tx
            .query_row(
                "SELECT COALESCE(hostname,''),status,rescue_mode=1,COALESCE(install_config_json,'')
             FROM machines WHERE id=?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((hostname, status, rescue, config)) = device else {
            return Ok(Outcome::NotFound);
        };
        let role = serde_json::from_str::<Value>(&config).unwrap_or_default();
        let mut related = None;
        let (kind, message) = match self {
            Self::Pull => (
                "ansible_repo:pull".to_owned(),
                "Synchronisation du dépôt Ansible demandée",
            ),
            Self::Redeploy => {
                if hostname.trim().is_empty() {
                    return Ok(Outcome::Refused("Nom d’hôte absent\n"));
                }
                match redeploy_eligibility(tx, id, &status, rescue, &role)? {
                    RedeployEligibility::Ready => {}
                    RedeployEligibility::MissingRole => {
                        return Ok(Outcome::Refused(NO_ROLE))
                    }
                    RedeployEligibility::Pending(job) => {
                        return Ok(Outcome::Queued { job, action: None })
                    }
                    RedeployEligibility::Busy => return Ok(Outcome::Refused(BUSY)),
                }
                (
                    format!("machine:ansible_redeploy:{id}"),
                    "Redéploiement Ansible demandé",
                )
            }
            Self::Retry => {
                let Some(action) = failed_action(tx, id)? else {
                    return Ok(Outcome::Refused(NOTHING_FAILED));
                };
                related = Some(action);
                (
                    format!("action:ansible_retry:{action}"),
                    "Réessai Ansible demandé",
                )
            }
            Self::AutoDeploy => unreachable!("a setting, not a task"),
        };
        if matches!(self, Self::Pull) {
            if let Some(job) = pending(tx, &kind)? {
                return Ok(Outcome::Queued { job, action: None });
            }
        }
        if matches!(self, Self::Retry) && occupied(tx, id, &status, rescue)? {
            return Ok(Outcome::Refused(BUSY));
        }
        tx.execute(
            "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
            params![kind, message],
        )?;
        let job = tx.last_insert_rowid();
        pxe::log_event(tx, id, "action", message, None, related)?;
        Ok(Outcome::Queued { job, action: related })
    }
}

pub(super) const NO_ROLE: &str = "Cet appareil n’a pas de rôle Ansible\n";
pub(super) const BUSY: &str = "Une opération est déjà programmée ou en cours\n";
pub(super) const NOTHING_FAILED: &str = "Aucune phase Ansible en échec\n";

fn failed_action(db: &Connection, id: i64) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT a.id FROM actions a JOIN installations i ON i.action_id=a.id
         WHERE a.machine_id=?1 AND i.ansible_status='failed' AND a.status!='cancelled'
         ORDER BY a.id DESC LIMIT 1",
        [id],
        |row| row.get(0),
    )
    .optional()
}

fn occupied(db: &Connection, id: i64, status: &str, rescue: bool) -> rusqlite::Result<bool> {
    Ok(rescue || device_operations::running(status) || device_operations::busy(db, id, false)?)
}

/// Les commandes Ansible de la fiche, avec la raison que le moteur opposerait à la demande.
/// Rien sans le module ou sans le droit.
pub(super) fn sheet(
    db: &Connection,
    id: i64,
    status: &str,
    rescue: bool,
    config: &Value,
    allowed: bool,
) -> rusqlite::Result<Value> {
    if !allowed || crate::setting(db, "ansible_enabled")? != "on" {
        return Ok(Value::Null);
    }
    let (auto, hostname): (bool, String) = db.query_row(
        "SELECT auto_deploy=1,COALESCE(hostname,'') FROM machines WHERE id=?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let redeploy = if hostname.trim().is_empty() {
        Some("Nom d’hôte absent\n")
    } else {
        match redeploy_eligibility(db, id, status, rescue, config)? {
            RedeployEligibility::Ready => None,
            RedeployEligibility::MissingRole => Some(NO_ROLE),
            RedeployEligibility::Pending(_) => Some("Un redéploiement est déjà demandé\n"),
            RedeployEligibility::Busy => Some(BUSY),
        }
    };
    let retry = if failed_action(db, id)?.is_none() {
        Some(NOTHING_FAILED)
    } else {
        occupied(db, id, status, rescue)?.then_some(BUSY)
    };
    let state = |refusal: Option<&str>| {
        json!({
            "allowed": refusal.is_none(),
            "reason": refusal.map(|reason| format!("{}.", reason.trim_end())),
        })
    };
    Ok(json!({
        "auto_deploy": auto,
        "redeploy": state(redeploy),
        "retry": state(retry),
    }))
}

pub(super) enum RedeployEligibility {
    Ready,
    MissingRole,
    Pending(i64),
    Busy,
}

pub(super) fn redeploy_eligibility(
    db: &Connection,
    id: i64,
    status: &str,
    rescue: bool,
    config: &Value,
) -> rusqlite::Result<RedeployEligibility> {
    if config["ansible_role"]
        .as_str()
        .is_none_or(|name| name.trim().is_empty())
    {
        return Ok(RedeployEligibility::MissingRole);
    }
    if let Some(job) = pending(db, &format!("machine:ansible_redeploy:{id}"))? {
        return Ok(RedeployEligibility::Pending(job));
    }
    if rescue || device_operations::running(status) || device_operations::busy(db, id, false)? {
        return Ok(RedeployEligibility::Busy);
    }
    Ok(RedeployEligibility::Ready)
}

fn auto_deploy(path: &Path, id: i64, form: &[u8]) -> Result<Reply, ErrorBox> {
    let mut fields = form_urlencoded::parse(form);
    let enabled = match (fields.next(), fields.next()) {
        (None, None) => false,
        (Some((key, value)), None)
            if key == "auto_deploy" && matches!(value.as_ref(), "1" | "on") =>
        {
            true
        }
        _ => {
            return Ok(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Réglage Ansible invalide\n",
            ))
        }
    };
    if !set_auto_deploy(path, id, enabled)? {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    }
    Ok(redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}")))
}

/// Faux si l’appareil n’existe pas.
pub(super) fn set_auto_deploy(path: &Path, id: i64, enabled: bool) -> Result<bool, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE machines SET auto_deploy=?2 WHERE id=?1",
        params![id, enabled],
    )? == 0
    {
        return Ok(false);
    }
    let message = if enabled {
        "Auto-déploiement Ansible activé"
    } else {
        "Auto-déploiement Ansible désactivé"
    };
    pxe::log_event(&tx, id, "action", message, None, None)?;
    tx.commit()?;
    Ok(true)
}

fn pending(db: &Connection, kind: &str) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT id FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running') LIMIT 1",
        [kind],
        |row| row.get(0),
    )
    .optional()
}

fn invalid(message: &'static str) -> Reply {
    plain(StatusCode::CONFLICT, message)
}

pub(super) fn form(db: &Connection, id: i64, output: &mut String) -> Result<(), ErrorBox> {
    if crate::setting(db, "ansible_enabled")? != "on" {
        return Ok(());
    }
    let auto: bool = db.query_row(
        "SELECT auto_deploy=1 FROM machines WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    let checked = if auto { " checked" } else { "" };
    write!(
        output,
        r#"<section class="panel"><h2 id="ansible">Automatisation Ansible</h2><div class="form-actions">
<form method="post" action="/admin/inventaire/{id}/ansible/pull"><button class="button--quiet">Synchroniser le dépôt</button></form>
<form method="post" action="/admin/inventaire/{id}/ansible/redeploy"><button class="button--quiet">Redéployer le rôle</button></form>
<form method="post" action="/admin/inventaire/{id}/ansible/retry"><button class="button--quiet">Réessayer une exécution en échec</button></form>
</div></section>
<section class="panel"><h2>Redéploiement automatique</h2>
<form class="form-stack" method="post" action="/admin/inventaire/{id}/auto-deploy"><label class="check-label"><input type="checkbox" name="auto_deploy" value="1"{checked}> Redéployer après les changements GitHub qui concernent cet appareil</label>
<div class="form-actions"><button class="button--quiet">Enregistrer le redéploiement automatique</button></div></form></section>"#
    )?;
    Ok(())
}
