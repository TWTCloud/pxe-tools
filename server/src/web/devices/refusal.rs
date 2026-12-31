// SPDX-License-Identifier: AGPL-3.0-only

use super::escape;
use hyper::StatusCode;
use std::{borrow::Cow, collections::HashMap};

pub(in crate::web) const DISK_CHANGED: &str = "disk_changed";

// Why a form was refused, and the field to correct when there is a single one.
#[derive(Debug)]
pub(in crate::web) struct Refusal {
    pub(in crate::web) status: StatusCode,
    // Ce que lit la nouvelle console ; les pages ne montrent que la phrase.
    pub(in crate::web) code: &'static str,
    pub(in crate::web) field: Cow<'static, str>,
    pub(in crate::web) message: Cow<'static, str>,
}

impl Refusal {
    pub(in crate::web) fn invalid(field: impl Into<Cow<'static, str>>, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "invalid_request",
            field: field.into(),
            message: message.into(),
        }
    }

    pub(in crate::web) fn conflict(field: &'static str, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "refused",
            ..Self::invalid(field, message)
        }
    }

    pub(in crate::web) fn unconfirmed(message: &'static str) -> Self {
        Self {
            code: "confirmation_required",
            ..Self::invalid("confirm", message)
        }
    }

    pub(in crate::web) fn disk_changed(message: &'static str) -> Self {
        Self {
            code: DISK_CHANGED,
            ..Self::conflict("", message)
        }
    }

    /// L’API reçoit une clé d’unicité déjà prise.
    pub(in crate::web) fn reused_key() -> Self {
        Self {
            code: "idempotency_key_reused",
            ..Self::invalid("", "Cette clé d’unicité a déjà servi pour une autre demande. Envoyez une nouvelle clé.")
        }
    }

    pub(in crate::web) fn missing() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            ..Self::invalid("", "Appareil introuvable.")
        }
    }
}

// The submitted values of a refused form, empty when the form is opened for the first time.
#[derive(Default)]
pub(in crate::web) struct Draft {
    values: HashMap<String, String>,
    refusal: Option<Refusal>,
}

impl Draft {
    pub(in crate::web) fn new(form: &[u8], refusal: Refusal) -> Self {
        Self {
            values: form_urlencoded::parse(form).into_owned().collect(),
            refusal: Some(refusal),
        }
    }

    pub(in crate::web) fn value<'a>(&'a self, field: &str, default: &'a str) -> &'a str {
        self.values.get(field).map_or(default, String::as_str)
    }

    // Une première ouverture dont certains champs partent d’une valeur déjà connue.
    pub(in crate::web) fn prefill<K: Into<String>>(values: impl IntoIterator<Item = (K, String)>) -> Self {
        Self {
            values: values.into_iter().map(|(field, value)| (field.into(), value)).collect(),
            refusal: None,
        }
    }

    pub(in crate::web) fn first_opening(&self) -> bool {
        self.refusal.is_none() && self.values.is_empty()
    }

    // An unchecked box posts nothing: only the first opening of a form takes the default.
    pub(in crate::web) fn keeps_checked(&self, field: &str) -> bool {
        self.refusal.is_none() || self.values.contains_key(field)
    }

    // Selects the submitted choice again in options that are already rendered.
    pub(in crate::web) fn select(&self, options: &mut String, field: &str) {
        let Some(value) = self.values.get(field) else {
            return;
        };
        let mut option = String::from("<option value=\"");
        escape(&mut option, value);
        option.push('"');
        if let Some(position) = options.find(&option) {
            options.insert_str(position + option.len(), " selected");
        }
    }

    // A refusal without a field concerns the whole form, never a field without a name.
    fn refusal_of(&self, field: &str) -> Option<&Refusal> {
        self.refusal
            .as_ref()
            .filter(|refusal| !field.is_empty() && refusal.field == field)
    }

    pub(in crate::web) fn attributes(&self, field: &str, help: &str) -> String {
        match (self.refusal_of(field).is_some(), help) {
            (true, "") => {
                r#" aria-invalid="true" aria-describedby="form-problem" autofocus"#.into()
            }
            (true, help) => {
                format!(r#" aria-invalid="true" aria-describedby="form-problem {help}" autofocus"#)
            }
            (false, "") => String::new(),
            (false, help) => format!(r#" aria-describedby="{help}""#),
        }
    }

    // The message next to the field to correct.
    pub(in crate::web) fn problem(&self, html: &mut String, field: &str) {
        if let Some(refusal) = self.refusal_of(field) {
            html.push_str(r#"<small class="field-error" id="form-problem">"#);
            escape(html, &refusal.message);
            html.push_str("</small>");
        }
    }

    // The message at the top of the form. The field to correct carries its own explanation.
    pub(in crate::web) fn notice(&self, html: &mut String) {
        self.summary(html, "Rien n’a été programmé.");
    }

    pub(in crate::web) fn unsaved_notice(&self, html: &mut String) {
        self.summary(html, "Rien n’a été enregistré.");
    }

    fn summary(&self, html: &mut String, outcome: &str) {
        let Some(refusal) = self.refusal.as_ref().filter(|item| !item.message.is_empty()) else {
            return;
        };
        html.push_str(
            r#"<p class="profile-feedback profile-feedback--error form-refusal" role="alert""#,
        );
        if refusal.field.is_empty() {
            html.push_str(r#" tabindex="-1" autofocus>"#);
            escape(html, &refusal.message);
        } else {
            html.push('>');
            html.push_str(outcome);
            html.push_str(" Corrigez le champ signalé ci-dessous.");
        }
        html.push_str("</p>");
    }

    pub(in crate::web) fn status(&self) -> StatusCode {
        self.refusal
            .as_ref()
            .map_or(StatusCode::OK, |refusal| refusal.status)
    }
}
