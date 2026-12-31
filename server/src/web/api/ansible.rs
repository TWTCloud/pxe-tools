// SPDX-License-Identifier: AGPL-3.0-only

//! Ansible et les serveurs distants par l’API. Le moteur est celui de la commande
//! `pxe-tools remote` et de la fiche d’un appareil. L’API y ajoute deux exigences : une approbation
//! des sources, même là où la console ne la demande pas, et une clé qui empêche de jouer deux fois
//! la même demande.

use super::{
    created, error, is_empty_object, paged, parse, refused, unique_key, write, Call,
};
use crate::{
    remote_hosts::{self, Failure, Host, Identity, NewHost, Task},
    setting,
    web::{
        access::Bearer,
        device_ansible::{self, Action, Outcome},
        devices::{approved_sources, Refusal},
        jobs::json_reply,
        ErrorBox, Reply,
    },
};
use hyper::{header, StatusCode};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{borrow::Cow, path::Path};

const HOSTS: &str = "remote-hosts";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NewServer {
    name: String,
    address: String,
    #[serde(default = "ssh_port")]
    port: u16,
    account: Option<String>,
    playbook: String,
    fingerprint: Option<String>,
    #[serde(default)]
    accept_first_contact: bool,
}

fn ssh_port() -> u16 {
    22
}

fn conflict(code: &'static str, message: impl Into<Cow<'static, str>>) -> Refusal {
    Refusal { code, ..Refusal::conflict("", message) }
}

fn unknown() -> Refusal {
    Refusal { message: "Serveur distant introuvable.".into(), ..Refusal::missing() }
}

/// Un refus du moteur se lit ; une panne remonte.
fn engine<T>(outcome: Result<T, Failure>, refusal: impl FnOnce(String) -> Refusal) -> Result<Result<T, Refusal>, ErrorBox> {
    match outcome {
        Ok(value) => Ok(Ok(value)),
        Err(Failure::Refused(message)) => Ok(Err(refusal(message))),
        Err(Failure::Internal(error)) => Err(error),
    }
}

/// SQLite et le worker notent l’heure UTC sans le dire.
fn utc(entry: &mut Value, fields: &[&str]) {
    for field in fields {
        if let Some(text) = entry[*field].as_str() {
            entry[*field] = format!("{}Z", text.replace(' ', "T")).into();
        }
    }
}

fn server(host: &Host) -> Value {
    let mut entry = host.describe();
    utc(&mut entry, &["checked_at", "created_at"]);
    entry
}

pub(super) fn list(db: &Connection, page: u32) -> Result<Reply, ErrorBox> {
    paged(remote_hosts::list(db)?.iter().map(server).collect(), page)
}

pub(super) fn show(db: &Connection, id: i64) -> Result<Reply, ErrorBox> {
    let Some(host) = remote_hosts::get(db, id)? else {
        return Ok(refused(&unknown()));
    };
    let mut entry = server(&host);
    // La clé que le serveur doit autoriser : la même pour tous.
    entry["public_key"] = remote_hosts::key::public(db)?.into();
    json_reply(StatusCode::OK, entry)
}

fn run(db: &Connection, host: &Host, mut job: Value) -> rusqlite::Result<Value> {
    let requester = match job["id"].as_i64() {
        Some(id) => remote_hosts::requester(db, host, id)?,
        None => None,
    };
    utc(&mut job, &["created_at", "started_at", "ended_at"]);
    job["type"] = if remote_hosts::is_verification(&job) { "verify" } else { "run" }.into();
    job["requested_by"] = requester.into();
    Ok(job)
}

pub(super) fn runs(db: &Connection, id: i64, page: u32) -> Result<Reply, ErrorBox> {
    let Some(host) = remote_hosts::get(db, id)? else {
        return Ok(refused(&unknown()));
    };
    let runs = remote_hosts::history(db, &host)?
        .into_iter()
        .map(|job| run(db, &host, job))
        .collect::<Result<_, _>>()?;
    paged(runs, page)
}

