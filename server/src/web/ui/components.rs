// SPDX-License-Identifier: LGPL-3.0-only

use super::super::{activity, admin};
use std::fmt::Write;

pub(in crate::web) struct ActionLink<'a> {
    pub href: &'a str,
    pub label: &'a str,
}

impl ActionLink<'_> {
    fn render(&self, output: &mut String, class: &str) {
        write!(output, r#"<a class="{class}" href=""#).expect("write to String");
        admin::escape(output, self.href);
        output.push_str(r#"">"#);
        admin::escape(output, self.label);
        output.push_str("</a>");
    }
}

pub(in crate::web) struct PageHeader<'a> {
    pub title: &'a str,
    pub context: &'a str,
    pub action: Option<ActionLink<'a>>,
}

impl PageHeader<'_> {
    pub(super) fn render(&self, output: &mut String) {
        output.push_str(r#"<header class="component-page-header"><div><h1>"#);
        admin::escape(output, self.title);
        output.push_str("</h1><p>");
        admin::escape(output, self.context);
        output.push_str("</p></div>");
        if let Some(action) = &self.action {
            action.render(output, "button");
        }
        output.push_str("</header>");
    }
}

pub(in crate::web) enum StatusBadge<'a> {
    Lifecycle(&'a str),
    Operation(&'a str),
    // The pilot only has lifecycle and operation data. Reachability needs its own observation.
    #[allow(dead_code)]
    Reachability(Reachability),
}

#[allow(dead_code)]
pub(in crate::web) enum Reachability {
    Unknown,
    Reachable,
    Unreachable,
}

enum Tone {
    Neutral,
    Active,
    Success,
    Warning,
    Error,
}

impl Tone {
    fn legacy(status: &str) -> Self {
        match status {
            "success" | "downloaded" => Self::Success,
            "running" | "downloading" => Self::Active,
            "failed" | "error" => Self::Error,
            "warning" | "needs_confirmation" => Self::Warning,
            _ => Self::Neutral,
        }
    }

    fn class(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Active => "active",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

impl StatusBadge<'_> {
    pub(in crate::web) fn render(&self, output: &mut String) {
        let (family, tone, label) = match *self {
            Self::Lifecycle(state) => {
                let tone = match state {
                    "installed" | "provisioned" | "wiped" | "tested" => Tone::Success,
                    "inventorying" | "configured" | "installing" | "wiping" | "testing" => {
                        Tone::Active
                    }
                    "failed" => Tone::Error,
                    _ => Tone::Neutral,
                };
                ("lifecycle", tone, admin::device_status_label(state))
            }
            Self::Operation(state) => {
                let tone = match state {
                    "running" => Tone::Active,
                    "success" => Tone::Success,
                    "pending" | "needs_confirmation" | "aborted" => Tone::Warning,
                    "failed" => Tone::Error,
                    _ => Tone::Neutral,
                };
                ("operation", tone, activity::status_label(state))
            }
            Self::Reachability(ref state) => {
                let (tone, label) = match state {
                    Reachability::Unknown => (Tone::Neutral, "Joignabilité inconnue"),
                    Reachability::Reachable => (Tone::Success, "Joignable"),
                    Reachability::Unreachable => (Tone::Error, "Injoignable"),
                };
                ("reachability", tone, label)
            }
        };
        render_badge(output, tone, label, Some(family));
    }
}

pub(super) fn legacy_badge(output: &mut String, status: &str, label: &str) {
    render_badge(output, Tone::legacy(status), label, None);
}

fn render_badge(output: &mut String, tone: Tone, label: &str, family: Option<&str>) {
    write!(
        output,
        r#"<span class="status-badge status-badge--{}""#,
        tone.class(),
    )
    .expect("write to String");
    if let Some(family) = family {
        write!(output, r#" data-status-kind="{family}""#).expect("write to String");
    }
    output.push('>');
    admin::escape(output, label);
    output.push_str("</span>");
}

pub(in crate::web) struct Table<'a> {
    pub label: &'a str,
    pub columns: &'a [TableColumn<'a>],
}

pub(in crate::web) enum TableColumn<'a> {
    Text(&'a str),
    Selection { label: &'a str, select_all: &'a str },
}

impl Table<'_> {
    pub(in crate::web) fn open(&self, output: &mut String) {
        output.push_str(r#"<div class="component-table" role="region" aria-label=""#);
        admin::escape(output, self.label);
        output.push_str(r#"" tabindex="0"><table><thead><tr>"#);
        for column in self.columns {
            match column {
                TableColumn::Text(label) => {
                    output.push_str(r#"<th scope="col">"#);
                    admin::escape(output, label);
                }
                TableColumn::Selection { label, select_all } => {
                    output.push_str(r#"<th class="fleet-select" scope="col" aria-label=""#);
                    admin::escape(output, label);
                    output.push_str(r#""><label class="fleet-checkbox" hidden><input type="checkbox" data-fleet-all><span class="component-table-checkbox-label">"#);
                    admin::escape(output, select_all);
                    output.push_str("</span></label>");
                }
            }
            output.push_str("</th>");
        }
        output.push_str("</tr></thead><tbody>");
    }

    pub(in crate::web) fn close(&self, output: &mut String) {
        output.push_str("</tbody></table></div>");
    }
}

pub(in crate::web) struct CatalogTable<'a> {
    pub code: &'static str,
    pub title: &'a str,
    pub description_id: Option<&'static str>,
    pub series: &'a [CatalogSeries],
    pub can_edit: bool,
}

pub(in crate::web) struct CatalogSeries {
    pub name: Option<String>,
    pub badge: Option<(&'static str, &'static str)>,
    pub versions: Vec<CatalogVersion>,
}

pub(in crate::web) struct CatalogVersion {
    pub version: String,
    pub latest: bool,
    pub archived: bool,
    pub cells: [Option<CatalogCell>; 2],
}

pub(in crate::web) struct CatalogCell {
    pub value: String,
    pub state: CatalogState,
    pub detail: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub(in crate::web) enum CatalogState {
    Available,
    Pending,
    Downloading,
    Preparing,
    Downloaded,
    OtherLanguages,
    Deleting,
    Failed,
    Unsupported,
}

impl CatalogState {
    fn attribute(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Pending => "pending",
            Self::Downloading => "downloading",
            Self::Preparing => "preparing",
            Self::Downloaded => "downloaded",
            Self::OtherLanguages => "downloaded-other-languages",
            Self::Deleting => "deleting",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
        }
    }

    fn selectable(self) -> bool {
        matches!(self, Self::Available | Self::Failed | Self::OtherLanguages)
    }
}

impl CatalogTable<'_> {
    pub(in crate::web) fn render(&self, output: &mut String) -> bool {
        let code = self.code;
        write!(
            output,
            r#"<div class="table-region catalog-table" role="region" aria-labelledby="catalog-heading-{code}" tabindex="0"><table class="catalog-versions" data-catalog-versions="{code}" aria-labelledby="catalog-heading-{code}""#
        )
        .expect("write to String");
        if let Some(id) = self.description_id {
            write!(output, r#" aria-describedby="{id}""#).expect("write to String");
        }
        output.push_str(
            r#">
<thead><tr><th scope="col">Version</th><th scope="col">Intel / AMD<br><small>amd64</small></th>
<th scope="col">ARM<br><small>arm64</small></th></tr></thead>"#,
        );

        if self.series.is_empty() {
            output.push_str(r#"<tbody><tr><td colspan="3"><span class="record-meta">Aucune version disponible</span></td></tr></tbody>"#);
        }
        let mut selectable = false;
        for series in self.series {
            output.push_str("<tbody>");
            if let Some(name) = &series.name {
                output.push_str(r#"<tr class="catalog-series"><th scope="rowgroup" colspan="3">"#);
                admin::escape(output, self.title);
                output.push(' ');
                admin::escape(output, name);
                if let Some((tone, label)) = series.badge {
                    legacy_badge(output, tone, label);
                }
                output.push_str("</th></tr>");
            }
            for row in &series.versions {
                output.push_str(r#"<tr><th scope="row" class="catalog-version">"#);
                admin::escape(output, &row.version);
                if row.archived {
                    output.push_str(" <small>Archive</small>");
                }
                if row.latest {
                    legacy_badge(output, "running", "Dernière version");
                }
                output.push_str("</th>");
                for (cell, arch) in row.cells.iter().zip(["amd64", "arm64"]) {
                    let Some(cell) = cell else {
                        output
                            .push_str(r#"<td><span class="record-meta">Non proposée</span></td>"#);
                        continue;
                    };
                    let architecture = architecture(arch);
                    let name = format!("{} {} · {architecture}", self.title, row.version);
                    selectable |= cell.render(output, self.can_edit, &name);
                }
                output.push_str("</tr>");
            }
            output.push_str("</tbody>");
        }
        output.push_str("</table></div>");
        selectable
    }
}

pub(in crate::web) fn architecture(arch: &str) -> &str {
    match arch {
        "amd64" => "Intel / AMD 64 bits",
        "arm64" => "ARM 64 bits",
        _ => arch,
    }
}

impl CatalogCell {
    fn render(&self, output: &mut String, can_edit: bool, name: &str) -> bool {
        use CatalogState::*;

        output.push_str(r#"<td data-catalog-entry=""#);
        admin::escape(output, &self.value);
        write!(
            output,
            r#"" data-catalog-state="{}">"#,
            self.state.attribute()
        )
        .expect("write to String");
        if let Some(detail) = self.detail {
            output.push_str(r#"<span class="record-meta">"#);
            admin::escape(output, detail);
            output.push_str("</span>");
        }
        let selectable = can_edit && self.state.selectable();
        match self.state {
            Available if !selectable => output.push_str("Disponible"),
            Available => {}
            Pending => legacy_badge(output, "pending", "En attente"),
            Downloading => legacy_badge(output, "running", "Téléchargement en cours"),
            Preparing => legacy_badge(output, "running", "Préparation en cours"),
            Downloaded => legacy_badge(output, "downloaded", "Téléchargée"),
            OtherLanguages => {
                legacy_badge(output, "downloaded", "Téléchargée");
                output.push_str(r#"<span class="record-meta">Autres langues</span>"#);
            }
            Deleting => legacy_badge(output, "running", "Suppression en cours"),
            Failed => legacy_badge(output, "failed", "Échec"),
            Unsupported => output
                .push_str(r#"<span class="record-meta">Préparation non prise en charge</span>"#),
        }
        if selectable {
            output.push_str(r#"<label class="catalog-choice"><input type="checkbox" form="catalog-selection" name="image" value=""#);
            admin::escape(output, &self.value);
            output.push_str(r#"" aria-label=""#);
            admin::escape(output, name);
            if let Some(detail) = self.detail {
                output.push_str(" · ");
                admin::escape(output, detail);
            }
            output.push_str(r#""></label>"#);
        }
        output.push_str("</td>");
        selectable
    }
}

pub(in crate::web) struct Identifier<'a>(pub &'a str);

impl Identifier<'_> {
    pub(in crate::web) fn render(&self, output: &mut String) {
        output.push_str(r#"<code class="component-identifier">"#);
        admin::escape(output, self.0);
        output.push_str("</code>");
    }
}

pub(in crate::web) struct EmptyState<'a> {
    pub title: &'a str,
    pub cause: &'a str,
    pub action: Option<EmptyAction<'a>>,
}

pub(in crate::web) enum EmptyAction<'a> {
    Link(ActionLink<'a>),
    Guidance(&'a str),
}

impl EmptyState<'_> {
    pub(in crate::web) fn render(&self, output: &mut String) {
        output.push_str(r#"<div class="component-empty"><h2>"#);
        admin::escape(output, self.title);
        output.push_str("</h2><p>");
        admin::escape(output, self.cause);
        output.push_str("</p>");
        match &self.action {
            Some(EmptyAction::Link(link)) => link.render(output, "button button--quiet"),
            Some(EmptyAction::Guidance(text)) => {
                output.push_str("<p>");
                admin::escape(output, text);
                output.push_str("</p>");
            }
            None => (),
        }
        output.push_str("</div>");
    }
}

pub(in crate::web) struct Date<'a> {
    pub value: Option<&'a str>,
    pub missing_label: &'a str,
    pub mode: DateMode,
}

pub(in crate::web) enum DateMode {
    Local,
    // Intended for technical logs as their renderers migrate.
    #[allow(dead_code)]
    Utc,
}

impl Date<'_> {
    pub(in crate::web) fn render(&self, output: &mut String) {
        let Some(value) = self.value.filter(|value| !value.trim().is_empty()) else {
            admin::escape(output, self.missing_label);
            return;
        };
        let Some((date, time)) = utc_parts(value) else {
            // Legacy values are readable without asserting a time zone or inventing an instant.
            admin::escape(output, value);
            return;
        };
        let local = match self.mode {
            DateMode::Local => " data-local-time",
            DateMode::Utc => "",
        };
        // utc_parts has checked every character used in the datetime and fallback.
        write!(
            output,
            r#"<time class="component-date" datetime="{date}T{time}Z"{local}>{date} {time} UTC</time>"#,
        )
        .expect("write to String");
    }
}

fn three_numbers(value: &str, separator: char, first_width: usize) -> Option<[u16; 3]> {
    let mut fields = value.split(separator);
    let mut numbers = [0; 3];
    for (number, width) in numbers.iter_mut().zip([first_width, 2, 2]) {
        let field = fields.next()?;
        if field.len() != width || !field.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *number = field.parse().ok()?;
    }
    fields.next().is_none().then_some(numbers)
}

fn utc_parts(value: &str) -> Option<(&str, &str)> {
    // CURRENT_TIMESTAMP in SQLite yields a space separator and is already UTC.
    let (date, time) = value.split_once(' ').or_else(|| {
        value
            .strip_suffix('Z')
            .or_else(|| value.strip_suffix("+00:00"))?
            .split_once('T')
    })?;
    let [year, month, day] = three_numbers(date, '-', 4)?;
    let [hour, minute, second] = three_numbers(time, ':', 2)?;
    let last_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return None,
    };
    (year > 0 && (1..=last_day).contains(&day) && hour < 24 && minute < 60 && second < 60)
        .then_some((date, time))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_header_has_one_escaped_title_and_at_most_one_action() {
        let mut html = String::new();
        PageHeader {
            title: "Inventaire <PXE>",
            context: "Inventaire & suivi",
            action: Some(ActionLink {
                href: "/admin/inventaire?q=\"<&'",
                label: "Ajouter <ici>",
            }),
        }
        .render(&mut html);
        assert_eq!(html.matches("<h1>").count(), 1);
        assert!(html.contains("<h1>Inventaire &lt;PXE&gt;</h1>"));
        assert!(html.contains("<p>Inventaire &amp; suivi</p>"));
        assert_eq!(html.matches(r#"<a class="button""#).count(), 1);
        assert!(html.contains(
            r#"href="/admin/inventaire?q=&quot;&lt;&amp;&#39;">Ajouter &lt;ici&gt;</a>"#
        ));

        html.clear();
        PageHeader {
            title: "Inventaire",
            context: "Parc",
            action: None,
        }
        .render(&mut html);
        assert!(html.contains("<h1>Inventaire</h1>"));
        assert!(!html.contains("<a "));
    }

    #[test]
    fn lifecycle_keeps_all_catalogue_labels_and_tones() {
        let expected = [
            ("unknown", "neutral"),
            ("inventorying", "active"),
            ("discovered", "neutral"),
            ("configured", "active"),
            ("installing", "active"),
            ("installed", "success"),
            ("provisioned", "success"),
            ("failed", "error"),
            ("wiping", "active"),
            ("wiped", "success"),
            ("testing", "active"),
            ("tested", "success"),
        ];
        assert_eq!(expected.len(), admin::DEVICE_STATES.len());
        for &(state, label) in admin::DEVICE_STATES {
            let (_, tone) = expected.iter().find(|&&(key, _)| key == state).unwrap();
            let mut html = String::new();
            StatusBadge::Lifecycle(state).render(&mut html);
            assert!(html.contains(&format!("status-badge--{tone}")));
            assert!(html.contains(&format!(r#" data-status-kind="lifecycle">{label}</span>"#)));
        }
    }

    #[test]
    fn operation_reachability_and_unknown_input_are_distinct() {
        let mut html = String::new();
        StatusBadge::Operation("running").render(&mut html);
        StatusBadge::Operation("pending").render(&mut html);
        StatusBadge::Reachability(Reachability::Unknown).render(&mut html);
        StatusBadge::Reachability(Reachability::Reachable).render(&mut html);
        StatusBadge::Reachability(Reachability::Unreachable).render(&mut html);
        StatusBadge::Lifecycle("<non reconnu>").render(&mut html);
        assert!(
            html.contains(r#"status-badge--active" data-status-kind="operation">En cours</span>"#)
        );
        assert!(html
            .contains(r#"status-badge--warning" data-status-kind="operation">En attente</span>"#));
        assert!(html.contains(r#"data-status-kind="reachability">Joignabilité inconnue</span>"#));
        assert!(html.contains(
            r#"status-badge--success" data-status-kind="reachability">Joignable</span>"#
        ));
        assert!(html.contains(
            r#"status-badge--error" data-status-kind="reachability">Injoignable</span>"#
        ));
        assert!(html.ends_with("&lt;non reconnu&gt;</span>"));
    }

    #[test]
    fn table_headings_and_identifiers_are_escaped_in_their_contexts() {
        let mut html = String::new();
        let table = Table {
            label: "Appareils \"PXE\"",
            columns: &[
                TableColumn::Selection {
                    label: "Choix <local>",
                    select_all: "Tous & toutes",
                },
                TableColumn::Text("Identité <PXE>"),
            ],
        };
        table.open(&mut html);
        html.push_str("<tr><td>");
        Identifier("a&'b").render(&mut html);
        html.push_str("</td></tr>");
        table.close(&mut html);
        assert!(html.contains(
            r#"role="region" aria-label="Appareils &quot;PXE&quot;" tabindex="0"><table>"#
        ));
        assert!(html.contains(r#"scope="col" aria-label="Choix &lt;local&gt;""#));
        assert!(html.contains(">Tous &amp; toutes</span>"));
        assert!(html.contains(r#"<th scope="col">Identité &lt;PXE&gt;</th>"#));
        assert!(html.contains(r#"<code class="component-identifier">a&amp;&#39;b</code>"#));
        assert!(html.ends_with("</tbody></table></div>"));
    }

    #[test]
    fn empty_state_escapes_reason_and_action() {
        let mut html = String::new();
        EmptyState {
            title: "Aucun <appareil>",
            cause: "Réseau & PXE",
            action: Some(EmptyAction::Guidance("Essayer à nouveau <ici>")),
        }
        .render(&mut html);
        assert!(html.contains("<h2>Aucun &lt;appareil&gt;</h2>"));
        assert!(html.contains("<p>Réseau &amp; PXE</p>"));
        assert!(html.contains("<p>Essayer à nouveau &lt;ici&gt;</p>"));
    }

    #[test]
    fn date_keeps_the_utc_instant_in_both_display_modes() {
        let mut html = String::new();
        Date {
            value: Some("2028-02-29 03:04:05"),
            missing_label: "Jamais observé",
            mode: DateMode::Local,
        }
        .render(&mut html);
        assert_eq!(
            html,
            r#"<time class="component-date" datetime="2028-02-29T03:04:05Z" data-local-time>2028-02-29 03:04:05 UTC</time>"#,
        );
        html.clear();
        Date {
            value: Some("2028-02-29T03:04:05+00:00"),
            missing_label: "Jamais observé",
            mode: DateMode::Utc,
        }
        .render(&mut html);
        assert_eq!(
            html,
            r#"<time class="component-date" datetime="2028-02-29T03:04:05Z">2028-02-29 03:04:05 UTC</time>"#,
        );
    }

    #[test]
    fn invalid_or_missing_dates_have_no_datetime_attribute() {
        assert!(utc_parts("2026-02-29T00:00:00Z").is_none());
        assert!(utc_parts("2026-12-19 24:00:00").is_none());
        assert!(utc_parts("2026-12-19T10:00:00+01:00").is_none());
        for (value, expected) in [
            (Some("<legacy>"), "&lt;legacy&gt;"),
            (None, "Non &amp; jamais"),
        ] {
            let mut html = String::new();
            Date {
                value,
                missing_label: "Non & jamais",
                mode: DateMode::Local,
            }
            .render(&mut html);
            assert_eq!(html, expected);
        }
    }
}
