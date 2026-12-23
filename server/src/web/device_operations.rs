// SPDX-License-Identifier: LGPL-3.0-only

use super::{devices::Refusal, plain, setup::redirect, ErrorBox, Reply};
use crate::{connect, pxe};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

pub(super) enum Operation {
    Rediscover,
    Rescue,
    ExitRescue,
    Reboot,
    Shutdown,
    SchedulePower,
}

/// Qui reçoit la consigne : l’appareil qui attend, ou une tâche du serveur.
pub(super) enum Queue {
    Device,
    Server,
}

pub(super) fn busy(
    db: &Connection,
    id: i64,
    pending_install_allowed: bool,
) -> rusqlite::Result<bool> {
    busy_except_diagnostic(db, id, pending_install_allowed, None)
}

pub(super) fn busy_except_diagnostic(
    db: &Connection,
    id: i64,
    pending_install_allowed: bool,
    diagnostic: Option<(i64, i64)>,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM actions WHERE machine_id=?1 AND status IN ('pending','running')
                AND NOT (?2 AND type='install_only' AND status='pending')
                AND id IS NOT ?3
            UNION ALL SELECT 1 FROM wipes WHERE machine_id=?1 AND wipe_status IN ('pending','running')
            UNION ALL SELECT 1 FROM installations WHERE machine_id=?1 AND (
                install_status IN ('pending','running','installing','in_progress')
                OR ansible_status IN ('pending','running','in_progress'))
            UNION ALL SELECT 1 FROM discoveries WHERE machine_id=?1 AND discovery_status IN ('pending','running','in_progress')
            UNION ALL SELECT 1 FROM disk_tests WHERE machine_id=?1 AND job_status IN ('pending','running') AND id IS NOT ?4
            UNION ALL SELECT 1 FROM init_jobs WHERE status IN ('pending','running') AND job_type IN (
                'machine:reboot:' || ?1, 'machine:shutdown:' || ?1, 'machine:ansible_redeploy:' || ?1)
            UNION ALL SELECT 1 FROM init_jobs j JOIN actions a
                ON j.job_type IN ('action:reboot:' || a.id, 'action:ansible_retry:' || a.id)
                WHERE a.machine_id=?1 AND j.status IN ('pending','running')
        )",
        params![id, pending_install_allowed, diagnostic.map(|(_, action)| action),
                diagnostic.map(|(test, _)| test)],
        |row| row.get(0),
    )
}

pub(super) const BUSY: &str = "Une opération est déjà programmée ou en cours sur cet appareil.";

