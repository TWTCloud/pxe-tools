// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    access::{Account, Permission},
    jobs::json_reply,
    ErrorBox, Reply,
};
use crate::{
    apt_updates::{self, Phase, State},
    worker::bootstrap::APPLY_NETWORK,
};
use hyper::StatusCode;
use rusqlite::{params, Connection};
use serde::Serialize;

pub(super) const ROUTE: &str = "/admin/notifications";
const LIMIT: u32 = 20;
const UPDATES: &str = "/reglages/mises-a-jour";

// Each source already has a stable identity and an authoritative end state.
// Keep raw job logs, boot payloads and action credentials out of the response.
const RECENT: &str = "
WITH recent(kind,id,machine,task,status,at) AS (
  SELECT 'boot',e.id,e.machine_id,NULL,'info',e.created_at
  FROM machine_events e
  WHERE ?1 AND e.checkpoint='pxe_boot_observed' AND e.created_at >= datetime('now','-7 days')
    AND NOT EXISTS (
      SELECT 1 FROM machine_events prior
      WHERE prior.machine_id=e.machine_id AND prior.checkpoint=e.checkpoint
        AND prior.id < e.id AND prior.created_at >= datetime(e.created_at,'-1 minute')
    )
  UNION ALL
  SELECT 'discovery',id,machine_id,NULL,'success',ended_at FROM discoveries
  WHERE ?1 AND discovery_status='success' AND ended_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'disk',id,machine_id,action_id,job_status,ended_at FROM disk_tests
  WHERE ?2 AND job_status IN ('success','failed') AND ended_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'deployment',id,machine_id,id,status,ended_at FROM actions
  WHERE ?2 AND type IN ('install','install_only','reinstall') AND status IN ('success','failed')
    AND ended_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'wipe',id,machine_id,action_id,wipe_status,ended_at FROM wipes
  WHERE ?2 AND ?6 AND wipe_status IN ('success','failed') AND ended_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'cancelled',id,machine_id,id,CASE WHEN {closed} THEN 'closed' ELSE status END,ended_at FROM actions
  WHERE ?2 AND ?6 AND status='cancelled' AND ended_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'network_request',id,NULL,id,status,created_at FROM init_jobs
  WHERE ?4 AND job_type=?5 AND created_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'network_result',id,NULL,id,status,ended_at FROM init_jobs
  WHERE ?4 AND job_type=?5 AND status IN ('success','failed')
    AND ended_at >= datetime('now','-7 days')
  UNION ALL
  SELECT 'application',h.id,NULL,h.install_id,h.status,h.ended_at
  FROM application_history h JOIN application_installs a ON a.id=h.install_id
  WHERE ?6 AND CASE WHEN a.machine_id IS NULL THEN ?8 ELSE ?7 END AND h.status='failed'
    AND h.operation IN ('update','rollback','restore') AND h.ended_at >= datetime('now','-7 days')
)
SELECT r.kind,r.id,r.machine,r.task,r.status,unixepoch(r.at),
       COALESCE(NULLIF(TRIM(m.hostname),''),m.mac)
FROM recent r LEFT JOIN machines m ON m.id=r.machine
WHERE unixepoch(r.at) IS NOT NULL AND (r.machine IS NULL OR m.id IS NOT NULL)
ORDER BY unixepoch(r.at) DESC,r.id DESC,(r.kind='network_result') DESC,r.kind
LIMIT ?3";

#[derive(Serialize)]
struct Notice {
    key: String,
    title: &'static str,
    detail: String,
    href: String,
    // L’écran de la nouvelle console, où les adresses des pages HTML ne mènent nulle part.
    app: String,
    tone: &'static str,
    at: Option<i64>,
}

pub(super) fn available_to(account: &Account) -> bool {
    account.allows(Permission::DevicesRead)
        || account.allows(Permission::ActivityRead)
        || account.allows(Permission::ApplicationsRead)
        || updates_for(account)
        || (account.admin && super::startup_updates::docker_enabled())
}

