// SPDX-License-Identifier: LGPL-3.0-only
//! Bounded bridge through the existing installation handlers. Fixture-only:
//! approved data becomes a persisted inert effect, never an executable playbook.
use super::reviewed_selection::{capture, digest, scope};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;
type Error = Box<dyn std::error::Error + Send + Sync>;
const KEY: &str = "_installation_source_fixture";
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS action_fixture_sources(
 action_id INTEGER PRIMARY KEY,machine_id INTEGER NOT NULL,preset_id INTEGER NOT NULL,receipt TEXT NOT NULL,digest TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS installation_fixture_effects(
 installation_id INTEGER PRIMARY KEY,action_id INTEGER NOT NULL,receipt_digest TEXT NOT NULL,effect TEXT NOT NULL)";

fn escape(html: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\'' => html.push_str("&#39;"),
            _ => html.push(ch),
        }
    }
}
pub(crate) fn requested() -> bool {
    std::env::var("PXE_INSTALLATION_SOURCE_FIXTURE").as_deref() == Ok("on")
}
fn database(db: &Connection) -> Result<&Path, Error> {
    Ok(Path::new(
        db.path().ok_or("Fixture requires a file database")?,
    ))
}
fn validate(db: &Connection, path: &Path, receipt: &Value) -> Result<(), Error> {
    if !requested() {
        return Err("Installation fixture disabled".into());
    }
    let sources = scope(db, path)?;
    if sources.get("Config").is_none()
        || receipt["scope"] != sources
        || receipt["digest"] != digest(&receipt["source"].to_string())
        || receipt["source"]["model"]["name"] != "Recette fictive"
    {
        return Err("Installation source receipt refused".into());
    }
    for entry in receipt["source"]["files"]
        .as_object()
        .ok_or("Missing files")?
        .values()
    {
        if entry["sha256"] != digest(entry["content"].as_str().ok_or("Missing content")?) {
            return Err("Changed file".into());
        }
    }
    Ok(())
}
/// Read the fixture source while displaying the existing installation selector.
/// The POST preview and confirmation capture it again independently.
pub(crate) fn initial(db: &Connection, html: &mut String) -> Result<(), Error> {
    if !requested() {
        return Ok(());
    }
    let sources = scope(db, database(db)?)?;
    let source = capture(&sources)?;
    let receipt = json!({"scope":sources,"digest":digest(&source.to_string()),"source":source});
    validate(db, database(db)?, &receipt)?;
    review(&json!({KEY:receipt}), html)
}
pub(crate) fn prepare(
    db: &Connection,
    path: &Path,
    preset: i64,
    plan: &mut Value,
) -> Result<(), Error> {
    if !requested() {
        return Ok(());
    }
    let fixture: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM presets WHERE id=?1 AND name='Recette fictive')",
        [preset],
        |r| r.get(0),
    )?;
    if !fixture
        || plan["ansible_role"] != "base"
        || plan["pre_wipe_mode"] != "aucun" && !plan["pre_wipe_mode"].is_null()
        || !matches!(
            plan["pre_wipe_mode_json"].as_str().unwrap_or("").trim(),
            "" | "{}" | "[]"
        )
    {
        return Err("Not an inert fixture model".into());
    }
    let sources = scope(db, path)?;
    let source = capture(&sources)?;
    for key in [
        "name",
        "distro",
        "codename",
        "variant",
        "network_mode",
        "partition_mode",
        "admin_user_login",
        "root_login_mode",
        "ansible_role",
    ] {
        if plan[key] != source["model"][key] {
            return Err("Imported fixture model differs from selected plan".into());
        }
    }
    let receipt = json!({"scope":sources,"digest":digest(&source.to_string()),"source":source});
    validate(db, path, &receipt)?;
    plan[KEY] = receipt;
    Ok(())
}
pub(crate) fn review(plan: &Value, html: &mut String) -> Result<(), Error> {
    let Some(receipt) = plan.get(KEY) else {
        return Ok(());
    };
    html.push_str("<section class=\"panel\"><h2>Sources de qualification épinglées</h2><p>Aucun playbook ne sera exécuté : effet synthétique uniquement.</p><ul>");
    for (label, revision) in receipt["source"]["revisions"]
        .as_object()
        .ok_or("Missing revisions")?
    {
        html.push_str("<li>");
        escape(html, label);
        html.push_str(" <code>");
        escape(html, revision["commit"].as_str().ok_or("Missing commit")?);
        html.push_str("</code></li>");
    }
    html.push_str("</ul><p>Empreinte de l’instantané <code>");
    escape(html, receipt["digest"].as_str().ok_or("Missing digest")?);
    html.push_str("</code></p><details><summary>Fichiers et dépendances approuvés</summary><pre>");
    escape(html, &serde_json::to_string_pretty(&receipt["source"])?);
    html.push_str("</pre></details></section>");
    Ok(())
}
pub(crate) fn bind(
    db: &Connection,
    action: i64,
    machine: i64,
    preset: Option<i64>,
    plan: &Value,
) -> Result<(), Error> {
    let Some(receipt) = plan.get(KEY) else {
        return if requested() {
            Err("Missing fixture source receipt".into())
        } else {
            Ok(())
        };
    };
    validate(db, database(db)?, receipt)?;
    let preset = preset.ok_or("Missing fixture model")?;
    db.execute_batch(SCHEMA)?;
    let raw = receipt.to_string();
    db.execute("INSERT INTO action_fixture_sources(action_id,machine_id,preset_id,receipt,digest) VALUES (?1,?2,?3,?4,?5)",params![action,machine,preset,raw,digest(&raw)])?;
    Ok(())
}
pub(super) fn approved(
    db: &Connection,
    path: &Path,
    machine: i64,
    action: Option<i64>,
    plan: &Value,
) -> Result<Option<(i64, String)>, Error> {
    let Some(embedded) = plan.get(KEY) else {
        return if requested() {
            Err("No approved installation source".into())
        } else {
            Ok(None)
        };
    };
    validate(db, path, embedded)?;
    let action = action.ok_or("No approved action")?;
    if plan["_pending_action_id"] != action || plan["ansible_role"] != "base" {
        return Err("Wrong installation target".into());
    }
    let row:Option<(String,String)>=db.query_row("SELECT r.receipt,r.digest FROM action_fixture_sources r JOIN actions a ON a.id=r.action_id WHERE r.action_id=?1 AND r.machine_id=?2 AND a.machine_id=r.machine_id AND a.type='install_only' AND a.status IN ('pending','running')",params![action,machine],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let (raw, hash) = row.ok_or("No action source receipt")?;
    if hash != digest(&raw) || serde_json::from_str::<Value>(&raw)? != *embedded {
        return Err("Changed action source receipt".into());
    }
    Ok(Some((action, hash)))
}

pub(crate) fn consume(
    db: &Connection,
    path: &Path,
    installation: i64,
    machine: i64,
    action: Option<i64>,
    plan: &Value,
) -> Result<bool, Error> {
    let Some((action, hash)) = approved(db, path, machine, action, plan)? else {
        return Ok(false);
    };
    // Consume only the durable receipt. No Git read, clone, fetch, script or host operation.
    let effect = json!({"kind":"synthetic-only","installation":installation,"action":action,"machine":machine,"source":plan[KEY]["source"]});
    db.execute("INSERT INTO installation_fixture_effects(installation_id,action_id,receipt_digest,effect) VALUES (?1,?2,?3,?4)",params![installation,action,hash,effect.to_string()])?;
    db.execute("UPDATE installations SET ansible_status='success',ansible_log='Fixture : reçu consommé sans exécution de playbook.',ended_at=CURRENT_TIMESTAMP WHERE id=?1 AND ansible_status='pending'",[installation])?;
    Ok(true)
}
