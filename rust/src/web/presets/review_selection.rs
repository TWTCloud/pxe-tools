// SPDX-License-Identifier: LGPL-3.0-only
use super::{escape, page, plain, redirect, ConsoleSection, ErrorBox, Reply};
use crate::worker::reviewed_selection as selection;
use hyper::StatusCode;
use rusqlite::Connection;
use std::{fmt::Write, path::Path};
pub(super) fn link(db: &Connection, preset: i64, html: &mut String) -> Result<(), ErrorBox> {
    if selection::visible(db)? {
        write!(html,"<p><a href=\"/presets/{preset}/review-selection\">Sélection modèle et playbook de qualification</a></p>")?;
    }
    Ok(())
}
pub(super) fn serve(
    db: &Connection,
    path: &Path,
    preset: i64,
    form: Option<&[u8]>,
) -> Result<Reply, ErrorBox> {
    if !selection::visible(db)?
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM presets WHERE id=?1 AND name='Fixture')",
            [preset],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(plain(StatusCode::NOT_FOUND, "Qualification indisponible\n"));
    }
    if let Some(body) = form {
        let fields: Vec<_> = form_urlencoded::parse(body).collect();
        let id = if fields.len() == 1 && fields[0].0 == "review" {
            fields[0].1.parse::<i64>().ok().filter(|id| *id > 0)
        } else {
            None
        };
        let Some(id) = id else {
            return Ok(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Confirmation invalide\n",
            ));
        };
        return match selection::confirm(path, preset, id).unwrap_or(None) {
            Some(job) => Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{job}"))),
            None => Ok(plain(
                StatusCode::CONFLICT,
                "Source indisponible ou modifiée. Relisez la sélection.\n",
            )),
        };
    }
    let mut html =
        String::from("<p>Qualification synthétique : aucune installation ni action machine.</p>");
    let view = match selection::open(path, preset) {
        Ok(view) => view,
        Err(_) => {
            return Ok(plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "Source de qualification indisponible. Lancement refusé.\n",
            ))
        }
    };
    match view {
        Some(view) => {
            html.push_str(if view.current {
                "<p role=\"status\">courant</p>"
            } else {
                "<p role=\"status\">copie datée — lancement refusé</p>"
            });
            html.push_str("<p>Copie observée (UTC) le ");
            escape(&mut html, &view.seen);
            html.push_str("</p><label>Modèle <select><option>");
            escape(
                &mut html,
                view.snapshot["model"]["name"].as_str().unwrap_or("Aucun"),
            );
            html.push_str("</option></select></label><p>Playbook : base</p><ul>");
            if let Some(refs) = view.snapshot["revisions"].as_object() {
                for (label, revision) in refs {
                    html.push_str("<li>");
                    escape(&mut html, label);
                    html.push_str(" <code>");
                    escape(&mut html, revision["commit"].as_str().unwrap_or_default());
                    html.push_str("</code></li>");
                }
            }
            html.push_str("</ul><h2>Modèle relu</h2><pre>");
            escape(
                &mut html,
                &serde_json::to_string_pretty(&view.snapshot["model"])?,
            );
            html.push_str("</pre><h2>Fichiers et dépendances épinglés</h2><ul>");
            if let Some(files) = view.snapshot["files"].as_object() {
                for (name, entry) in files {
                    html.push_str("<li><code>");
                    escape(&mut html, name);
                    html.push_str("</code> · SHA-256 <code>");
                    escape(&mut html, entry["sha256"].as_str().unwrap_or_default());
                    html.push_str("</code><pre>");
                    escape(&mut html, entry["content"].as_str().unwrap_or_default());
                    html.push_str("</pre></li>");
                }
            }
            html.push_str("</ul>");
            if view.current {
                write!(html,"<form method=\"post\" action=\"/presets/{preset}/review-selection\"><input type=\"hidden\" name=\"review\" value=\"{}\"><button>Confirmer la sélection synthétique</button></form>",view.id)?;
            } else {
                html.push_str("<button disabled>Confirmer la sélection synthétique</button>");
            }
        }
        None => html.push_str("<p role=\"status\">Source indisponible. Lancement refusé.</p>"),
    }
    Ok(page(ConsoleSection::Presets, "Modèle et playbook", &html))
}