impl Operation {
    // Les pages opposent la même phrase à tous les refus ; l’API JSON donne celle-ci.
    pub(super) fn refusal(
        &self,
        db: &Connection,
        id: i64,
        status: &str,
        rescue: bool,
    ) -> rusqlite::Result<Option<&'static str>> {
        let busy = |pending_install_allowed| -> rusqlite::Result<_> {
            Ok((running(status) || busy(db, id, pending_install_allowed)?).then_some(BUSY))
        };
        match self {
            Self::Reboot | Self::Shutdown | Self::SchedulePower => busy(status == "configured"),
            Self::Rediscover if rescue => Ok(Some(
                "L’appareil est en mode récupération. Quittez ce mode avant de refaire l’inventaire.",
            )),
            Self::Rescue if rescue => Ok(Some("L’appareil est déjà en mode récupération.")),
            Self::Rediscover | Self::Rescue => busy(false),
            Self::ExitRescue => {
                Ok((!rescue).then_some("L’appareil n’est pas en mode récupération."))
            }
        }
    }

    pub(super) fn run(&self, path: &Path, id: i64, form: &[u8]) -> Result<Reply, ErrorBox> {
        let scheduled = match self {
            Self::SchedulePower => {
                let mut fields = form_urlencoded::parse(form);
                match (fields.next(), fields.next()) {
                    (Some((name, value)), None) if name == "action" => match value.as_ref() {
                        "reboot" => Some("reboot"),
                        "poweroff" => Some("poweroff"),
                        "cancel" => None,
                        _ => return Ok(invalid()),
                    },
                    _ => return Ok(invalid()),
                }
            }
            _ if !form.is_empty() => return Ok(invalid()),
            _ => None,
        };
        let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match self.request(&tx, id, scheduled)? {
            Ok(_) => tx.commit()?,
            Err(refusal) if refusal.status == StatusCode::NOT_FOUND => {
                return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"))
            }
            // La page n’a rien à redire à la sortie d’un mode déjà quitté.
            Err(_) if matches!(self, Self::ExitRescue) => {}
            Err(_) => return Ok(conflict()),
        }
        Ok(redirect(StatusCode::SEE_OTHER, format!("/admin/inventaire/{id}")))
    }

    /// `scheduled` ne sert qu’à `SchedulePower` : la consigne à poser, ou rien pour la retirer.
    pub(super) fn request(
        &self,
        tx: &Connection,
        id: i64,
        scheduled: Option<&str>,
    ) -> rusqlite::Result<Result<Option<Queue>, Refusal>> {
        let power = match self {
            Self::SchedulePower => Some((scheduled, true)),
            Self::Reboot => Some((Some("reboot"), false)),
            Self::Shutdown => Some((Some("poweroff"), false)),
            _ => None,
        };
        let device: Option<(String, bool, bool)> = tx
            .query_row(
                "SELECT status,rescue_mode=1,COALESCE(julianday(awaiting_action_until)>julianday('now'),0)
                 FROM machines WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((status, rescue, awaiting)) = device else {
            return Ok(Err(Refusal::missing()));
        };
        if !matches!(power, Some((None, _))) {
            if let Some(reason) = self.refusal(tx, id, &status, rescue)? {
                return Ok(Err(Refusal::conflict("", reason)));
            }
        }
        let queue = if let Some((command, queued_for_poll)) = power {
            let queue = if queued_for_poll || awaiting {
                tx.execute(
                    "UPDATE machines SET next_action=?2 WHERE id=?1",
                    params![id, command],
                )?;
                Some(Queue::Device)
            } else if let Some(command) = command {
                let verb = if command == "poweroff" {
                    "shutdown"
                } else {
                    command
                };
                enqueue(
                    tx,
                    id,
                    verb,
                    "Commande d’alimentation demandée depuis la console",
                )?;
                Some(Queue::Server)
            } else {
                None
            };
            let event = match command {
                Some("reboot") => "Redémarrage demandé par l’administrateur",
                Some("poweroff") => "Arrêt demandé par l’administrateur",
                _ => "Action programmée annulée par l’administrateur",
            };
            pxe::log_event(tx, id, "action", event, None, None)?;
            queue
        } else if matches!(self, Self::ExitRescue) {
            tx.execute("UPDATE machines SET rescue_mode=0 WHERE id=?1", [id])?;
            pxe::enqueue_menus(tx)?;
            pxe::log_event(tx, id, "action", "Mode récupération désactivé", None, None)?;
            None
        } else {
            let (event, job) = match self {
                Self::Rediscover => {
                    pxe::set_machine_status(tx, id, &status, "inventorying")?;
                    ("Nouvel inventaire demandé", "Redémarrage pour inventaire")
                }
                Self::Rescue => {
                    tx.execute("UPDATE machines SET rescue_mode=1 WHERE id=?1", [id])?;
                    pxe::enqueue_menus(tx)?;
                    ("Mode récupération demandé", "Redémarrage en récupération")
                }
                _ => unreachable!(),
            };
            tx.execute(
                "UPDATE machines SET next_action='reboot',awaiting_action_until=NULL WHERE id=?1",
                [id],
            )?;
            enqueue(tx, id, "reboot", job)?;
            pxe::log_event(tx, id, "action", event, None, None)?;
            Some(Queue::Server)
        };
        Ok(Ok(queue))
    }
}

fn enqueue(db: &Connection, id: i64, command: &str, message: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
        params![format!("machine:{command}:{id}"), message],
    )?;
    Ok(())
}

pub(super) fn running(status: &str) -> bool {
    matches!(status, "installing" | "wiping" | "inventorying" | "testing")
}

fn invalid() -> Reply {
    plain(StatusCode::UNPROCESSABLE_ENTITY, "Commande invalide\n")
}

fn conflict() -> Reply {
    plain(
        StatusCode::CONFLICT,
        "Une opération est déjà programmée ou en cours\n",
    )
}
