// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    access::{Account, Permission},
    admin::{escape, DEVICE_STATES},
    bytes,
    ui::{
        components::{
            ActionLink, Date, DateMode, EmptyAction, EmptyState, Identifier, PageHeader,
            StatusBadge, Table, TableColumn,
        },
        page_with_header, ConsoleSection,
    },
    ErrorBox, Reply,
};
use hyper::Response;
use rusqlite::{params, Connection, Row};
use std::fmt::Write;

const ROUTE: &str = "/admin/inventaire";
pub(super) const FRAGMENT: &str = "/admin/inventaire/list-fragment";
const GROUPS: &[(&str, &str)] = &[
    ("all", "Total"),
    ("attention", "À traiter"),
    ("running", "En cours"),
    ("failed", "Échecs"),
];
const ORDERS: &[(&str, &str, &str)] = &[
    (
        "name",
        "Nom d’hôte",
        "displayed.name COLLATE NOCASE,displayed.id",
    ),
    (
        "recent",
        "Dernière modification",
        "displayed.updated_at DESC,displayed.id DESC",
    ),
    (
        "status",
        "État",
        "displayed.status,displayed.name COLLATE NOCASE,displayed.id",
    ),
];
const SIZES: &[i64] = &[25, 50, 100];

const FLEET: &str = "WITH observed AS (
    SELECT id,COALESCE(NULLIF(hostname,''),mac) AS name, mac,status,last_seen_at,updated_at,
           CASE WHEN json_valid(inventory_json) THEN inventory_json ELSE '{}' END AS inventory
    FROM machines
  ), fleet AS (
    SELECT id,name,mac,status,last_seen_at,updated_at,
           COALESCE(CAST(json_extract(inventory,'$.discovery_ip') AS TEXT),'') AS ip,
           trim(COALESCE(json_extract(inventory,'$.inventory.vendor'),'') || ' ' ||
                COALESCE(json_extract(inventory,'$.inventory.product'),'')) AS model,
           status IN ('unknown','discovered','configured','failed') AS attention,
           (status IN ('inventorying','installing','wiping','testing') OR
            EXISTS(SELECT 1 FROM actions WHERE machine_id=observed.id AND status IN ('pending','running'))) AS running
    FROM observed
  )";
const FILTER: &str = "(?1='' OR status=?1)
    AND (?2='all' OR (?2='attention' AND attention) OR (?2='running' AND running)
         OR (?2='failed' AND status='failed'))
    AND (?3='%%' OR name LIKE ?3 ESCAPE '!' OR mac LIKE ?3 ESCAPE '!'
         OR ip LIKE ?3 ESCAPE '!' OR model LIKE ?3 ESCAPE '!')";

struct Filter {
    search: String,
    status: &'static str,
    group: &'static str,
    order: &'static (&'static str, &'static str, &'static str),
    size: i64,
}

impl Filter {
    fn parse(query: &str) -> Self {
        let mut result = Self {
            search: String::new(),
            status: "",
            group: "all",
            order: &ORDERS[0],
            size: 25,
        };
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "q" => result.search = value.trim().chars().take(120).collect(),
                "status" => {
                    result.status = DEVICE_STATES
                        .iter()
                        .find(|(key, _)| *key == value)
                        .map_or("", |(key, _)| key)
                }
                "group" => {
                    result.group = GROUPS
                        .iter()
                        .find(|(key, _)| *key == value)
                        .map_or("all", |(key, _)| key)
                }
                "sort" => {
                    result.order = ORDERS
                        .iter()
                        .find(|(key, _, _)| *key == value)
                        .unwrap_or(&ORDERS[0])
                }
                "per_page" => {
                    result.size = value
                        .parse::<i64>()
                        .ok()
                        .filter(|size| SIZES.contains(size))
                        .unwrap_or(25)
                }
                _ => (),
            }
        }
        result
    }

    fn url(&self, route: &str, group: &str, number: i64) -> String {
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("q", &self.search)
            .append_pair("status", self.status)
            .append_pair("group", group)
            .append_pair("sort", self.order.0)
            .append_pair("per_page", &self.size.to_string())
            .append_pair("page", &number.to_string())
            .finish();
        format!("{route}?{query}")
    }
}

// À employer avec `LIKE … ESCAPE '!'`.
pub(super) fn like_pattern(search: &str) -> String {
    format!(
        "%{}%",
        search
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_")
    )
}

