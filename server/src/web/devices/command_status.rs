// SPDX-License-Identifier: LGPL-3.0-only

use super::Device;
use crate::web::{device_operations::running, ErrorBox};
use rusqlite::{params, Connection, OptionalExtension};
use std::fmt::Write;

const RECENT: &str = "-15 minutes";

#[derive(Clone, Copy)]
pub(in crate::web) enum Kind {
    Reboot,
    Shutdown,
    Rediscover,
    Rescue,
}

impl Kind {
    fn of(shutdown: bool, device: &Device) -> Self {
        match (shutdown, device.status.as_str()) {
            (true, _) => Self::Shutdown,
            _ if device.rescue => Self::Rescue,
            (_, "inventorying") => Self::Rediscover,
            _ => Self::Reboot,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Shutdown => "arrêt",
            Self::Rescue => "redémarrage en mode récupération",
            Self::Rediscover => "redémarrage pour refaire l’inventaire",
            Self::Reboot => "redémarrage",
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::web) enum Phase {
    Queued,
    Sending,
    WaitingDevice,
    Sent,
    Failed,
}

/// Un effacement, un test ou un inventaire en cours ne s’arrête pas en retirant son redémarrage.
pub(in crate::web) fn cancellable(phase: Phase, status: &str) -> bool {
    matches!(phase, Phase::Queued | Phase::WaitingDevice) && !running(status)
}

pub(in crate::web) struct Command {
    pub(in crate::web) kind: Kind,
    pub(in crate::web) phase: Phase,
    pub(in crate::web) job: Option<i64>,
}

// Ce qu’est devenue la dernière demande de redémarrage ou d’arrêt.
pub(in crate::web) fn last(
    db: &Connection,
    id: i64,
    device: &Device,
) -> rusqlite::Result<Option<Command>> {
    let job: Option<(i64, bool, String)> = db
        .query_row(
            "SELECT id,job_type='machine:shutdown:'||?1,status FROM init_jobs
             WHERE job_type IN ('machine:reboot:'||?1,'machine:shutdown:'||?1)
               AND (status IN ('pending','running')
                    OR status IN ('success','failed') AND ended_at>=datetime('now',?2))
             ORDER BY id DESC LIMIT 1",
            params![id, RECENT],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let next: Option<String> = db.query_row(
        "SELECT next_action FROM machines WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    let waiting = match next.as_deref() {
        Some("poweroff") => Some(true),
        Some("reboot") => Some(false),
        _ => None,
    };
    let (shutdown, phase, job) = match (job, waiting) {
        (Some((job, shutdown, status)), _) if status == "pending" => {
            (shutdown, Phase::Queued, Some(job))
        }
        (Some((job, shutdown, status)), _) if status == "running" => {
            (shutdown, Phase::Sending, Some(job))
        }
        (Some((job, shutdown, status)), waiting)
            if status == "failed" && waiting.is_none_or(|next| next == shutdown) =>
        {
            (shutdown, Phase::Failed, Some(job))
        }
        (_, Some(shutdown)) => (shutdown, Phase::WaitingDevice, None),
        (Some((job, shutdown, _)), None) => (shutdown, Phase::Sent, Some(job)),
        (None, None) => return Ok(None),
    };
    Ok(Some(Command {
        kind: Kind::of(shutdown, device),
        phase,
        job,
    }))
}

pub(super) fn banner(
    db: &Connection,
    id: i64,
    device: &Device,
    job_link: bool,
    html: &mut String,
) -> Result<(), ErrorBox> {
    let Some(Command { kind, phase, job }) = last(db, id, device)? else {
        return Ok(());
    };
    let name = kind.name();
    let sentence = |end: &str| {
        let (first, rest) = name.split_at(1);
        format!("{}{rest} {end}.", first.to_uppercase())
    };
    let (title, detail) = match phase {
        Phase::Queued => (
            sentence("demandé"),
            "La commande attend le service de traitement.",
        ),
        Phase::Sending => (
            sentence("en cours d’envoi"),
            "Le serveur contacte l’appareil.",
        ),
        Phase::Failed => (
            format!("Échec de la commande : {name}."),
            "Elle n’a pas pu être transmise à l’appareil.",
        ),
        Phase::WaitingDevice => (
            sentence("demandé"),
            "L’appareil recevra l’instruction à son prochain contact.",
        ),
        Phase::Sent => (
            format!("Commande envoyée : {name}."),
            "La console ne reçoit pas de confirmation de l’appareil.",
        ),
    };
    let class = if matches!(phase, Phase::Failed) {
        "command-status command-status--error"
    } else {
        "command-status"
    };
    write!(
        html,
        r#"<p class="{class}" role="status"><strong>{title}</strong> {detail}"#
    )?;
    if let Some(job) = job.filter(|_| job_link) {
        write!(html, r#" <a href="/jobs/{job}">Voir la tâche</a>"#)?;
    }
    html.push_str("</p>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn banner_after(seed: &str) -> String {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../../app/db/schema.sqlite.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','provisioned'),(8,'02:00:00:00:00:08','srv-autre','provisioned');",
        )
        .unwrap();
        db.execute_batch(seed).unwrap();
        let device = Device::get(&db, 7).unwrap().unwrap();
        let mut html = String::new();
        banner(&db, 7, &device, true, &mut html).unwrap();
        html
    }

    fn job(verb: &str, status: &str, ended: &str) -> String {
        format!("INSERT INTO init_jobs(id,job_type,status,ended_at) VALUES(5,'machine:{verb}:7','{status}',{ended});")
    }

    #[test]
    fn nothing_is_announced_without_a_command_for_this_device() {
        assert_eq!(banner_after(""), "");
        assert_eq!(
            banner_after(
                "INSERT INTO init_jobs(job_type,status) VALUES('machine:shutdown:8','pending');"
            ),
            ""
        );
    }

    #[test]
    fn each_step_of_the_command_has_its_own_message() {
        for (seed, title, class) in [
            (
                job("shutdown", "pending", "NULL"),
                "Arrêt demandé.",
                "command-status",
            ),
            (
                job("reboot", "running", "NULL"),
                "Redémarrage en cours d’envoi.",
                "command-status",
            ),
            (
                job("shutdown", "success", "CURRENT_TIMESTAMP"),
                "Commande envoyée : arrêt.",
                "command-status",
            ),
            (
                job("shutdown", "failed", "CURRENT_TIMESTAMP"),
                "Échec de la commande : arrêt.",
                "command-status command-status--error",
            ),
        ] {
            let html = banner_after(&seed);
            assert!(
                html.contains(&format!(r#"class="{class}" role="status""#)),
                "{html}"
            );
            assert!(
                html.contains(&format!("<strong>{title}</strong>")),
                "{html}"
            );
            assert!(html.contains(r#"<a href="/jobs/5">"#), "{html}");
        }
    }

    #[test]
    fn the_reason_of_the_restart_is_named() {
        let rescue = job("reboot", "pending", "NULL") + "UPDATE machines SET rescue_mode=1;";
        assert!(banner_after(&rescue).contains("Redémarrage en mode récupération demandé."));
        let inventory =
            job("reboot", "pending", "NULL") + "UPDATE machines SET status='inventorying';";
        assert!(banner_after(&inventory).contains("Redémarrage pour refaire l’inventaire demandé."));
    }

    #[test]
    fn an_instruction_kept_for_the_agent_is_announced_without_a_job() {
        let html = banner_after("UPDATE machines SET next_action='poweroff' WHERE id=7;");
        assert!(html.contains("<strong>Arrêt demandé.</strong>") && !html.contains("/jobs/"));
        assert!(html.contains("à son prochain contact"));
        // An older failure says nothing about the instruction that replaced it.
        let html = banner_after(
            &(job("reboot", "failed", "CURRENT_TIMESTAMP")
                + "UPDATE machines SET next_action='poweroff' WHERE id=7;"),
        );
        assert!(html.contains("<strong>Arrêt demandé.</strong>"));
    }

    #[test]
    fn a_finished_command_is_forgotten_after_a_quarter_of_an_hour() {
        for status in ["success", "failed"] {
            let seed = job("reboot", status, "datetime('now','-16 minutes')");
            assert_eq!(banner_after(&seed), "");
        }
    }
}
