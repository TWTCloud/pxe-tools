// SPDX-License-Identifier: AGPL-3.0-only

use crate::worker::pulse::{health, Health};
use rusqlite::Connection;

const WAITING_MINUTES: i64 = 5;

fn utc(db: &Connection, epoch: i64) -> rusqlite::Result<String> {
    db.query_row("SELECT datetime(?1,'unixepoch')", [epoch], |row| row.get(0))
}

// Tone, label and details of the service in the overview.
pub(super) fn badge(
    db: &Connection,
    now: i64,
) -> rusqlite::Result<(&'static str, &'static str, String)> {
    Ok(match health(db, now)? {
        Health::Active => ("success", "Actif", "Tâches et téléchargements".into()),
        Health::Silent(seen) => (
            "failed",
            "Aucun signal",
            format!("Dernier signal le {} UTC", utc(db, seen)?),
        ),
        Health::Unknown => (
            "warning",
            "Aucun signal",
            "Tâches et téléchargements".into(),
        ),
    })
}

#[derive(serde::Serialize)]
pub(super) struct Problem {
    // `silent` : le service ne donne plus de signe ; `delayed` : il répond, sans commencer la tâche.
    pub(super) kind: &'static str,
    pub(super) title: String,
    pub(super) text: String,
}

pub(super) fn alert(db: &Connection, now: i64, html: &mut String) -> rusqlite::Result<()> {
    if let Some(problem) = problem(db, now)? {
        html.push_str(r#"<div class="worker-alert"><p><strong>"#);
        html.push_str(&problem.title);
        html.push_str("</strong></p><p>");
        html.push_str(&problem.text);
        html.push_str("</p></div>");
    }
    Ok(())
}

// Nothing waits for long while the service works, so the alert only speaks about blocked work.
pub(super) fn problem(db: &Connection, now: i64) -> rusqlite::Result<Option<Problem>> {
    let (oldest, running): (Option<i64>, bool) = db.query_row(
        "SELECT (SELECT MIN(CAST(strftime('%s',since) AS INTEGER)) FROM (
                   SELECT created_at AS since FROM init_jobs WHERE status='pending'
                   UNION ALL
                   SELECT COALESCE(updated_at,created_at) FROM os_images WHERE enabled=1 AND status='pending')),
                EXISTS(SELECT 1 FROM init_jobs WHERE status='running')
                  OR EXISTS(SELECT 1 FROM os_images WHERE status IN ('downloading','finalizing','cancelling'))",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some(oldest) = oldest else {
        return Ok(None);
    };
    let overdue = now - oldest > WAITING_MINUTES * 60;
    let health = health(db, now)?;
    let (kind, title, text) = match health {
        Health::Silent(seen) => (
            "silent",
            "Le service de traitement ne répond pas".to_owned(),
            format!(
                "Dernier signal le {} UTC. Les tâches et les téléchargements en attente démarreront quand il aura repris. Vérifiez le service pxe-tools-worker sur le serveur.",
                utc(db, seen)?
            ),
        ),
        Health::Unknown if overdue => (
            "silent",
            "Le service de traitement ne répond pas".to_owned(),
            "Aucun signal reçu. Les tâches et les téléchargements en attente démarreront quand il fonctionnera. Vérifiez le service pxe-tools-worker sur le serveur.".to_owned(),
        ),
        Health::Active if overdue && !running => (
            "delayed",
            format!("Une tâche attend depuis plus de {WAITING_MINUTES} minutes"),
            "Le service de traitement répond, mais n’a pas commencé cette tâche. Elle peut attendre le déverrouillage du coffre Ansible. Sinon, consultez le journal du service pxe-tools-worker sur le serveur.".to_owned(),
        ),
        _ => return Ok(None),
    };
    Ok(Some(Problem { kind, title, text }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::database;

    const NOW: i64 = 1_797_516_000; // 2026-12-17 14:00:00 UTC

    fn seen(db: &Connection, ago: i64) {
        db.execute(
            "INSERT INTO settings(key,value) VALUES('worker_seen_at',?1)",
            [(NOW - ago).to_string()],
        )
        .unwrap();
    }

    fn job(db: &Connection, status: &str, ago: i64) {
        db.execute(
            "INSERT INTO init_jobs(job_type,status,created_at)
             VALUES('bootstrap:refresh_catalog_v2',?1,datetime(?2,'unixepoch'))",
            rusqlite::params![status, NOW - ago],
        )
        .unwrap();
    }

    fn shown(db: &Connection) -> String {
        let mut html = String::new();
        alert(db, NOW, &mut html).unwrap();
        html
    }

    #[test]
    fn the_badge_tells_a_working_service_from_a_silent_one() {
        let db = database();
        assert_eq!(badge(&db, NOW).unwrap().0, "warning");

        let db = database();
        seen(&db, 20);
        assert_eq!(badge(&db, NOW).unwrap().1, "Actif");

        let db = database();
        seen(&db, 3600);
        let (tone, label, details) = badge(&db, NOW).unwrap();
        assert_eq!((tone, label), ("failed", "Aucun signal"));
        assert!(details.contains("2026-12-17 13:00"));
    }

    #[test]
    fn a_silent_service_is_reported_as_soon_as_work_waits() {
        let db = database();
        seen(&db, 3600);
        assert_eq!(shown(&db), "");

        job(&db, "pending", 5);
        let html = shown(&db);
        assert!(html.contains("Le service de traitement ne répond pas"));
        assert!(html.contains("2026-12-17 13:00") && html.contains("pxe-tools-worker"));
    }

    #[test]
    fn a_download_also_waits_for_the_service() {
        let db = database();
        seen(&db, 3600);
        db.execute(
            "INSERT INTO os_images(distro,version,enabled,status) VALUES('debian','trixie',1,'pending')",
            [],
        )
        .unwrap();
        assert!(shown(&db).contains("ne répond pas"));
    }

    #[test]
    fn a_task_left_waiting_by_a_working_service_is_reported() {
        let db = database();
        seen(&db, 20);
        job(&db, "pending", 60);
        assert_eq!(shown(&db), "");

        job(&db, "pending", 400);
        assert!(shown(&db).contains("attend depuis plus de 5 minutes"));

        job(&db, "running", 400);
        assert_eq!(shown(&db), "");
    }

    #[test]
    fn a_service_that_never_answered_is_reported_after_a_few_minutes() {
        let db = database();
        job(&db, "pending", 60);
        assert_eq!(shown(&db), "");
        job(&db, "pending", 400);
        assert!(shown(&db).contains("Le service de traitement ne répond pas"));
    }
}
