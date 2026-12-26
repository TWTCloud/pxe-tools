// SPDX-License-Identifier: LGPL-3.0-only

//! What the setup screens of the React console read and write once the first account exists. The
//! checks and the drafts are those of the wizard pages.

use super::{checked_network, draft, options, pending, store, Network, NetworkForm, NETWORK_DRAFT};
use crate::{
    boot_networks, connect,
    web::{
        console_api::{error, method_not_allowed, not_found},
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

pub(in crate::web) enum Route {
    State,
    Network(HashMap<String, String>),
}

impl Route {
    pub(in crate::web) fn find(route: &str, data: Option<&Value>) -> Result<Self, Reply> {
        match (route, data) {
            ("setup", None) => Ok(Self::State),
            ("network", Some(data)) => Ok(Self::Network(network_fields(data))),
            ("setup" | "network", _) => Err(method_not_allowed()),
            _ => Err(not_found()),
        }
    }

    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        username: &str,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::State if !pending(db)? => Ok(closed()),
            Self::State => Ok(json_reply(StatusCode::OK, state(db, username)?)?),
            Self::Network(fields) => keep_network(path, fields),
        }
    }
}

fn closed() -> Reply {
    error(
        StatusCode::CONFLICT,
        "closed",
        "La configuration initiale est terminée.",
        None,
    )
}

fn state(db: &Connection, username: &str) -> Result<Value, ErrorBox> {
    let detected = boot_networks::detected();
    let fixed = boot_networks::detected_static();
    let interfaces: Vec<_> = detected
        .iter()
        .map(|link| {
            json!({
                "interface": link.interface,
                "address": link.address,
                "subnet": link.subnet,
                "fixed": fixed.contains(link),
            })
        })
        .collect();
    Ok(json!({
        "user": username,
        "interfaces": interfaces,
        "network": draft(db)?.map(|plan| choices(&plan, &detected)),
    }))
}

/// The saved answers, under the names a write uses.
fn choices(plan: &Network, detected: &[boot_networks::Network]) -> Value {
    if !plan.enabled() {
        return json!({ "role": plan.role });
    }
    let whole_network = detected.iter().any(|link| {
        link.interface == plan.interface
            && link.address == plan.address
            && link.subnet == plan.subnet
    });
    let mut networks = vec![format!("{}|{}", plan.interface, plan.address)];
    networks.extend(
        plan.additional
            .iter()
            .map(|link| format!("{}|{}", link.interface, link.address)),
    );
    json!({
        "role": plan.role,
        "networks": networks,
        "clients": if whole_network { "" } else { plan.subnet.as_str() },
        "announcements": plan.proxy_subnet.as_deref().unwrap_or_default(),
        "dhcp": plan.dhcp.as_ref().map(|config| json!({
            "first": config.first,
            "last": config.last,
            "gateway": config.gateway,
            "dns": config.dns.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "),
        })),
    })
}

/// The names of the wizard form, whose checks are kept as they are.
fn network_fields(data: &Value) -> HashMap<String, String> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut fields = HashMap::from([("role".to_owned(), text(&data["role"]))]);
    for (index, network) in data["networks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let name = format!("network_address_{index}");
        if super::network_address_field(&name) {
            fields.insert(name, text(network));
        }
    }
    let clients = text(&data["clients"]);
    if !clients.trim().is_empty() {
        fields.insert("custom_client_subnet".into(), "yes".into());
        fields.insert("pxe_subnet".into(), clients);
    }
    fields.insert("dhcp_proxy_cidr".into(), text(&data["announcements"]));
    for name in ["first", "last", "gateway", "dns"] {
        fields.insert(format!("dhcp_{name}"), text(&data["dhcp"][name]));
    }
    if data["dhcp"]["confirm"] == true {
        fields.insert("dhcp_confirm".into(), "yes".into());
    }
    fields
}