pub(super) fn updates_for(account: &Account) -> bool {
    account.admin && apt_updates::enabled()
}

// La cloche des pages HTML ne change pas : effacements et annulations ne sont que pour la nouvelle console.
pub(super) fn feed(db: &Connection, account: &Account, new_console: bool) -> Result<Reply, ErrorBox> {
    let mut notices = Vec::new();
    if updates_for(account) {
        if let Some(notice) = update(&State::read(db)?) {
            notices.push(notice);
        }
    } else if account.admin {
        if let Some(version) = super::startup_updates::docker_candidate() {
            notices.push(Notice {
                key: format!("docker-update:{version}"),
                title: "Mise à jour de TWT Deploy disponible",
                detail: version,
                href: super::updates::ROUTE.to_owned(),
                app: UPDATES.to_owned(),
                tone: "info",
                at: None,
            });
        }
    }
    notices.extend(recent(db, account, new_console)?);
    json_reply(StatusCode::OK, notices)
}

fn update(state: &State) -> Option<Notice> {
    if state.install_module
        || state.phase.pending() && !matches!(state.phase, Phase::Queued | Phase::Checking)
    {
        return None;
    }
    let versions = [
        (apt_updates::CORE, "TWT Deploy"),
        (apt_updates::ANSIBLE, "Module Ansible"),
    ]
    .into_iter()
    .filter_map(|(package, label)| {
        apt_updates::version(&state.candidates, package)
            .map(|version| format!("{label} {version}"))
    })
    .collect::<Vec<_>>()
    .join(" · ");
    (!versions.is_empty()).then(|| Notice {
        key: format!("update:{versions}"),
        title: "Mise à jour disponible",
        detail: versions,
        href: format!("{}?review=1#update-review", super::updates::ROUTE),
        app: UPDATES.to_owned(),
        tone: "info",
        at: (state.checked_at > 0).then_some(state.checked_at),
    })
}

fn recent(db: &Connection, account: &Account, new_console: bool) -> rusqlite::Result<Vec<Notice>> {
    let devices = account.allows(Permission::DevicesRead);
    let activity = account.allows(Permission::ActivityRead);
    let admin = account.admin;
    let applications = account.allows(Permission::ApplicationsRead);
    let closed = super::activity::closed_sql("actions.id", "actions.machine_id");
    let mut statement = db.prepare(&RECENT.replace("{closed}", &closed))?;
    let rows = statement.query_map(params![devices, activity, LIMIT, admin, APPLY_NETWORK, new_console,
        applications && devices, applications && account.allows(Permission::RemoteRead)], |row| {
        let kind: String = row.get(0)?;
        let id: i64 = row.get(1)?;
        let task: Option<i64> = row.get(3)?;
        let status: String = row.get(4)?;
        let at: i64 = row.get(5)?;
        if kind.starts_with("network_") {
            let (title, detail, tone) = match (kind.as_str(), status.as_str()) {
                ("network_request", "pending") => ("Application du réseau PXE en attente", "Les réglages ont été enregistrés.", "info"),
                ("network_request", "running") => ("Application du réseau PXE en cours", "Le serveur prépare la nouvelle configuration.", "info"),
                ("network_request", _) => ("Application du réseau PXE demandée", "Les réglages ont été enregistrés.", "info"),
                (_, "success") => ("Réglages réseau appliqués", "Le serveur a terminé l’application de la configuration PXE.", "success"),
                _ => ("Échec de l’application du réseau PXE", "Consultez le journal pour connaître l’étape en échec.", "error"),
            };
            return Ok(Notice {
                key: format!("{kind}:{id}:{at}"),
                title,
                detail: detail.into(),
                href: format!("/jobs/{id}"),
                app: format!("/activite/serveur/{id}"),
                tone,
                at: Some(at),
            });
        }
        if kind == "application" {
            return application(db, id, at);
        }
        let machine: i64 = row.get(2)?;
        let title = match (kind.as_str(), status.as_str()) {
            ("boot", _) => "Démarrage PXE détecté",
            ("discovery", _) => "Inventaire reçu",
            ("disk", "success") => "Test disque terminé",
            ("disk", _) => "Échec du test disque",
            ("wipe", "success") => "Effacement terminé",
            ("wipe", _) => "Échec de l’effacement",
            ("cancelled", "closed") => "Suivi clôturé",
            ("cancelled", _) => "Opération annulée",
            ("deployment", "success") => "Provisionnement terminé",
            _ => "Échec du provisionnement",
        };
        let href = if matches!(kind.as_str(), "boot" | "discovery") {
            format!("/admin/inventaire/{machine}")
        } else if let Some(task) = task {
            format!("/tasks/{task}")
        } else {
            format!("/admin/inventaire/{machine}/tasks")
        };
        let app = match task.filter(|_| !matches!(kind.as_str(), "boot" | "discovery")) {
            Some(task) => format!("/appareils/{machine}/suivi?action={task}"),
            None => format!("/appareils/{machine}"),
        };
        Ok(Notice {
            key: format!("{kind}:{id}:{at}:{status}"),
            title,
            detail: row.get(6)?,
            href,
            app,
            tone: match status.as_str() {
                "success" => "success",
                "failed" => "error",
                _ => "info",
            },
            at: Some(at),
        })
    })?;
    rows.collect()
}

