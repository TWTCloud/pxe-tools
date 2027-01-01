// SPDX-License-Identifier: AGPL-3.0-only

// Surcharges d’une installation : un champ laissé vide garde la valeur du modèle.

use super::{escape, typed_password_hash, Draft, ErrorBox, Refusal};
use crate::preseed;
use crate::web::presets::{
    config_key, parsed_setting, select_option, valid_model_field, within_limits, Control, GROUPS,
};
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, fmt::Write};

const PREFIX: &str = "opt_";
const PASSWORD: &str = "admin_user_password";
const CONFIRMATION: &str = "admin_user_password_confirm";
const TEXT_FIELDS: &[(&str, &str, usize)] = &[
    ("admin_user_login", "Identifiant", 32),
    ("admin_user_fullname", "Nom complet", 128),
    ("admin_user_groups", "Groupes", 256),
];
const ACCOUNT: &[&str] = &[
    "admin_user_login",
    "admin_user_fullname",
    "admin_user_groups",
    "admin_user_pubkeys",
    "root_login_mode",
    PASSWORD,
    CONFIRMATION,
];
const ROOT_CHOICES: &[(&str, &str)] = &[
    ("", "Utiliser le modèle"),
    ("disabled", "Désactivée"),
    (
        "enabled",
        "Autorisée, avec un mot de passe root saisi pour cette installation",
    ),
];

const KEYS_HELP: &str = "Une URL HTTPS par ligne, suivie d’un libellé facultatif.";

// Les choix d’un réglage fin, le premier laissant faire le modèle ; aucun pour une saisie libre.
fn choices(control: Control) -> Vec<(&'static str, &'static str)> {
    let own = match control {
        Control::Choice(choices) => choices,
        Control::Switch => &[("true", "Oui"), ("false", "Non")][..],
        _ => return Vec::new(),
    };
    [("", "Utiliser le modèle")]
        .into_iter()
        .chain(own.iter().copied())
        .collect()
}

// Les réglages fins tels que la nouvelle console les reçoit, vides au départ.
pub(super) fn described() -> Vec<Value> {
    GROUPS
        .iter()
        .map(|&(id, title, settings)| {
            let fields: Vec<_> = settings
                .iter()
                .map(|&(key, label, control)| {
                    let (kind, help) = match control {
                        Control::Text("") | Control::List("") => ("text", String::new()),
                        Control::Text(example) | Control::List(example) => {
                            ("text", format!("Exemple : {example}"))
                        }
                        Control::RemoteKeys => ("lines", KEYS_HELP.to_owned()),
                        Control::Switch | Control::Choice(_) => ("choice", String::new()),
                    };
                    let choices: Vec<_> = choices(control)
                        .into_iter()
                        .map(|(value, label)| json!({"value":value,"label":label}))
                        .collect();
                    json!({"key":format!("{PREFIX}{key}"),"label":label,"type":kind,"value":"","help":help,"choices":choices})
                })
                .collect();
            json!({"id":id,"title":title,"fields":fields})
        })
        .collect()
}

fn fine_setting(key: &str) -> bool {
    GROUPS
        .iter()
        .any(|(_, _, settings)| settings.iter().any(|(name, _, _)| *name == key))
}

// Only what the form carried: an absent domain leaves the device's one in place.
#[derive(Default)]
pub(super) struct Overrides {
    fields: BTreeMap<String, String>,
}

impl Overrides {
    pub(super) fn accepts(name: &str) -> bool {
        name == "domain"
            || ACCOUNT.contains(&name)
            || name.strip_prefix(PREFIX).is_some_and(fine_setting)
    }

    // False when the form carried the same field twice.
    pub(super) fn insert(&mut self, name: String, value: String) -> bool {
        self.fields.insert(name, value).is_none()
    }

    fn value(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", |value| value.trim())
    }

    fn raw(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", String::as_str)
    }

    pub(super) fn has_password(&self) -> bool {
        !self.raw(PASSWORD).is_empty() || !self.raw(CONFIRMATION).is_empty()
    }

    // The domain to record on the device: empty when the model's one applies, none when not asked.
    pub(super) fn domain(&self) -> Option<String> {
        self.fields
            .get("domain")
            .map(|domain| domain.trim().to_ascii_lowercase())
    }