fn keep_network(path: &Path, fields: &HashMap<String, String>) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !pending(&tx)? {
        return Ok(closed());
    }
    let plan = match checked_network(&tx, fields, NetworkForm::Settings)? {
        Ok(plan) => plan,
        Err((_, (field, message))) => {
            let field = match field {
                "network-mode" => "role",
                "network-addresses" => "networks",
                "pxe_subnet" => "clients",
                "dhcp_proxy_cidr" => "announcements",
                other => other.strip_prefix("dhcp_").unwrap_or(other),
            };
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_network",
                message,
                Some(field),
            ));
        }
    };
    store(&tx, NETWORK_DRAFT, &serde_json::to_string(&plan)?)?;
    tx.commit()?;
    Ok(json_reply(
        StatusCode::OK,
        json!({ "next": options::ROUTE }),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{html, DatabaseFile};

    fn unfinished() -> DatabaseFile {
        DatabaseFile::new("INSERT INTO settings(key,value) VALUES('db_init_done','1');")
    }

    fn call(database: &DatabaseFile, route: &str, data: Option<Value>) -> (StatusCode, Value) {
        let route = Route::find(route, data.as_ref())
            .unwrap_or_else(|refusal| panic!("{}", refusal.status()));
        let reply = route
            .serve(&database.open(), &database.0, "atelier")
            .unwrap();
        (reply.status(), serde_json::from_str(&html(reply)).unwrap())
    }

    #[test]
    fn a_console_without_network_is_kept_for_the_next_steps() {
        let database = unfinished();
        let (status, state) = call(&database, "setup", None);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (&state["user"], &state["network"]),
            (&json!("atelier"), &Value::Null)
        );

        let kept = call(&database, "network", Some(json!({ "role": "console" })));
        assert_eq!(kept, (StatusCode::OK, json!({ "next": "/init/options" })));
        let (_, state) = call(&database, "setup", None);
        assert_eq!(state["network"], json!({ "role": "console" }));
        assert_eq!(crate::setting(&database.open(), "pxe_enabled").unwrap(), "");
    }

    #[test]
    fn a_refusal_names_the_field_and_keeps_nothing() {
        let database = unfinished();
        for (sent, field) in [
            (json!({}), "role"),
            (json!({ "role": "proxy" }), "networks"),
            (
                json!({ "role": "proxy", "networks": ["absente|192.0.2.10"] }),
                "networks",
            ),
            (
                json!({ "role": "external", "networks": [], "clients": "192.0.2.0/25" }),
                "clients",
            ),
            // The former settings form is not a way around the detected addresses.
            (
                json!({ "role": "external", "pxe_ip": "192.0.2.10", "pxe_interface": "eth0", "pxe_subnet": "192.0.2.0/24" }),
                "networks",
            ),
        ] {
            let (status, refusal) = call(&database, "network", Some(sent.clone()));
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{sent}");
            assert_eq!(refusal["field"], field, "{sent}");
        }
        assert!(draft(&database.open()).unwrap().is_none());
    }

    #[test]
    fn json_names_are_those_of_the_form() {
        let fields = network_fields(&json!({
            "role": "server",
            "networks": ["eth0|192.0.2.10"],
            "clients": " ",
            "dhcp": { "first": "192.0.2.100", "last": "192.0.2.200", "gateway": "", "dns": "192.0.2.1", "confirm": true },
        }));
        assert_eq!(fields["network_address_0"], "eth0|192.0.2.10");
        assert_eq!(fields["dhcp_first"], "192.0.2.100");
        assert_eq!(fields["dhcp_confirm"], "yes");
        assert!(!fields.contains_key("custom_client_subnet"));
        assert!(
            !network_fields(&json!({ "dhcp": { "confirm": "yes" } })).contains_key("dhcp_confirm")
        );
    }

    #[test]
    fn saved_answers_are_given_back_under_the_same_names() {
        let link = boot_networks::Network {
            interface: "eth0".into(),
            address: "192.0.2.10".parse().unwrap(),
            subnet: "192.0.2.0/24".into(),
        };
        let mut plan: Network = serde_json::from_value(json!({
            "role": "proxy", "interface": "eth0", "address": "192.0.2.10", "subnet": "192.0.2.0/24",
        }))
        .unwrap();
        let whole = choices(&plan, std::slice::from_ref(&link));
        assert_eq!(whole["networks"], json!(["eth0|192.0.2.10"]));
        assert_eq!(whole["clients"], "");
        plan.subnet = "192.0.2.0/25".into();
        assert_eq!(choices(&plan, &[link])["clients"], "192.0.2.0/25");
    }

    #[test]
    fn a_finished_setup_is_closed() {
        let database = DatabaseFile::new(
            "INSERT INTO settings(key,value) VALUES('db_init_done','1'),('wizard_completed','1');",
        );
        for (route, data) in [
            ("setup", None),
            ("network", Some(json!({ "role": "console" }))),
        ] {
            let (status, refusal) = call(&database, route, data);
            assert_eq!(
                (status, &refusal["error"]),
                (StatusCode::CONFLICT, &json!("closed"))
            );
        }
    }
}
