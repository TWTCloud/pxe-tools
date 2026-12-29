// SPDX-License-Identifier: AGPL-3.0-only

//! What the setup screens of the React console read and write once the first account exists. The
//! checks and the drafts are those of the wizard pages.

use super::{
    apply, checked_network, draft, git_probe, options, pending, store, Network, NetworkForm,
    NETWORK_DRAFT, OPTIONS_DRAFT,
};
use crate::{
    boot_networks, connect, iso_storage,
    web::{
        ansible_settings::{self, Activation},
        console,
        console_api::{error, method_not_allowed, not_found},
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

const SUMMARY: &str = "/init/done";

pub(in crate::web) enum Route {
    State,
    Network(HashMap<String, String>),
    Options(Value),
    Git(Option<Value>),
    Complete(String),
}

impl Route {
    pub(in crate::web) fn find(route: &str, data: Option<&Value>) -> Result<Self, Reply> {
        match (route, data) {
            ("setup", None) => Ok(Self::State),
            ("network", Some(data)) => Ok(Self::Network(network_fields(data))),
            ("options", Some(data)) => Ok(Self::Options(data.clone())),
            ("git", data) => Ok(Self::Git(data.cloned())),
            ("complete", Some(data)) => Ok(Self::Complete(
                data["revision"].as_str().unwrap_or_default().to_owned(),
            )),
            ("setup" | "network" | "options" | "complete", _) => Err(method_not_allowed()),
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
            Self::Options(data) => keep_options(path, username, data),
            Self::Git(None) => Ok(json_reply(StatusCode::OK, current_probe(db)?)?),
            Self::Git(Some(data)) => probe_repository(path, data),
            Self::Complete(revision) => complete(path, revision),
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
    let network = draft(db)?;
    let options = options::Options::current(db)?;
    Ok(json!({
        "user": username,
        "interfaces": interfaces,
        "network": network.as_ref().map(|plan| choices(plan, &detected)),
        "options": {
            "directory": options.directory,
            "inbox": iso_storage::inbox(&options.directory),
            "git": options.git.then(|| json!({
                "repository": options.repository,
                "branch": options.branch,
                "profile": options.profile,
            })),
            "ansible": options.ansible,
            "ansible_available": ansible_settings::module_available(db)?,
        },
        "alpine_ready": crate::alpine::all_ready(),
        "revision": network.map(|plan| revision(&plan, &options)).transpose()?,
    }))
}

/// What the summary showed: applying anything else needs another look.
fn revision(plan: &Network, options: &options::Options) -> Result<String, ErrorBox> {
    Ok(serde_json::to_string(&(plan, options))?)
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
    Ok(json_reply(StatusCode::OK, json!({ "next": SUMMARY }))?)
}

fn keep_options(path: &Path, username: &str, data: &Value) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !pending(&tx)? {
        return Ok(closed());
    }
    let mut options = options::Options::current(&tx)?;
    if let Some(directory) = data["directory"].as_str() {
        options.directory = directory.to_owned();
    }
    if let Some(ansible) = data["ansible"].as_bool() {
        options.ansible = ansible;
    }
    match &data["git"] {
        Value::Null if data.get("git").is_some() => {
            options.git = false;
            options.repository.clear();
            options.branch.clear();
            options.profile.clear();
        }
        Value::Object(git) => {
            let Some(probe) = git_probe::fresh(&tx)? else {
                return Ok(unverified());
            };
            options.git = true;
            options.repository = probe.repository;
            options.branch.clear();
            options.profile = text(git.get("profile"));
            let whole = git.get("whole") == Some(&Value::Bool(true));
            let id = text(git.get("probe"));
            if !git_probe::resolve(&tx, &mut options, &id, &probe.requested_profile, whole)? {
                return Ok(unverified());
            }
        }
        _ => {}
    }
    if let Some(refusal) = options_problem(&tx, &options)? {
        return Ok(refusal);
    }
    store(&tx, OPTIONS_DRAFT, &serde_json::to_string(&options)?)?;
    let state = state(&tx, username)?;
    tx.commit()?;
    Ok(json_reply(StatusCode::OK, state)?)
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn unverified() -> Reply {
    error(
        StatusCode::CONFLICT,
        "unverified",
        "La vérification n’est plus disponible. Vérifiez à nouveau le dépôt.",
        None,
    )
}

/// The latest check, with what it was asked: a reloaded page starts from it.
fn current_probe(db: &Connection) -> Result<Value, ErrorBox> {
    let Some(probe) = git_probe::fresh(db)? else {
        return Ok(Value::Null);
    };
    let Some(probe) = git_probe::current(db, &probe.repository)? else {
        return Ok(Value::Null);
    };
    let mut described = git_probe::describe(db, &probe)?;
    described["repository"] = json!(probe.repository);
    described["requested_branch"] = json!(probe.requested_branch);
    described["requested_profile"] = json!(probe.requested_profile);
    Ok(described)
}

fn probe_repository(path: &Path, data: &Value) -> Result<Reply, ErrorBox> {
    let repository = options::normalized_repository(&text(data.get("repository")));
    let branch = text(data.get("branch"));
    let profile = text(data.get("profile"));
    let refused = |field, message| {
        Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_git",
            message,
            Some(field),
        ))
    };
    if !options::repository_url(&repository) {
        return refused("repository", git_probe::INVALID_REPOSITORY);
    }
    if !branch.is_empty() && !ansible_settings::valid_branch(&branch) {
        return refused("branch", "Choisissez une branche valide.");
    }
    if !ansible_settings::valid_profile(&profile) {
        return refused("profile", "Indiquez un chemin relatif au dépôt.");
    }
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !pending(&tx)? {
        return Ok(closed());
    }
    git_probe::start(&tx, &repository, &branch, &profile)?;
    let probe = current_probe(&tx)?;
    tx.commit()?;
    Ok(json_reply(StatusCode::ACCEPTED, probe)?)
}

fn options_problem(db: &Connection, options: &options::Options) -> Result<Option<Reply>, ErrorBox> {
    // Installing the module takes minutes and restarts the console: the settings do that.
    if options.ansible
        && !ansible_settings::module_available(db)?
        && !options::ansible_configured(db)?
    {
        return Ok(Some(error(
            StatusCode::CONFLICT,
            "invalid_options",
            "Ansible n’est pas installé sur ce serveur. Vous pourrez l’ajouter depuis les réglages.",
            Some("ansible"),
        )));
    }
    Ok(options
        .problem(db)?
        .map(|(status, message)| error(status, "invalid_options", message, None)))
}

fn complete(path: &Path, shown: &str) -> Result<Reply, ErrorBox> {
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !pending(&tx)? {
        return Ok(closed());
    }
    let refused = |code, message| Ok(error(StatusCode::CONFLICT, code, message, None));
    let Some(plan) = draft(&tx)? else {
        return refused("network", "Choisissez d’abord comment utiliser TWT Deploy.");
    };
    let options = options::Options::current(&tx)?;
    if shown != revision(&plan, &options)? {
        return refused(
            "changed",
            "La configuration a changé depuis l’affichage du récapitulatif.",
        );
    }
    if !plan.assigned() {
        return refused(
            "network",
            "L’adresse IPv4 sélectionnée a changé. Confirmez de nouveau le réseau.",
        );
    }
    if !plan.reservations_fit(&tx)? {
        return refused(
            "network",
            "Les réservations ont changé. Vérifiez la plage DHCP.",
        );
    }
    if let Some(refusal) = options_problem(&tx, &options)? {
        return Ok(refusal);
    }
    if matches!(apply(&tx, &plan, &options)?, Activation::Busy) {
        return refused("busy", ansible_settings::APT_BUSY);
    }
    tx.commit()?;
    Ok(json_reply(
        StatusCode::OK,
        json!({ "next": console::HOME }),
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
        assert_eq!(kept, (StatusCode::OK, json!({ "next": "/init/done" })));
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
    fn only_the_summary_that_was_shown_is_applied() {
        let database = unfinished();
        let refused = |sent: Value, code: &str| {
            let (status, refusal) = call(&database, "complete", Some(sent));
            assert_eq!(
                (status, &refusal["error"]),
                (StatusCode::CONFLICT, &json!(code))
            );
            assert_eq!(
                crate::setting(&database.open(), "wizard_completed").unwrap(),
                ""
            );
        };
        refused(json!({}), "network");
        call(&database, "network", Some(json!({ "role": "console" })));
        refused(json!({}), "changed");

        let shown = call(&database, "setup", None).1["revision"].clone();
        let db = database.open();
        crate::web::onboarding::store(&db, iso_storage::KEY, "/srv/autre").unwrap();
        refused(json!({ "revision": shown }), "changed");
        crate::web::onboarding::store(&db, iso_storage::KEY, "").unwrap();

        let done = call(&database, "complete", Some(json!({ "revision": shown })));
        assert_eq!(done, (StatusCode::OK, json!({ "next": "/app/" })));
        assert_eq!(crate::setting(&db, "wizard_completed").unwrap(), "1");
        assert_eq!(crate::setting(&db, "pxe_enabled").unwrap(), "off");
        assert!(draft(&db).unwrap().is_none());
        assert_eq!(
            call(&database, "complete", Some(json!({ "revision": shown }))).1["error"],
            "closed"
        );
    }

    #[test]
    fn an_option_that_cannot_be_applied_is_not_kept() {
        let database = unfinished();
        let (status, refusal) = call(&database, "options", Some(json!({ "ansible": true })));
        assert_eq!(
            (status, &refusal["field"]),
            (StatusCode::CONFLICT, &json!("ansible"))
        );
        let (status, _) = call(&database, "options", Some(json!({ "directory": "/etc" })));
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(super::super::draft_options(&database.open())
            .unwrap()
            .is_none());

        let (status, state) = call(
            &database,
            "options",
            Some(json!({ "directory": "", "ansible": false })),
        );
        assert_eq!(
            (status, &state["options"]["directory"]),
            (StatusCode::OK, &json!(""))
        );
        assert!(super::super::draft_options(&database.open())
            .unwrap()
            .is_some());
    }

    #[test]
    fn a_repository_is_kept_only_once_checked() {
        let database = unfinished();
        let refused = call(
            &database,
            "git",
            Some(json!({ "repository": "https://jeton@git.example.test/a/b.git" })),
        );
        assert_eq!(
            (refused.0, &refused.1["field"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!("repository"))
        );
        assert_eq!(call(&database, "git", None), (StatusCode::OK, Value::Null));

        let repository = "https://git.example.test/equipe/modeles.git";
        let (status, probe) = call(&database, "git", Some(json!({ "repository": repository })));
        assert_eq!(
            (status, &probe["state"]),
            (StatusCode::ACCEPTED, &json!("pending"))
        );
        let keep = |git: Value| call(&database, "options", Some(json!({ "git": git })));
        assert_eq!(
            keep(json!({ "probe": probe["id"] })).1["error"],
            "unverified"
        );

        // What the worker writes once it has read the repository.
        let db = database.open();
        let mut found = git_probe::fresh(&db).unwrap().unwrap();
        found.state = git_probe::State::Ready;
        found.branches = vec!["main".into()];
        found.inspected_branch = Some("main".into());
        found.profile_state = Some(git_probe::ProfileState::Found);
        found.profiles = vec![git_probe::Profile {
            name: "Atelier".into(),
            path: "atelier/profil.json".into(),
        }];
        crate::web::onboarding::store(
            &db,
            "rust_wizard_git_probe",
            &serde_json::to_string(&found).unwrap(),
        )
        .unwrap();

        assert_eq!(keep(json!({ "probe": "autre" })).1["error"], "unverified");
        assert_eq!(
            keep(json!({ "probe": found.id, "profile": "ailleurs.json" })).1["error"],
            "unverified"
        );
        let (status, state) = keep(json!({ "probe": found.id }));
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            state["options"]["git"],
            json!({ "repository": repository, "branch": "main", "profile": "atelier/profil.json" })
        );
        // Another option leaves it in place; an explicit null removes it.
        assert_eq!(
            call(&database, "options", Some(json!({ "ansible": false }))).1["options"]["git"]
                ["branch"],
            "main"
        );
        assert_eq!(keep(Value::Null).1["options"]["git"], Value::Null);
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