    // Domain, account and fine settings over the model's snapshot. The password comes apart.
    pub(super) fn apply(
        &self,
        snapshot: &mut Value,
        device_domain: Option<&str>,
    ) -> Result<(), Refusal> {
        match self.domain() {
            Some(domain) if !domain.is_empty() => {
                if !valid_model_field("domain", &domain) {
                    return Err(Refusal::invalid(
                        "domain",
                        "Indiquez un nom de domaine, par exemple atelier.example.",
                    ));
                }
                snapshot["domain"] = json!(domain);
            }
            Some(_) => {}
            None => {
                if let Some(domain) = device_domain {
                    snapshot["domain"] = json!(domain);
                }
            }
        }
        let login = self.value("admin_user_login");
        if !login.is_empty() {
            if !preseed::technical_account(login) {
                return Err(Refusal::invalid(
                    "admin_user_login",
                    "Commencez par une lettre minuscule, puis lettres, chiffres, tirets ou soulignés, 32 caractères au plus. « root » est réservé.",
                ));
            }
            snapshot["admin_user_login"] = json!(login);
        }
        for (name, message) in [
            (
                "admin_user_fullname",
                "Indiquez un nom complet de 128 caractères au plus.",
            ),
            (
                "admin_user_groups",
                "Indiquez des noms de groupes séparés par des virgules.",
            ),
            (
                "admin_user_pubkeys",
                "Indiquez une clé SSH publique par ligne.",
            ),
            (
                "root_login_mode",
                "Choisissez la connexion root dans la liste.",
            ),
        ] {
            let value = self.value(name);
            if value.is_empty() {
                continue;
            }
            if !valid_model_field(name, value) {
                return Err(Refusal::invalid(name, message));
            }
            // Line endings vary between the two posts of a reviewed installation.
            snapshot[name] = if name == "admin_user_pubkeys" {
                json!(keys(value).collect::<Vec<_>>().join("\n"))
            } else {
                json!(value)
            };
        }
        let mut applied = Map::new();
        for &(group, _, settings) in GROUPS {
            for &(name, label, control) in settings {
                let field = format!("{PREFIX}{name}");
                let value = self.value(&field);
                if value.is_empty() {
                    continue;
                }
                let key = config_key(name);
                let refusal = || Refusal::invalid(field, format!("Vérifiez le réglage « {label} »."));
                if !within_limits(control, value) {
                    return Err(refusal());
                }
                let parsed = parsed_setting(control, key, value).map_err(|_| refusal())?;
                applied.entry(group).or_insert_with(|| json!({}))[key] = parsed.clone();
                snapshot["advanced"][group][key] = parsed;
            }
        }
        // Only what was typed is judged here, so a model accepted before stays accepted.
        crate::preset_import::validate_advanced(&Value::Object(applied))
            .map_err(|reason| Refusal::invalid("", reason.to_string()))
    }

    pub(super) fn set_password(
        &self,
        snapshot: &mut Value,
    ) -> Result<Result<(), Refusal>, ErrorBox> {
        if !self.has_password() {
            return Ok(Ok(()));
        }
        Ok(typed_password_hash(
            self.raw(PASSWORD),
            self.raw(CONFIRMATION),
            [PASSWORD, CONFIRMATION],
            "Saisissez un mot de passe de compte de 12 à 128 caractères.",
        )?
        .map(|hash| {
            snapshot["admin_user_pwhash"] = json!(hash);
            // The stored ciphertext belongs to the model's password, not to this one.
            snapshot["admin_user_password_cipher"] = Value::Null;
        }))
    }

