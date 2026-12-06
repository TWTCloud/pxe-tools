// SPDX-License-Identifier: LGPL-3.0-only

use super::{escape, page, plain, redirect, ConsoleSection, ErrorBox, Reply};
use crate::worker::reviewed_export;
use hyper::StatusCode;
use rusqlite::Connection;
use std::{fmt::Write, path::Path};

fn status(db: &Connection, preset: i64, html: &mut String) -> Result<(), ErrorBox> {
    match reviewed_export::status(db, preset)? {
        Some((state, Some(sha))) if state == "success" => {
            html.push_str("<p>Sauvegardé dans Git au SHA <code>");
            escape(html, &sha);
            html.push_str("</code>.</p>");
        }
        Some((state, _)) if matches!(state.as_str(), "pending" | "running") => {
            html.push_str("<p>Export en file.</p>");
        }
        Some((state, _)) if state == "failed" => {
            html.push_str(
                "<p>Export refusé ou devenu obsolète. Le modèle reste enregistré localement.</p>",
            );
        }
        _ => html.push_str("<p>Enregistré localement.</p>"),
    }
    Ok(())
}

pub(super) fn link(db: &Connection, preset: i64, html: &mut String) -> Result<(), ErrorBox> {
    html.push_str("<section class=\"panel\"><h2>Export Git de qualification</h2>");
    status(db, preset, html)?;
    write!(
        html,
        r#"<p><a href="/presets/{preset}/review-git">Examiner l’export Git</a></p></section>"#
    )?;
    Ok(())
}

pub(super) fn serve(
    db: &Connection,
    path: &Path,
    preset: i64,
    form: Option<&[u8]>,
) -> Result<Reply, ErrorBox> {
    if !reviewed_export::visible(db)? {
        return Ok(plain(
            StatusCode::NOT_FOUND,
            "Export Git de qualification indisponible\n",
        ));
    }
    if let Some(body) = form {
        let mut fields = form_urlencoded::parse(body);
        let fingerprint = fields.next().filter(|(key, value)| {
            key == "fingerprint"
                && value.len() == 64
                && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        let Some((_, fingerprint)) = fingerprint.filter(|_| fields.next().is_none()) else {
            return Ok(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Confirmation Git invalide\n",
            ));
        };
        if !reviewed_export::confirm(path, preset, &fingerprint)? {
            return Ok(plain(
                StatusCode::CONFLICT,
                "L’export a changé. Rechargez la revue avant de confirmer.\n",
            ));
        }
        return Ok(redirect(
            StatusCode::SEE_OTHER,
            format!("/presets/{preset}/review-git"),
        ));
    }
    let mut html = format!(
        r#"<nav class="page-links"><a href="/presets/{preset}">Retour au modèle</a></nav>"#
    );
    status(db, preset, &mut html)?;
    let Some(review) = reviewed_export::preview(db, path, preset) else {
        html.push_str(
            "<p>Ce modèle ou son dépôt local ne correspond pas au jeu de qualification.</p>",
        );
        return Ok(page(
            ConsoleSection::Presets,
            "Revue de l’export Git",
            &html,
        ));
    };
    html.push_str("<p>Branche <code>main</code>, révision de départ <code>");
    escape(&mut html, &review.parent);
    html.push_str("</code>.</p><pre>");
    escape(&mut html, &review.document);
    html.push_str("</pre>");
    if review.already_present() {
        html.push_str("<p>Ce document est déjà présent dans le dépôt de qualification.</p>");
    } else {
        let fingerprint = review.fingerprint()?;
        write!(
            html,
            r#"<form method="post" action="/presets/{preset}/review-git">
<input type="hidden" name="fingerprint" value="{fingerprint}">
<button type="submit">Confirmer cet export</button></form>"#
        )?;
    }
    Ok(page(
        ConsoleSection::Presets,
        "Revue de l’export Git",
        &html,
    ))
}