pub(super) fn show_run(db: &Connection, id: i64, job: i64) -> Result<Reply, ErrorBox> {
    let Some(host) = remote_hosts::get(db, id)? else {
        return Ok(refused(&unknown()));
    };
    match remote_hosts::jobs(db, &host, Some(job))?.pop() {
        Some(job) => json_reply(StatusCode::OK, run(db, &host, job)?),
        None => error(StatusCode::NOT_FOUND, "not_found"),
    }
}

/// L’identité est toujours donnée : sans empreinte, l’appelant demande lui-même à accepter la
/// première présentée.
fn identity(server: &NewServer) -> Result<Identity, Refusal> {
    match (&server.fingerprint, server.accept_first_contact) {
        (Some(fingerprint), false) => Ok(Identity::Fingerprint(fingerprint.clone())),
        (None, true) => Ok(Identity::FirstContact),
        (Some(_), true) => Err(Refusal::invalid(
            "accept_first_contact",
            "Donnez l’empreinte ou acceptez la première présentée, pas les deux.",
        )),
        (None, false) => Err(Refusal {
            code: "identity_required",
            ..Refusal::invalid(
                "fingerprint",
                "Donnez l’empreinte de la clé SSH du serveur. Si vous ne pouvez pas la connaître, envoyez « accept_first_contact » à true.",
            )
        }),
    }
}

pub(super) fn add(path: &Path, call: &Call) -> Result<Reply, ErrorBox> {
    let wanted: NewServer = match parse(&call.body) {
        Ok(wanted) => wanted,
        Err(refusal) => return Ok(refusal),
    };
    let identity = match identity(&wanted) {
        Ok(identity) => identity,
        Err(refusal) => return Ok(refused(&refusal)),
    };
    let host = NewHost {
        name: wanted.name,
        address: wanted.address,
        port: wanted.port,
        account: wanted.account,
        playbook: wanted.playbook,
        variables: None,
        group: None,
        identity: Some(identity),
    };
    write(path, call, |tx, bearer| {
        if remote_hosts::name_taken(tx, &host.name)? {
            return Ok(Err(refused(&Refusal {
                field: "name".into(),
                ..conflict("duplicate_server", "Ce nom est déjà celui d’un serveur distant ou d’un appareil.")
            })));
        }
        let added = remote_hosts::add(tx, &host, &bearer.account.recorded_name());
        let id = match engine(added, |message| Refusal::invalid("", message))? {
            Ok(id) => id,
            Err(refusal) => return Ok(Err(refused(&refusal))),
        };
        bearer.record(tx, "api.remote_add", &format!("serveur distant n° {id}"))?;
        created(HOSTS, StatusCode::CREATED, id).map(Ok)
    })
}

/// Le serveur, s’il peut recevoir cette tâche.
fn available(db: &Connection, id: i64, task: Task) -> rusqlite::Result<Result<Host, Refusal>> {
    let Some(host) = remote_hosts::get(db, id)? else {
        return Ok(Err(unknown()));
    };
    Ok(match host.obstacle(db, task)? {
        Some((code, reason)) => Err(conflict(code, reason)),
        None => Ok(host),
    })
}

fn trace(tx: &Connection, bearer: &Bearer, operation: &str, id: i64, job: i64) -> rusqlite::Result<()> {
    bearer.record(tx, operation, &format!("serveur distant n° {id}, tâche n° {job}"))
}

pub(super) fn verify(path: &Path, call: &Call) -> Result<Reply, ErrorBox> {
    if !is_empty_object(&call.body) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "expected_empty_object");
    }
    write(path, call, |tx, bearer| {
        let host = match available(tx, call.id, Task::Verify)? {
            Ok(host) => host,
            Err(refusal) => return Ok(Err(refused(&refusal))),
        };
        let asked = remote_hosts::verify(tx, &host, &bearer.account.recorded_name());
        let job = match engine(asked, |message| conflict("refused", message))? {
            Ok(job) => job,
            Err(refusal) => return Ok(Err(refused(&refusal))),
        };
        trace(tx, bearer, "api.remote_verify", host.id, job)?;
        created(&format!("{HOSTS}/{}/runs", host.id), StatusCode::CREATED, job).map(Ok)
    })
}

