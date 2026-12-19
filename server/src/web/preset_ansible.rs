// SPDX-License-Identifier: LGPL-3.0-only

use super::{admin::escape, presets::valid_playbook, ErrorBox};
use crate::setting;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write;

const KEYS: [&str; 4] = [
    "ansible_repo_url",
    "ansible_repo_branch",
    "ansible_repo_profile",
    "ansible_playbooks_dir",
];

pub(super) enum Choices {
    Local,
    Pending,
    Profile(Vec<String>),
}

impl Choices {
    pub(super) fn read(db: &Connection) -> Result<Self, ErrorBox> {
        let entries: Vec<_> = KEYS
            .iter()
            .map(|key| setting(db, key))
            .collect::<rusqlite::Result<_>>()?;
        if entries[2].trim().is_empty() {
            return Ok(Self::Local);
        }
        let fingerprint: String = Sha256::digest(entries.join("\0"))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let status: Value =
            serde_json::from_str(&setting(db, "ansible_runtime_status")?).unwrap_or_default();
        let now = crate::now();
        if status["profile_fingerprint"] == fingerprint
            && status["checked_at"]
                .as_i64()
                .is_some_and(|time| (now - 180..=now + 30).contains(&time))
        {
            if let Some(roles) = status["playbooks"].as_array() {
                let choices = roles
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|role| valid_playbook(role))
                    .map(str::to_owned)
                    .collect();
                return Ok(Self::Profile(choices));
            }
        }
        Ok(Self::Pending)
    }

    pub(super) fn allows(&self, role: &str) -> bool {
        role.is_empty()
            || valid_playbook(role)
                && match self {
                    Self::Local => true,
                    Self::Pending => false,
                    Self::Profile(roles) => roles.iter().any(|current| current == role),
                }
    }

    pub(super) fn roles(&self) -> Option<&[String]> {
        match self {
            Self::Profile(roles) => Some(roles),
            _ => None,
        }
    }

    fn select(&self, output: &mut String, role: &str) -> std::fmt::Result {
        output.push_str(r#"<div class="field"><label for="debian-playbook">Playbook</label>"#);
        match self {
            Self::Local => {
                output.push_str(r#"<input id="debian-playbook" name="ansible_role" maxlength="128" placeholder="baseline" value=""#);
                escape(output, role);
                output.push_str(r#""><small>Indiquez le nom du fichier dans playbooks/, sans l’extension.</small>"#);
            }
            Self::Profile(roles) => {
                output.push_str(r#"<select id="debian-playbook" name="ansible_role">"#);
                super::presets::playbook_option(output, role, "", "Aucun playbook")?;
                for name in roles {
                    super::presets::playbook_option(output, role, name, name)?;
                }
                if !role.is_empty() && !self.allows(role) {
                    super::presets::playbook_option(
                        output,
                        role,
                        role,
                        &format!("{role} · absent du profil actuel"),
                    )?;
                }
                output.push_str("</select>");
            }
            Self::Pending => {
                output.push_str(r#"<select id="debian-playbook" disabled><option>"#);
                escape(
                    output,
                    if role.is_empty() {
                        "Profil à vérifier"
                    } else {
                        role
                    },
                );
                output.push_str(r#"</option></select><small>Synchronisez le dépôt Git, puis attendez que le service valide son profil.</small>"#);
            }
        }
        output.push_str("</div>");
        Ok(())
    }
}

pub(super) fn extra_json(raw: &str) -> Option<Option<String>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Some(None);
    }
    if raw.len() > 8192 {
        return None;
    }
    let payload = serde_json::from_str::<Value>(raw).ok()?;
    payload.is_object().then(|| Some(payload.to_string()))
}

fn render_fields(
    html: &mut String,
    choices: &Choices,
    role: &str,
    extra: &str,
) -> std::fmt::Result {
    choices.select(html, role)?;
    html.push_str(r#"<div class="field"><label for="debian-playbook-vars">Variables supplémentaires (objet JSON)</label>
<textarea id="debian-playbook-vars" name="ansible_extra_vars" rows="4" maxlength="8192" spellcheck="false" placeholder='{&quot;environment&quot;:&quot;test&quot;}'>"#);
    escape(html, extra);
    html.push_str(r#"</textarea><small>Utilisez Ansible Vault pour les secrets.</small></div>"#);
    Ok(())
}

pub(super) fn model(
    db: &Connection,
    html: &mut String,
    role: &str,
    vars: &str,
) -> Result<(), ErrorBox> {
    html.push_str(r#"<fieldset class="panel form-stack"><legend>Provisionnement Ansible</legend>"#);
    render_fields(html, &Choices::read(db)?, role, vars)?;
    html.push_str(r#"<p><a href="/settings/ansible">Configurer le dépôt Git et le module Ansible</a></p></fieldset>"#);
    Ok(())
}

pub(super) fn deployment<'a>(
    db: &Connection,
    html: &mut String,
    submitted: impl Fn(&str) -> &'a str,
) -> Result<(), ErrorBox> {
    if setting(db, "ansible_enabled")? != "on" {
        return Ok(());
    }
    let mode = submitted("ansible_mode");
    let open = if mode.is_empty() { "" } else { " open" };
    html.push_str(&format!(
        r#"<details class="form-stack"{open}><summary>Provisionnement Ansible de cette installation</summary>
<div class="field"><label for="debian-ansible-mode">Configuration</label>
<select id="debian-ansible-mode" name="ansible_mode">"#
    ));
    for (value, label) in [
        ("", "Utiliser le modèle"),
        ("off", "Installer sans Ansible"),
        ("override", "Choisir le playbook et les variables ci-dessous"),
    ] {
        let selected = if value == mode && !mode.is_empty() { " selected" } else { "" };
        html.push_str(&format!(
            "\n<option value=\"{value}\"{selected}>{label}</option>"
        ));
    }
    html.push_str("\n</select></div>");
    render_fields(
        html,
        &Choices::read(db)?,
        submitted("ansible_role"),
        submitted("ansible_extra_vars"),
    )?;
    html.push_str("</details>");
    Ok(())
}

#[derive(Default, Deserialize)]
pub(super) struct Override {
    #[serde(default)]
    pub(super) ansible_mode: String,
    #[serde(default)]
    pub(super) ansible_role: String,
    #[serde(default)]
    pub(super) ansible_extra_vars: String,
}

impl Override {
    pub(super) fn accepts(key: &str) -> bool {
        matches!(key, "ansible_mode" | "ansible_role" | "ansible_extra_vars")
    }

    pub(super) fn apply(
        &self,
        db: &Connection,
        plan: &mut Value,
        allowed: bool,
    ) -> Result<(), ErrorBox> {
        if !allowed || setting(db, "ansible_enabled")? != "on" {
            return if self.ansible_mode.is_empty()
                && self.ansible_role.is_empty()
                && self.ansible_extra_vars.is_empty()
            {
                Ok(())
            } else {
                Err("Le droit d’exécuter Ansible et un module actif sont requis pour modifier le playbook.".into())
            };
        }
        match self.ansible_mode.as_str() {
            "" if self.ansible_role.is_empty() && self.ansible_extra_vars.is_empty() => Ok(()),
            "off" if self.ansible_role.is_empty() && self.ansible_extra_vars.is_empty() => {
                plan["ansible_role"] = Value::Null;
                plan["ansible_extra_vars"] = Value::Null;
                Ok(())
            }
            "override"
                if !self.ansible_role.is_empty()
                    && Choices::read(db)?.allows(&self.ansible_role) =>
            {
                let vars = extra_json(&self.ansible_extra_vars)
                    .ok_or("Les variables Ansible doivent former un objet JSON.")?;
                plan["ansible_role"] = json!(self.ansible_role);
                plan["ansible_extra_vars"] = json!(vars);
                Ok(())
            }
            _ => Err(
                "Choisissez un playbook autorisé et le mode de provisionnement correspondant."
                    .into(),
            ),
        }
    }

    pub(super) fn hidden_fields(&self, html: &mut String) -> std::fmt::Result {
        for (name, value) in [
            ("ansible_mode", &self.ansible_mode),
            ("ansible_role", &self.ansible_role),
            ("ansible_extra_vars", &self.ansible_extra_vars),
        ] {
            if !value.is_empty() {
                write!(html, r#"<input type="hidden" name="{name}" value=""#)?;
                escape(html, value);
                html.push_str(r#"">"#);
            }
        }
        Ok(())
    }
}
