// SPDX-License-Identifier: LGPL-3.0-only

use super::{diagnostics::mode_label, escape, Device, ErrorBox};
use crate::{
    disk_identity,
    pxe::{
        array_values,
        disk_test::{
            job_identity,
            qualification::{self, Grade},
        },
    },
    web::ui::status_badge,
};
use rusqlite::Connection;
use serde_json::Value;
use std::fmt::Write;

pub(in crate::web) struct DiskHistory {
    pub(in crate::web) path: String,
    pub(in crate::web) serial: String,
    pub(in crate::web) tests: Vec<Test>,
}

pub(in crate::web) struct Test {
    pub(in crate::web) id: i64,
    pub(in crate::web) date: String,
    pub(in crate::web) mode: String,
    pub(in crate::web) grade: Grade,
    measured: bool,
}

impl Test {
    // Sans objet pour un test qui ne lit pas la surface du disque.
    pub(in crate::web) fn slowdowns_measured(&self) -> Option<bool> {
        self.mode.starts_with("badblocks_").then_some(self.measured)
    }
}

pub(in crate::web) fn collect(
    db: &Connection,
    device: &Device,
) -> Result<Vec<DiskHistory>, ErrorBox> {
    let mut query = db.prepare(
        "SELECT t.id,t.jobs_json,t.results_json,t.job_status,COALESCE(t.ended_at,t.started_at,t.created_at)
         FROM disk_tests t WHERE EXISTS (
           SELECT 1 FROM json_each(CASE WHEN json_valid(t.jobs_json) THEN t.jobs_json END) AS job
           WHERE upper(trim(json_extract(CASE WHEN job.type='object' THEN job.value END,'$.identity.value')))=?1
             AND json_extract(CASE WHEN job.type='object' THEN job.value END,'$.identity.kind') IN ('serial','wwid')
             AND COALESCE(json_extract(CASE WHEN job.type='object' THEN job.value END,'$.identity.status'),'valid')='valid'
         ) ORDER BY t.id DESC LIMIT 20",
    )?;
    let mut disks = Vec::new();
    // Une taille ne suit pas un disque d’une machine à l’autre : ses tests ne se lisent que dans l’activité.
    let followed = device
        .disks()
        .filter(|(_, _, proof)| proof["kind"] != disk_identity::SOLE_DISK);
    for (path, serial, _) in followed {
        let mut rows = query.query([&serial])?;
        let mut tests = Vec::new();
        while let Some(row) = rows.next()? {
            let test: i64 = row.get(0)?;
            let jobs: Value = serde_json::from_str(&row.get::<_, String>(1)?).unwrap_or_default();
            let results: Value = row
                .get::<_, Option<String>>(2)?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            let status: String = row.get(3)?;
            let Some(job) =
                array_values(&jobs).find(|job| job_identity(job).as_deref() == Some(&serial))
            else {
                continue;
            };
            let mode = job["mode"].as_str().unwrap_or_default();
            let mut matching = array_values(&results).filter(|result| {
                result["disk"] == job["disk"]
                    && result["mode"] == job["mode"]
                    && disk_identity::serial(&result["serial"]).as_deref() == Some(&serial)
            });
            let result = matching.next().filter(|_| matching.next().is_none());
            let grade = match (status.as_str(), result) {
                ("success" | "failed", Some(result)) => {
                    qualification::grade(db, test, &serial, mode, result)?
                }
                ("success" | "failed", None) => {
                    Grade::incomplete("Résultat absent ou identité du disque non confirmée")
                }
                _ => Grade::incomplete("Test en attente, en cours ou interrompu"),
            };
            let date = match result.and_then(|result| result["completed_at"].as_str()) {
                Some(date) => date.to_owned(),
                None => row.get(4)?,
            };
            let measured = result.is_some_and(|result| result["evidence"]["stalls"].is_array());
            tests.push(Test {
                id: test,
                date,
                mode: mode.to_owned(),
                grade,
                measured,
            });
        }
        disks.push(DiskHistory {
            path,
            serial,
            tests,
        });
    }
    Ok(disks)
}

pub(super) fn render(
    db: &Connection,
    html: &mut String,
    device: &Device,
    link_activity: bool,
    repair: Option<i64>,
) -> Result<(), ErrorBox> {
    html.push_str(
        r#"<section class="panel" id="diagnostics"><h2>Fiabilité et historique des disques</h2>"#,
    );
    let disks = collect(db, device)?;
    if disks.is_empty() {
        html.push_str("<p>Aucun disque identifié par un numéro de série ou un WWID unique. Les tests d’un disque sans identifiant se consultent dans l’activité.</p></section>");
        return Ok(());
    }
    for DiskHistory {
        path,
        serial,
        tests,
    } in disks
    {
        html.push_str("<details><summary><code>");
        escape(html, &serial);
        html.push_str("</code><span>");
        escape(html, &path);
        html.push_str("</span> ");
        if let Some(last) = tests.first() {
            badge(html, &last.grade);
        }
        html.push_str("</summary>");
        if let Some(last) = tests.first() {
            let placement = last.grade.rank.map_or(
                "Test incomplet. Relancez un diagnostic avant de décider.",
                |rank| {
                    [
                        "Données de production avec sauvegarde.",
                        "Stockage redondant ou données reproductibles ou sauvegardées ailleurs.",
                        "Données jetables uniquement.",
                        "Disque à remplacer.",
                    ][rank]
                },
            );
            write!(html, "<p>{placement}</p>")?;
            if let Some(id) = repair.filter(|_| last.grade.rank == Some(3)) {
                write!(html, r#"<form method="post" action="/admin/inventaire/{id}/disktest-repair"><input type="hidden" name="serial" value=""#)?;
                escape(html, &serial);
                html.push_str(r#""><button class="button--danger">Réparer…</button> <small class="record-meta">Réécrit tout le disque : ses données sont effacées.</small></form>"#);
            }
            html.push_str(r#"<div class="table-region" role="region" tabindex="0" aria-label="Historique des tests"><table><thead><tr><th scope="col">Date (UTC)</th><th scope="col">Test</th><th scope="col">Note</th><th scope="col">Constats</th></tr></thead><tbody>"#);
            for test in tests {
                html.push_str("<tr><td>");
                escape(html, &test.date);
                html.push_str("</td><td>");
                if link_activity {
                    write!(html, "<a href=\"/disktests/{}\">", test.id)?;
                }
                escape(html, mode_label(&test.mode));
                if link_activity {
                    html.push_str("</a>");
                }
                html.push_str("</td><td>");
                badge(html, &test.grade);
                html.push_str("</td><td>");
                escape(html, &test.grade.reasons.join(" · "));
                if test.slowdowns_measured() == Some(false) {
                    html.push_str(
                        "<small class=\"record-meta\">Ralentissements non mesurés.</small>",
                    );
                }
                html.push_str("</td></tr>");
            }
            html.push_str("</tbody></table></div>");
        } else {
            html.push_str("<p>Aucun test enregistré pour ce disque.</p>");
        }
        html.push_str("</details>");
    }
    html.push_str("</section>");
    Ok(())
}

fn badge(html: &mut String, grade: &Grade) {
    let (tone, text) = match grade.rank {
        Some(0) => ("success", "A"),
        Some(1) => ("active", "B"),
        Some(2) => ("pending", "C"),
        Some(3) => ("failed", "D"),
        _ => ("neutral", "Incomplet"),
    };
    status_badge(html, tone, text);
}