pub(super) fn render(
    db: &Connection,
    account: &Account,
    number: u32,
    query: &str,
    fragment: bool,
) -> Result<Reply, ErrorBox> {
    let filter = Filter::parse(query);
    let pattern = like_pattern(&filter.search);
    // Read counts and rows from the same SQLite snapshot while another worker changes the fleet.
    let read = db.unchecked_transaction()?;
    let counts: [i64; 4] = read.query_row(
        &format!("{FLEET} SELECT COUNT(*),COUNT(*) FILTER(WHERE attention),COUNT(*) FILTER(WHERE running),
                 COUNT(*) FILTER(WHERE status='failed') FROM fleet"), [],
        |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
    )?;
    let filtered: i64 = read.query_row(
        &format!("{FLEET} SELECT COUNT(*) FROM fleet WHERE {FILTER}"),
        params![filter.status, filter.group, pattern],
        |row| row.get(0),
    )?;
    let pages = ((filtered + filter.size - 1) / filter.size).max(1);
    let requested = i64::from(number);
    let number = requested.min(pages);
    let mut list = String::from(r#"<section aria-label="Parc inventorié" data-live-fragment=""#);
    // Keep the requested page in the refresh URL even if the current result count clamps it.
    escape(&mut list, &filter.url(FRAGMENT, filter.group, requested));
    list.push_str(r#""><nav class="fleet-summary" aria-label="Synthèse de l’inventaire">"#);
    for ((key, label), count) in GROUPS.iter().zip(counts) {
        list.push_str(r#"<a class="panel" href=""#);
        escape(&mut list, &filter.url(ROUTE, key, 1));
        if *key == filter.group {
            list.push_str(r#"" aria-current="true">"#);
        } else {
            list.push_str(r#"">"#);
        }
        write!(list, "<span>{label}</span><strong>{count}</strong></a>")?;
    }
    list.push_str("</nav>");
    render_rows(
        &read,
        account,
        &filter,
        &pattern,
        number,
        (filtered, counts[0]),
        &mut list,
    )?;
    list.push_str(r#"<nav class="fleet-pagination" aria-label="Pagination">"#);
    if number > 1 {
        page_link(&mut list, &filter, number - 1, "prev", "Précédente");
    }
    write!(list, "<span>Page {number} sur {pages}</span>")?;
    if number < pages {
        page_link(&mut list, &filter, number + 1, "next", "Suivante");
    }
    list.push_str("</nav></section>");
    read.commit()?;
    if fragment {
        return Ok(Response::builder()
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(bytes(list))?);
    }
    let mut html = String::new();
    if account.admin && crate::setting(db, "wizard_completed")? != "1" {
        html.push_str(r#"<p><a href="/init/network">Poursuivre la configuration initiale</a></p>"#);
    }
    filters(&mut html, &filter)?;
    html.push_str(&list);
    let header = PageHeader {
        title: "Inventaire",
        context: "Consultez l’état et le dernier relevé de chaque appareil.",
        action: account
            .allows(Permission::DevicesEdit)
            .then_some(ActionLink {
                href: "/admin/inventaire/new",
                label: "Ajouter un appareil",
            }),
    };
    Ok(page_with_header(ConsoleSection::Devices, header, &html))
}

fn filters(html: &mut String, filter: &Filter) -> std::fmt::Result {
    html.push_str(r#"<form class="panel filter-form inventory-filters fleet-filters" method="get" action="/admin/inventaire" aria-label="Filtrer l’inventaire">
<div class="field"><label for="inventory-search">Recherche</label><input id="inventory-search" name="q" type="search" maxlength="120" placeholder="Nom d’hôte, adresse IP ou MAC" value=""#);
    escape(html, &filter.search);
    html.push_str(r#""></div><div class="field"><label for="inventory-filter">État</label><select id="inventory-filter" name="status"><option value="">Tous les états</option>"#);
    for &(key, label) in DEVICE_STATES {
        option(html, key, label, key == filter.status)?;
    }
    html.push_str(r#"</select></div><div class="field"><label for="fleet-sort">Trier par</label><select id="fleet-sort" name="sort">"#);
    for &(key, label, _) in ORDERS {
        option(html, key, label, key == filter.order.0)?;
    }
    html.push_str(r#"</select></div><div class="field"><label for="fleet-size">Par page</label><select id="fleet-size" name="per_page">"#);
    for &size in SIZES {
        let label = size.to_string();
        option(html, &label, &label, size == filter.size)?;
    }
    write!(
        html,
        r#"</select></div><input type="hidden" name="group" value="{}"><div class="form-actions"><button>Filtrer</button><a class="button button--quiet" href="{ROUTE}">Effacer les filtres</a></div></form>"#,
        filter.group
    )
}

fn option(html: &mut String, value: &str, label: &str, selected: bool) -> std::fmt::Result {
    write!(
        html,
        r#"<option value="{value}"{}>{label}</option>"#,
        if selected { " selected" } else { "" }
    )
}

fn page_link(html: &mut String, filter: &Filter, number: i64, rel: &str, label: &str) {
    html.push_str("<a href=\"");
    escape(html, &filter.url(ROUTE, filter.group, number));
    write!(html, r#"" rel="{rel}">{label}</a>"#).expect("write to String");
}

fn render_rows(
    db: &Connection,
    account: &Account,
    filter: &Filter,
    pattern: &str,
    page: i64,
    (filtered, total): (i64, i64),
    html: &mut String,
) -> Result<(), ErrorBox> {
    let deploy = account.allows(Permission::Deploy);
    let delete = account.allows(Permission::DevicesDelete);
    let selectable = (deploy || delete) && filtered > 0;
    if selectable {
        let target = if deploy { "bulk" } else { "bulk-delete" };
        write!(
            html,
            r#"<form method="get" action="{ROUTE}/{target}" data-fleet-selection>"#
        )?;
    }
    let result_label = if filtered == 1 {
        "résultat"
    } else {
        "résultats"
    };
    write!(
        html,
        r#"<div class="fleet-toolbar"><p class="fleet-counts"><span class="record-meta">{filtered} {result_label} sur {total}</span>"#
    )?;
    if selectable {
        html.push_str(
            r#"<span class="fleet-selection-count" role="status" data-fleet-count></span>"#,
        );
    }
    html.push_str("</p>");
    if selectable {
        html.push_str(
            r#"<div class="fleet-actions" role="group" aria-label="Actions sur la sélection">"#,
        );
        if deploy {
            write!(
                html,
                r#"<button class="button--quiet" formaction="{ROUTE}/bulk">Déployer</button>"#
            )?;
        }
        if delete {
            write!(
                html,
                r#"<button class="button--quiet" formaction="{ROUTE}/bulk-delete">Supprimer</button>"#
            )?;
        }
        html.push_str("</div>");
    }
    html.push_str("</div>");
    if filtered == 0 {
        empty_state(filter).render(html);
        return Ok(());
    }
    let columns = [
        TableColumn::Selection {
            label: "Sélection",
            select_all: "Sélectionner cette page",
        },
        TableColumn::Text("Identité"),
        TableColumn::Text("IP observée"),
        TableColumn::Text("État et opération"),
        TableColumn::Text("Dernière observation"),
    ];
    let table = Table {
        label: "Inventaire des appareils",
        columns: if selectable { &columns } else { &columns[1..] },
    };
    table.open(html);
    let order = filter.order.2;
    let mut query = db.prepare(&format!("{FLEET}, selection AS (SELECT * FROM fleet AS displayed WHERE {FILTER}
         ORDER BY {order} LIMIT ?4 OFFSET ?5)
         SELECT displayed.id, name, mac, displayed.status, ip, model, last_seen_at, a.id, a.type, a.status
         FROM selection AS displayed LEFT JOIN actions a ON a.id=(SELECT MAX(id) FROM actions WHERE machine_id=displayed.id)
         ORDER BY {order}"))?;
    let mut rows = query.query(params![
        filter.status,
        filter.group,
        pattern,
        filter.size,
        (page - 1) * filter.size
    ])?;
    let show_activity = account.allows(Permission::ActivityRead);
    while let Some(row) = rows.next()? {
        render_row(html, row, selectable, show_activity)?;
    }
    table.close(html);
    if selectable {
        html.push_str("</form>");
    }
    Ok(())
}

fn empty_state(filter: &Filter) -> EmptyState<'static> {
    if filter.search.is_empty() && filter.status.is_empty() && filter.group == "all" {
        return EmptyState {
            title: "Aucun appareil dans l’inventaire",
            cause: "Les appareils détectés par PXE apparaîtront ici.",
            action: Some(EmptyAction::Guidance(
                "Démarrez un appareil par le réseau pour lancer la découverte.",
            )),
        };
    }
    EmptyState {
        title: "Aucun appareil ne correspond aux filtres",
        cause: "Ajustez la recherche ou l’état sélectionné pour élargir les résultats.",
        action: Some(EmptyAction::Link(ActionLink {
            href: ROUTE,
            label: "Voir tout l’inventaire",
        })),
    }
}

fn render_row(
    html: &mut String,
    row: &Row<'_>,
    selectable: bool,
    show_activity: bool,
) -> Result<(), ErrorBox> {
    let id: i64 = row.get(0)?;
    let name: String = row.get(1)?;
    let mac: String = row.get(2)?;
    html.push_str(r#"<tr class="inventory-row">"#);
    if selectable {
        write!(
            html,
            r#"<td class="fleet-select"><label class="fleet-checkbox"><input type="checkbox" name="machine_ids[]" value="{id}" aria-label="Sélectionner "#
        )?;
        escape(html, &name);
        html.push_str(r#""></label></td>"#);
    }
    write!(
        html,
        r#"<th class="inventory-host" scope="row"><a class="component-identifier" href="{ROUTE}/{id}">"#
    )?;
    escape(html, &name);
    html.push_str("</a>");
    if name != mac {
        html.push_str(r#"<span class="record-meta">"#);
        Identifier(&mac).render(html);
        html.push_str("</span>");
    }
    let model: String = row.get(5)?;
    if !model.is_empty() {
        html.push_str(r#"<span class="record-meta">"#);
        escape(html, &model);
        html.push_str("</span>");
    }
    html.push_str(r#"</th><td class="fleet-ip">"#);
    let ip: String = row.get(4)?;
    Identifier(if ip.is_empty() { "—" } else { &ip }).render(html);
    html.push_str(r#"</td><td class="inventory-state">"#);
    StatusBadge::Lifecycle(&row.get::<_, String>(3)?).render(html);
    if let Some(action) = row.get::<_, Option<i64>>(7)?.filter(|_| show_activity) {
        let kind: String = row.get(8)?;
        let label = match kind.as_str() {
            "install" | "install_only" | "reinstall" => "Installation",
            "wipe" | "wipe_only" => "Effacement",
            "disktest" => "Test disque",
            "discovery" => "Inventaire",
            _ => "Opération",
        };
        write!(
            html,
            r#"<small class="record-meta fleet-operation"><a href="/tasks/{action}">{label}</a>"#
        )?;
        StatusBadge::Operation(&row.get::<_, String>(9)?).render(html);
        html.push_str("</small>");
    }
    html.push_str(r#"</td><td class="fleet-observed">"#);
    let observation: Option<String> = row.get(6)?;
    Date {
        value: observation.as_deref(),
        missing_label: "Jamais observé",
        mode: DateMode::Local,
    }
    .render(html);
    html.push_str("</td></tr>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_row_escapes_legacy_data_and_keeps_activity_and_selection_gated() {
        let db = Connection::open_in_memory().unwrap();
        let mut query = db
            .prepare("SELECT 4, ?1, '02:00:00:00:00:01', 'discovered', '192.0.2.21', ?2, ?3, 9, 'disktest', 'running'")
            .unwrap();
        let mut rows = query
            .query(params![
                "Poste <test> \"A\"",
                "Modèle <fictif>",
                "Date <ancienne>"
            ])
            .unwrap();
        let row = rows.next().unwrap().unwrap();

        let mut html = String::new();
        render_row(&mut html, row, true, true).unwrap();
        assert!(html.contains(r#"name="machine_ids[]" value="4" aria-label="Sélectionner Poste &lt;test&gt; &quot;A&quot;""#));
        assert!(html.contains(r#"href="/admin/inventaire/4">Poste &lt;test&gt; &quot;A&quot;"#));
        assert!(html.contains(r#"href="/tasks/9">Test disque"#));
        assert!(html.contains("Modèle &lt;fictif&gt;"));
        assert!(html.contains("Date &lt;ancienne&gt;"));
        assert!(!html.contains("<time"));

        html.clear();
        render_row(&mut html, row, false, false).unwrap();
        assert!(!html.contains("machine_ids[]"));
        assert!(!html.contains("/tasks/9"));
        assert!(html.contains("Détecté"));
    }

    #[test]
    fn unnamed_device_shows_its_mac_once_as_the_identity_link() {
        let db = Connection::open_in_memory().unwrap();
        let mut query = db
            .prepare("SELECT 4, ?1, ?1, 'discovered', '', '', NULL, NULL, NULL, NULL")
            .unwrap();
        let mac = "02:00:00:00:00:01";
        let mut rows = query.query(params![mac]).unwrap();
        let mut html = String::new();

        render_row(&mut html, rows.next().unwrap().unwrap(), false, false).unwrap();

        assert!(html.contains(&format!(r#"href="/admin/inventaire/4">{mac}</a>"#)));
        assert_eq!(html.matches(mac).count(), 1);
    }
}