/// L’approbation est un réglage que la console peut laisser désactivé. L’API la demande toujours.
fn approval_required(db: &Connection) -> rusqlite::Result<Result<(), Refusal>> {
    if setting(db, "ansible_enabled")? != "on" {
        return Ok(Err(conflict("ansible_disabled", "Le module Ansible est désactivé.")));
    }
    if setting(db, "ansible_approved_sources")? != "on" {
        return Ok(Err(conflict(
            "approval_disabled",
            "L’API ne joue que des playbooks approuvés. Un administrateur doit d’abord exiger l’approbation des sources dans les réglages Ansible.",
        )));
    }
    Ok(Ok(()))
}

fn variables_approved(db: &Connection, plan: &Value) -> rusqlite::Result<Result<(), Refusal>> {
    Ok(if approved_sources::variables_approved(db, plan)? {
        Ok(())
    } else {
        Err(conflict(
            "variables_not_approved",
            "Les variables Ansible ne sont pas approuvées. Un administrateur les approuve dans les réglages Ansible.",
        ))
    })
}

/// Le playbook et ses variables, tels que le worker les relira avant de les jouer.
fn approved(tx: &Transaction<'_>, plan: &Value) -> Result<Result<(), Refusal>, ErrorBox> {
    if let Err(refusal) = variables_approved(tx, plan)? {
        return Ok(Err(refusal));
    }
    Ok(match approved_sources::selected(tx, plan) {
        Ok(Some(_)) => Ok(()),
        _ => Err(conflict(
            "playbook_not_approved",
            "Ce playbook n’est pas approuvé, ou il a changé depuis. Un administrateur l’approuve dans les réglages Ansible.",
        )),
    })
}

