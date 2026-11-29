// SPDX-License-Identifier: LGPL-3.0-only

use super::{diagnostics::mode_label, escape, Device, ErrorBox};
use crate::{
    disk_identity,
    pxe::{
        array_values,
        disk_test::{
            job_serial,
            qualification::{self, Grade},
        },
    },
    web::ui::status_badge,
};
use rusqlite::Connection;
use serde_json::Value;
use std::fmt::Write;

pub(super) fn render(
    db: &Connection,
    html: &mut String,
    device: &Device,
    link_activity: bool,
) -> Result<(), ErrorBox> {
    html.push_str(
        r#"<section class="panel" id="diagnostics"><h2>Fiabilité et historique des disques</h2>"#,
    );
    let disks: Vec<_> = device
        .disks()
        .filter(|(_, _, identity)| identity["kind"] == "serial")
        .collect();
    if disks.is_empty() {
        html.push_str("<p>Aucun disque identifié par un numéro de série unique.</p></section>");
        return Ok(());
    }
    let mut query = db.prepare(
        "SELECT t.id,t.jobs_json,t.results_json,t.job_status,COALESCE(t.ended_at,t.started_at,t.created_at)
         FROM disk_tests t WHERE EXISTS (
           SELECT 1 FROM json_each(CASE WHEN json_valid(t.jobs_json) THEN t.jobs_json END) AS job
           WHERE upper(trim(json_extract(CASE WHEN job.type='object' THEN job.value END,'$.identity.value')))=?1
             AND json_extract(CASE WHEN job.type='object' THEN job.value END,'$.identity.kind')='serial'
             AND COALESCE(json_extract(CASE WHEN job.type='object' THEN job.value END,'$.identity.status'),'valid')='valid'
         ) ORDER BY t.id DESC LIMIT 20",
    )?;
    for (path, serial, _) in disks {
        let mut rows = query.query([&serial])?;
        let mut history = Vec::new();
        while let Some(row) = rows.next()? {
            let test: i64 = row.get(0)?;
            let jobs: Value = serde_json::from_str(&row.get::<_, String>(1)?).unwrap_or_default();
            let results: Value = row
                .get::<_, Option<String>>(2)?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            let status: String = row.get(3)?;
            let Some(job) =
                array_values(&jobs).find(|job| job_serial(job).as_deref() == Some(&serial))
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
            history.push((
                test,
                date,
                mode_label(mode).to_owned(),
                grade,
                measured,
                mode.starts_with("badblocks_"),
            ));
        }
        html.push_str("<details><summary><code>");
        escape(html, &serial);
        html.push_str("</code><span>");
        escape(html, &path);
        html.push_str("</span> ");
        if let Some((_, _, _, grade, _, _)) = history.first() {
            badge(html, grade);
        }
        html.push_str("</summary>");
        if let Some((_, _, _, last, _, _)) = history.first() {
            let placement = last.rank.map_or(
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
            html.push_str(r#"<div class="table-region" role="region" tabindex="0" aria-label="Historique des tests"><table><thead><tr><th scope="col">Date (UTC)</th><th scope="col">Test</th><th scope="col">Note</th><th scope="col">Constats</th></tr></thead><tbody>"#);
            for (id, date, label, grade, measured, surface) in history {
                html.push_str("<tr><td>");
                escape(html, &date);
                html.push_str("</td><td>");
                if link_activity {
                    write!(html, "<a href=\"/disktests/{id}\">")?;
                }
                escape(html, &label);
                if link_activity {
                    html.push_str("</a>");
                }
                html.push_str("</td><td>");
                badge(html, &grade);
                html.push_str("</td><td>");
                escape(html, &grade.reasons.join(" · "));
                if surface && !measured {
                    html.push_str(
                        "<small class=\"record-meta\">Ralentissements non mesurés.</small>",
                    );
                }
                html.push_str("</td></tr>");
            }
            html.push_str("</tbody></table></div>");
        } else {
            html.push_str("<p>Aucun test enregistré pour ce numéro de série.</p>");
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