fn application(db: &Connection, id: i64, at: i64) -> rusqlite::Result<Notice> {
    db.query_row(
        "SELECT h.install_id,COALESCE(r.name,a.application),
           COALESCE(NULLIF(TRIM(m.hostname),''),m.mac,s.name),h.operation,h.step='retour' AND h.step_status='echec'
         FROM application_history h JOIN application_installs a ON a.id=h.install_id
         LEFT JOIN application_releases r ON r.id=a.release_id
         LEFT JOIN machines m ON m.id=a.machine_id LEFT JOIN remote_hosts s ON s.id=a.remote_host_id
         WHERE h.id=?1",
        [id],
        |row| {
            let (name, host): (String, String) = (row.get(1)?, row.get(2)?);
            let update = row.get::<_, String>(3)? == "update";
            let stopped = row.get::<_, Option<bool>>(4)? == Some(true);
            Ok(Notice {
                key: format!("application:{id}:{at}"),
                title: match (stopped, update) {
                    (true, _) => "Application arrêtée",
                    (false, true) => "Échec de la mise à jour d’une application",
                    (false, false) => "Échec du retour d’une application",
                },
                detail: format!("{name} sur {host}"),
                href: String::new(),
                app: format!("/applications/{}", row.get::<_, i64>(0)?),
                tone: "error",
                at: Some(at),
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renamed_packages_keep_the_same_notice_content_and_key() {
        let mut state: State = serde_json::from_str(
            r#"{"candidates":{"pxe-tools":"1.0","pxe-tools-ansible":"1.0"}}"#,
        ).unwrap();
        let previous = update(&state).unwrap();
        state.candidates = [("twt-deploy".into(), "1.0".into()), ("twt-deploy-ansible".into(), "1.0".into())].into();
        let renamed = update(&state).unwrap();
        assert_eq!(renamed.detail, previous.detail);
        assert_eq!(renamed.key, previous.key);
    }

    #[test]
    fn previously_available_update_remains_visible_during_a_check() {
        let mut state = State {
            phase: Phase::Available,
            candidates: [("pxe-tools".into(), "0.1.0~beta38".into())].into(),
            checked_at: 1,
            ..State::default()
        };
        let previous = update(&state).unwrap();
        for phase in [Phase::Queued, Phase::Checking] {
            state.phase = phase;
            let current = update(&state).unwrap();
            assert_eq!(current.key, previous.key);
            assert_eq!(current.at, previous.at);
        }
        state.phase = Phase::Installing;
        assert!(update(&state).is_none());
        state.phase = Phase::Failed;
        state.install_module = true;
        assert!(update(&state).is_none());
        state.install_module = false;
        state.phase = Phase::UpToDate;
        state.candidates.clear();
        assert!(update(&state).is_none());
    }
}