/// Joue une demande une seule fois par clé. Un refus ne consomme pas la clé.
fn once(
    path: &Path,
    call: &Call,
    reply: impl Fn(&Connection, i64, StatusCode) -> Result<Reply, ErrorBox>,
    start: impl FnOnce(&Transaction<'_>, &Bearer) -> Result<Result<i64, Refusal>, ErrorBox>,
) -> Result<Reply, ErrorBox> {
    let key = match unique_key(call, "cette exécution") {
        Ok(key) => key,
        Err(refusal) => return Ok(refusal),
    };
    if !is_empty_object(&call.body) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "expected_empty_object");
    }
    let request = call.route.path.replace("{id}", &call.id.to_string());
    write(path, call, |tx, bearer| {
        let owner = bearer.account.id.ok_or("API token without an account")?;
        let known: Option<(String, i64)> = tx
            .query_row(
                "SELECT request,job_id FROM api_runs WHERE user_id=?1 AND request_key=?2",
                params![owner, key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((known, job)) = known {
            if known != request {
                return Ok(Err(refused(&Refusal::reused_key())));
            }
            let mut again = reply(tx, job, StatusCode::OK)?;
            again
                .headers_mut()
                .insert("idempotency-replayed", header::HeaderValue::from_static("true"));
            return Ok(Ok(again));
        }
        let job = match start(tx, bearer)? {
            Ok(job) => job,
            Err(refusal) => return Ok(Err(refused(&refusal))),
        };
        tx.execute(
            "INSERT INTO api_runs(user_id,request_key,request,job_id) VALUES(?1,?2,?3,?4)",
            params![owner, key, request, job],
        )?;
        reply(tx, job, StatusCode::CREATED).map(Ok)
    })
}

pub(super) fn provision(path: &Path, call: &Call) -> Result<Reply, ErrorBox> {
    let runs = format!("{HOSTS}/{}/runs", call.id);
    once(
        path,
        call,
        |_, job, status| created(&runs, status, job),
        |tx, bearer| {
            let host = match available(tx, call.id, Task::Provision)? {
                Ok(host) => host,
                Err(refusal) => return Ok(Err(refusal)),
            };
            if let Err(refusal) = approval_required(tx)? {
                return Ok(Err(refusal));
            }
            let plan = json!({"ansible_role": host.playbook, "ansible_extra_vars": host.variables(tx)?});
            if let Err(refusal) = approved(tx, &plan)? {
                return Ok(Err(refusal));
            }
            let asked = remote_hosts::provision(tx, &host, &bearer.account.recorded_name());
            let job = match engine(asked, |message| conflict("refused", message))? {
                Ok(job) => job,
                Err(refusal) => return Ok(Err(refusal)),
            };
            trace(tx, bearer, "api.remote_run", host.id, job)?;
            Ok(Ok(job))
        },
    )
}

/// L’installation qu’une tâche de relance rejoue ; `None` pour un redéploiement.
fn retried(db: &Connection, job: i64) -> rusqlite::Result<Option<i64>> {
    let kind: String = db.query_row("SELECT job_type FROM init_jobs WHERE id=?1", [job], |row| row.get(0))?;
    Ok(kind.strip_prefix("action:ansible_retry:").and_then(|id| id.parse().ok()))
}

fn queued(db: &Connection, job: i64, status: StatusCode) -> Result<Reply, ErrorBox> {
    let deployment = retried(db, job)?;
    // La tâche d’une relance finit aussitôt : le résultat se lit dans l’installation.
    let followed = deployment.map_or_else(|| format!("jobs/{job}"), |id| format!("deployments/{id}"));
    let mut reply = json_reply(status, json!({"job_id": job, "deployment_id": deployment}))?;
    reply
        .headers_mut()
        .insert(header::LOCATION, format!("{}{followed}", super::PREFIX).parse()?);
    Ok(reply)
}

pub(super) fn device(path: &Path, call: &Call, action: &Action) -> Result<Reply, ErrorBox> {
    once(path, call, queued, |tx, bearer| {
        if let Err(refusal) = approval_required(tx)? {
            return Ok(Err(refusal));
        }
        let (job, replayed) = match action.request_in(tx, call.id)? {
            Outcome::Queued { job, action } => (job, action),
            Outcome::NotFound => return Ok(Err(Refusal::missing())),
            Outcome::Refused(message) => {
                let code = match message {
                    device_ansible::BUSY => "device_busy",
                    device_ansible::NO_ROLE => "no_playbook",
                    device_ansible::NOTHING_FAILED => "nothing_to_retry",
                    _ => "refused",
                };
                return Ok(Err(conflict(code, format!("{}.", message.trim_end()))));
            }
        };
        let config: String = tx.query_row(
            "SELECT COALESCE(install_config_json,'') FROM machines WHERE id=?1",
            [call.id],
            |row| row.get(0),
        )?;
        let plan: Value = serde_json::from_str(&config).unwrap_or_default();
        // Une relance rejoue les sources approuvées avec l’installation, un redéploiement celles du dépôt.
        let checked = match replayed {
            None => approved(tx, &plan)?,
            Some(action) if approved_sources::bound(tx, action)? => variables_approved(tx, &plan)?,
            Some(_) => Err(conflict(
                "playbook_not_approved",
                "Cette installation a été programmée sans sources approuvées. Relancez-la depuis la console.",
            )),
        };
        if let Err(refusal) = checked {
            return Ok(Err(refusal));
        }
        let name = if replayed.is_some() { "relance" } else { "redéploiement" };
        bearer.record(tx, "api.device_ansible", &format!("{name}, appareil n° {}, tâche n° {job}", call.id))?;
        let event = format!("Demande reçue par l’API, jeton n° {}.", bearer.token);
        crate::pxe::log_event(tx, call.id, "action", &event, None, replayed)?;
        Ok(Ok(job))
    })
}