    // Carries the reviewed choices to the confirmation. Passwords are never written back.
    pub(super) fn hidden_fields(&self, html: &mut String) -> std::fmt::Result {
        for (name, value) in &self.fields {
            if name == PASSWORD || name == CONFIRMATION || value.is_empty() && name != "domain" {
                continue;
            }
            write!(html, r#"<input type="hidden" name="{name}" value=""#)?;
            escape(html, value);
            html.push_str(r#"">"#);
        }
        Ok(())
    }

    // What the confirmation page says will differ from the model.
    pub(super) fn summary(&self, html: &mut String) -> std::fmt::Result {
        let mut rows: Vec<(&str, String)> = Vec::new();
        if let Some(domain) = self.domain().filter(|domain| !domain.is_empty()) {
            rows.push(("Domaine DNS", domain));
        }
        for &(name, label, _) in TEXT_FIELDS {
            if !self.value(name).is_empty() {
                rows.push((label, self.value(name).to_owned()));
            }
        }
        let count = keys(self.value("admin_user_pubkeys")).count();
        if count > 0 {
            rows.push((
                "Clés SSH publiques",
                format!("{count} à la place de celles du modèle"),
            ));
        }
        if let Some((_, label)) = ROOT_CHOICES
            .iter()
            .find(|(value, _)| !value.is_empty() && *value == self.value("root_login_mode"))
        {
            rows.push(("Connexion root", (*label).to_owned()));
        }
        for &(_, _, settings) in GROUPS {
            for &(name, label, control) in settings {
                let value = self.value(&format!("{PREFIX}{name}"));
                if value.is_empty() {
                    continue;
                }
                let shown = match control {
                    // An address of a proxy may carry credentials.
                    _ if name == "proxy" => "défini".to_owned(),
                    Control::Switch => if value == "true" { "Oui" } else { "Non" }.to_owned(),
                    Control::Choice(choices) => choices
                        .iter()
                        .find(|(choice, _)| *choice == value)
                        .map_or(value, |&(_, title)| title)
                        .to_owned(),
                    Control::RemoteKeys => format!("{} URL", keys(value).count()),
                    _ => value.to_owned(),
                };
                rows.push((label, shown));
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        html.push_str(r#"<section class="panel"><h2>Réglages propres à cette installation</h2><dl class="wizard-summary">"#);
        for (label, value) in rows {
            html.push_str("<dt>");
            escape(html, label);
            html.push_str("</dt><dd>");
            escape(html, &value);
            html.push_str("</dd>");
        }
        html.push_str("</dl></section>");
        Ok(())
    }
}

fn keys(value: &str) -> impl Iterator<Item = &str> {
    value.lines().map(str::trim).filter(|line| !line.is_empty())
}

pub(super) fn domain_field(html: &mut String, draft: &Draft, stored: &str) -> std::fmt::Result {
    write!(
        html,
        r#"<div class="field"><label for="override-domain">Domaine DNS (facultatif)</label><input id="override-domain" name="domain" maxlength="253" autocapitalize="none" spellcheck="false"{} value=""#,
        draft.attributes("domain", "override-domain-help")
    )?;
    escape(html, draft.value("domain", stored));
    html.push_str(r#"">"#);
    draft.problem(html, "domain");
    html.push_str(r#"<small id="override-domain-help">Vide : le domaine du modèle.</small></div>"#);
    Ok(())
}

// Both fields stay empty, whatever was typed before a refusal.
// `required` : sans modèle ni clé SSH, ce mot de passe est le seul accès au compte.
pub(super) fn password_fields(html: &mut String, draft: &Draft, required: bool) -> std::fmt::Result {
    let (first, mark) = if required {
        ("Mot de passe du compte", " required")
    } else {
        ("Nouveau mot de passe du compte (facultatif)", "")
    };
    for (name, label) in [(PASSWORD, first), (CONFIRMATION, "Confirmer ce mot de passe")] {
        write!(
            html,
            r#"<div class="field"><label for="override-{name}">{label}</label><input id="override-{name}" name="{name}" type="password" autocomplete="new-password" maxlength="128"{}{mark}>"#,
            draft.attributes(name, "")
        )?;
        draft.problem(html, name);
        html.push_str("</div>");
    }
    Ok(())
}

// `password` is false on the first step of a review, which asks for no secret.
// `modelless` : le formulaire permet de partir sans modèle, le compte se saisit alors ici.
pub(super) fn fields(html: &mut String, draft: &Draft, password: bool, modelless: bool) -> std::fmt::Result {
    let typed = |name: &str| !draft.value(name, "").is_empty();
    let fine = GROUPS.iter().any(|(_, _, settings)| {
        settings
            .iter()
            .any(|(name, _, _)| typed(&format!("{PREFIX}{name}")))
    });
    let account = ACCOUNT
        .iter()
        .any(|name| typed(name) || !draft.attributes(name, "").is_empty());
    let open = if fine || account || modelless { " open" } else { "" };
    let help = if modelless {
        "Un champ laissé vide garde la valeur du modèle. Sans modèle, indiquez au moins l’identifiant du compte, avec une clé SSH ou un mot de passe saisi à la vérification."
    } else {
        "Un champ laissé vide garde la valeur du modèle."
    };
    write!(
        html,
        r#"<details class="form-stack"{open}><summary>Compte administrateur et réglages de cette installation</summary>
<p>{help}</p>
<fieldset class="form-stack"><legend>Compte administrateur</legend>"#
    )?;
    for &(name, label, limit) in TEXT_FIELDS {
        write!(
            html,
            r#"<div class="field"><label for="override-{name}">{label}</label><input id="override-{name}" name="{name}" maxlength="{limit}" autocomplete="off" spellcheck="false"{} value=""#,
            draft.attributes(name, "")
        )?;
        escape(html, draft.value(name, ""));
        html.push_str(r#"">"#);
        draft.problem(html, name);
        html.push_str("</div>");
    }
    if password {
        password_fields(html, draft, false)?;
    } else {
        html.push_str("<p>Le mot de passe du compte se saisit à l’étape de vérification.</p>");
    }
    write!(
        html,
        r#"<div class="field"><label for="override-admin_user_pubkeys">Clés SSH publiques</label><textarea id="override-admin_user_pubkeys" name="admin_user_pubkeys" rows="3" maxlength="8192" spellcheck="false"{}>"#,
        draft.attributes("admin_user_pubkeys", "override-pubkeys-help")
    )?;
    escape(html, draft.value("admin_user_pubkeys", ""));
    html.push_str("</textarea>");
    draft.problem(html, "admin_user_pubkeys");
    write!(
        html,
        r#"<small id="override-pubkeys-help">Une clé par ligne. Elles remplacent celles du modèle.</small></div>
<div class="field"><label for="override-root_login_mode">Connexion root</label><select id="override-root_login_mode" name="root_login_mode"{}>"#,
        draft.attributes("root_login_mode", "")
    )?;
    for &(value, label) in ROOT_CHOICES {
        select_option(html, draft.value("root_login_mode", ""), value, label)?;
    }
    html.push_str("</select>");
    draft.problem(html, "root_login_mode");
    html.push_str("</div></fieldset>");
    let open = if fine { " open" } else { "" };
    write!(
        html,
        r#"<details class="form-stack"{open}><summary>Réglages fins de Debian</summary>"#
    )?;
    for &(_, title, settings) in GROUPS {
        write!(
            html,
            r#"<fieldset class="form-stack"><legend>{title}</legend>"#
        )?;
        for &(key, label, control) in settings {
            fine_field(html, draft, &format!("{PREFIX}{key}"), label, control)?;
        }
        html.push_str("</fieldset>");
    }
    html.push_str("</details></details>");
    Ok(())
}

fn fine_field(
    html: &mut String,
    draft: &Draft,
    name: &str,
    label: &str,
    control: Control,
) -> std::fmt::Result {
    let current = draft.value(name, "");
    write!(
        html,
        r#"<div class="field"><label for="override-{name}">{label}</label>"#
    )?;
    match control {
        Control::Text(example) | Control::List(example) => {
            write!(
                html,
                r#"<input id="override-{name}" name="{name}" maxlength="1024" spellcheck="false"{} value=""#,
                draft.attributes(name, "")
            )?;
            escape(html, current);
            html.push_str(r#"">"#);
            if !example.is_empty() {
                html.push_str("<small>Exemple : ");
                escape(html, example);
                html.push_str("</small>");
            }
        }
        Control::RemoteKeys => {
            write!(
                html,
                r#"<textarea id="override-{name}" name="{name}" rows="3" maxlength="8192" spellcheck="false"{}>"#,
                draft.attributes(name, "")
            )?;
            escape(html, current);
            write!(html, "</textarea><small>{KEYS_HELP}</small>")?;
        }
        Control::Switch | Control::Choice(_) => {
            write!(html, r#"<select id="override-{name}" name="{name}"{}>"#, draft.attributes(name, ""))?;
            for (value, title) in choices(control) {
                select_option(html, current, value, title)?;
            }
            html.push_str("</select>");
        }
    }
    draft.problem(html, name);
    html.push_str("</div>");
    Ok(())
}
