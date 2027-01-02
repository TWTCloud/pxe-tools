// SPDX-License-Identifier: AGPL-3.0-only

mod ansible;
mod applications;
#[cfg(test)]
mod tests;

use super::{
    access::{self, Bearer, Permission},
    activity, console_api,
    device_ansible,
    device_operations::Operation,
    devices::{self, deployment, Refusal},
    jobs::json_reply,
    single, ErrorBox, Reply,
};
use crate::{configured_database, connect, monitoring::Catalog};
use futures_util::FutureExt;
use http_body_util::{BodyExt, Limited};
use hyper::{
    body::{Bytes, Incoming},
    header,
    http::request::Parts,
    Method, StatusCode,
};
use rusqlite::{params, Connection, OpenFlags, Row, Transaction, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::time::timeout;

pub(super) const PREFIX: &str = "/api/v1/";
const IDEMPOTENCY_KEY: &str = "idempotency-key";
/// La description de l’API. Un essai la compare aux routes, à leurs droits et à leurs réponses.
const DESCRIPTION: &str = include_str!("api/openapi.json");

enum Resource {
    Devices,
    Presets,
    Deployments,
    Installations,
    Jobs,
    Images,
}

impl Resource {
    fn query(&self) -> String {
        match self {
            Self::Devices => "SELECT id,mac,hostname,status,boot_arch FROM machines".into(),
            Self::Presets => "SELECT id,name,distro,version_full,codename,variant FROM presets".into(),
            Self::Deployments => format!(
                "SELECT * FROM (SELECT id,machine_id,
                   CASE WHEN status='cancelled' AND {} THEN 'closed' ELSE status END,created_by,
                   strftime('%Y-%m-%dT%H:%M:%SZ',created_at),strftime('%Y-%m-%dT%H:%M:%SZ',ended_at)
                 FROM actions WHERE {})",
                activity::closed_sql("actions.id", "actions.machine_id"),
                deployment::INSTALLS,
            ),
            Self::Installations => "SELECT id,machine_id,install_status,ansible_status,created_at,ended_at,action_id FROM installations".into(),
            Self::Jobs => "SELECT id,job_type,status,progress_percent,created_at,ended_at FROM init_jobs".into(),
            Self::Images => "SELECT id,distro,COALESCE(version_full,version),arch,status,enabled FROM os_images".into(),
        }
    }

    fn row(&self, row: &Row<'_>) -> rusqlite::Result<Value> {
        let id: i64 = row.get(0)?;
        let text = |index| row.get::<_, Option<String>>(index);
        Ok(match self {
            Self::Devices => {
                json!({"id":id,"mac":text(1)?,"hostname":text(2)?,"status":text(3)?,"architecture":text(4)?})
            }
            Self::Presets => json!({"id":id,"name":text(1)?,"distribution":text(2)?,
                "version":text(3)?,"codename":text(4)?,"variant":text(5)?}),
            Self::Deployments => json!({"id":id,"device_id":row.get::<_,i64>(1)?,
                "status":text(2)?,"requested_by":text(3)?,"created_at":text(4)?,"ended_at":text(5)?}),
            Self::Installations => json!({"id":id,"device_id":row.get::<_,i64>(1)?,
                "status":text(2)?,"ansible_status":text(3)?,"created_at":text(4)?,"ended_at":text(5)?,
                "deployment_id":row.get::<_,Option<i64>>(6)?}),
            Self::Jobs => json!({"id":id,"type":text(1)?,"status":text(2)?,
                "progress_percent":row.get::<_,i64>(3)?,"created_at":text(4)?,"ended_at":text(5)?}),
            Self::Images => json!({"id":id,"distribution":text(1)?,"version":text(2)?,
                "architecture":text(3)?,"status":text(4)?,"enabled":row.get::<_,bool>(5)?}),
        })
    }
}

enum Action {
    List(Resource),
    Get(Resource),
    Register,
    Power(Operation, &'static str),
    DeploymentOptions,
    Launch,
    Follow,
    Cancel,
    Describe,
    RemoteHosts,
    RemoteHost,
    AddRemoteHost,
    VerifyRemoteHost,
    RunRemoteHost,
    RemoteRuns,
    RemoteRun,
    DeviceAnsible(device_ansible::Action),
    Applications,
    ApplicationInstall,
    AddApplication,
    ApplicationOperation(applications::Operation),
    ApplicationAccess,
}

struct Route {
    method: Method,
    path: &'static str,
    permissions: &'static [Permission],
    action: Action,
}

const fn get(path: &'static str, permissions: &'static [Permission], action: Action) -> Route {
    Route { method: Method::GET, path, permissions, action }
}

const fn post(path: &'static str, permissions: &'static [Permission], action: Action) -> Route {
    Route { method: Method::POST, path, permissions, action }
}

/// Le suivi montre qui a demandé et ce que l’appareil a signalé. Avec la seule lecture de
/// l’activité, un jeton émis avant l’ouverture des installations y aurait gagné un accès.
const FOLLOW: &[Permission] = &[Permission::ActivityRead, Permission::Deploy];

/// Jouer un playbook sur un serveur distant. Le droit Ansible seul ne concernait jusqu’ici que les
/// machines installées par TWT Deploy : il n’ouvre pas ces serveurs.
const RUN_REMOTE: &[Permission] = &[Permission::RemoteRead, Permission::Ansible];

/// Toutes les adresses de l’API, avec les droits que chacune demande.
static ROUTES: &[Route] = &[
    get("devices", &[Permission::DevicesRead], Action::List(Resource::Devices)),
    post("devices", &[Permission::DevicesEdit], Action::Register),
    get("devices/{id}", &[Permission::DevicesRead], Action::Get(Resource::Devices)),
    post("devices/{id}/actions/reboot", &[Permission::Power], Action::Power(Operation::Reboot, "redémarrage")),
    post("devices/{id}/actions/shutdown", &[Permission::Power], Action::Power(Operation::Shutdown, "arrêt")),
    post("devices/{id}/actions/rediscover", &[Permission::Power], Action::Power(Operation::Rediscover, "inventaire")),
    get("devices/{id}/deployment-options", &[Permission::Deploy], Action::DeploymentOptions),
    get("presets", &[Permission::PresetsRead], Action::List(Resource::Presets)),
    get("presets/{id}", &[Permission::PresetsRead], Action::Get(Resource::Presets)),
    get("deployments", FOLLOW, Action::List(Resource::Deployments)),
    post("deployments", &[Permission::Deploy], Action::Launch),
    get("deployments/{id}", FOLLOW, Action::Follow),
    post("deployments/{id}/cancel", &[Permission::Deploy], Action::Cancel),
    get("installations", &[Permission::ActivityRead], Action::List(Resource::Installations)),
    get("installations/{id}", &[Permission::ActivityRead], Action::Get(Resource::Installations)),
    get("jobs", &[Permission::JobsRead], Action::List(Resource::Jobs)),
    get("jobs/{id}", &[Permission::JobsRead], Action::Get(Resource::Jobs)),
    get("images", &[Permission::ImagesRead], Action::List(Resource::Images)),
    get("images/{id}", &[Permission::ImagesRead], Action::Get(Resource::Images)),
    post("devices/{id}/ansible/redeploy", &[Permission::Ansible], Action::DeviceAnsible(device_ansible::Action::Redeploy)),
    post("devices/{id}/ansible/retry", &[Permission::Ansible], Action::DeviceAnsible(device_ansible::Action::Retry)),
    get("remote-hosts", &[Permission::RemoteRead], Action::RemoteHosts),
    post("remote-hosts", &[Permission::RemoteAdd], Action::AddRemoteHost),
    get("remote-hosts/{id}", &[Permission::RemoteRead], Action::RemoteHost),
    post("remote-hosts/{id}/verify", RUN_REMOTE, Action::VerifyRemoteHost),
    get("remote-hosts/{id}/runs", &[Permission::RemoteRead], Action::RemoteRuns),
    post("remote-hosts/{id}/runs", RUN_REMOTE, Action::RunRemoteHost),
    get("remote-hosts/{id}/runs/{run}", &[Permission::RemoteRead], Action::RemoteRun),
    get(
        "applications",
        &[Permission::ApplicationsRead],
        Action::Applications,
    ),
    post(
        "application-installs",
        &[Permission::ApplicationsWrite],
        Action::AddApplication,
    ),
    get(
        "application-installs/{id}",
        &[Permission::ApplicationsRead],
        Action::ApplicationInstall,
    ),
    post(
        "application-installs/{id}/update",
        &[Permission::ApplicationsWrite],
        Action::ApplicationOperation(applications::Operation::Update),
    ),
    post(
        "application-installs/{id}/backup",
        &[Permission::ApplicationsWrite],
        Action::ApplicationOperation(applications::Operation::Backup),
    ),
    post(
        "application-installs/{id}/initial-access",
        &[Permission::ApplicationsAccess],
        Action::ApplicationAccess,
    ),
    post(
        "application-installs/{id}/reset-access",
        &[Permission::ApplicationsAccess],
        Action::ApplicationOperation(applications::Operation::Reset),
    ),
    get("openapi.json", &[], Action::Describe),
];

impl Route {
    /// La route et les identifiants portés par l’adresse, zéro pour ceux qu’elle n’a pas.
    fn find(path: &str, method: &Method) -> Result<(&'static Self, [i64; 2]), StatusCode> {
        let path = path.strip_prefix(PREFIX).ok_or(StatusCode::NOT_FOUND)?;
        let wanted = if method == Method::HEAD { &Method::GET } else { method };
        let mut failure = StatusCode::NOT_FOUND;
        for route in ROUTES {
            if let Some(ids) = route.matches(path) {
                if route.method == *wanted {
                    return Ok((route, ids));
                }
                failure = StatusCode::METHOD_NOT_ALLOWED;
            }
        }
        Err(failure)
    }

    fn matches(&self, path: &str) -> Option<[i64; 2]> {
        let mut ids = [0; 2];
        let (mut expected, mut found) = (self.path.split('/'), path.split('/'));
        loop {
            match (expected.next(), found.next()) {
                (None, None) => return Some(ids),
                (Some(name @ ("{id}" | "{run}")), Some(segment)) => {
                    ids[usize::from(name == "{run}")] = segment.parse().ok().filter(|id| *id > 0)?;
                }
                (Some(expected), Some(found)) if expected == found => {}
                _ => return None,
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewDevice {
    mac: String,
    #[serde(default)]
    hostname: String,
}

struct Call {
    route: &'static Route,
    token: String,
    id: i64,
    run: i64,
    page: u32,
    key: Option<String>,
    body: Bytes,
}

pub(super) async fn serve(
    parts: Parts,
    body: Incoming,
    config: &Path,
    catalog: Arc<Catalog>,
) -> Result<Reply, ErrorBox> {
    let head = parts.method == Method::HEAD;
    let (route, [id, run]) = match Route::find(parts.uri.path(), &parts.method) {
        Ok(found) => found,
        Err(code) => {
            return error(
                code,
                if code == StatusCode::NOT_FOUND {
                    "not_found"
                } else {
                    "method_not_allowed"
                },
            )
        }
    };
    let token = single(&parts.headers, header::AUTHORIZATION.as_str())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, token)| scheme.eq_ignore_ascii_case("Bearer") && token.len() == 68)
        .map(|(_, token)| token.to_owned());
    let Some(token) = token else {
        return unauthorized();
    };
    let page = parts
        .uri
        .query()
        .and_then(|query| {
            form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == "page")
                .and_then(|(_, value)| value.parse::<u32>().ok())
                .filter(|page| *page > 0)
        })
        .unwrap_or(1);
    let body = if route.method == Method::POST {
        let is_json = single(&parts.headers, header::CONTENT_TYPE.as_str())
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
        if !is_json {
            return error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "expected_json");
        }
        match timeout(Duration::from_secs(5), Limited::new(body, 4096).collect()).await {
            Ok(Ok(body)) => body.to_bytes(),
            Ok(Err(error)) if error.is::<http_body_util::LengthLimitError>() => {
                return self::error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large")
            }
            _ => return error(StatusCode::BAD_REQUEST, "invalid_body"),
        }
    } else {
        Bytes::new()
    };
    let key = single(&parts.headers, IDEMPOTENCY_KEY).map(str::to_owned);
    let call = Call { route, token, id, run, page, key, body };
    let config = config.to_owned();
    let result = tokio::task::spawn_blocking(move || -> Result<Reply, ErrorBox> {
        let path = configured_database(&config).ok_or("SQLite database required")?;
        let db = connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        match authorize(&db, &call)? {
            Ok(bearer) => answer(&db, &path, &bearer, &catalog, &call),
            Err(refusal) => Ok(refusal),
        }
    })
    .await??;
    if head {
        Ok(hyper::Response::from_parts(
            result.into_parts().0,
            super::bytes(""),
        ))
    } else {
        Ok(result)
    }
}

fn authorize(db: &Connection, call: &Call) -> Result<Result<Bearer, Reply>, ErrorBox> {
    let Some(bearer) = access::bearer(db, &call.token)? else {
        return unauthorized().map(Err);
    };
    match call
        .route
        .permissions
        .iter()
        .find(|permission| !bearer.account.allows(**permission))
    {
        Some(missing) => insufficient(*missing).map(Err),
        None => Ok(Ok(bearer)),
    }
}

/// Une écriture relit le jeton dans sa transaction : une révocation validée pendant l’attente du
/// verrou l’emporte. Un refus n’enregistre rien.
fn write(
    path: &Path,
    call: &Call,
    change: impl FnOnce(&Transaction<'_>, &Bearer) -> Result<Result<Reply, Reply>, ErrorBox>,
) -> Result<Reply, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let bearer = match authorize(&tx, call)? {
        Ok(bearer) => bearer,
        Err(refusal) => return Ok(refusal),
    };
    match change(&tx, &bearer)? {
        Ok(reply) => {
            tx.commit()?;
            Ok(reply)
        }
        Err(refusal) => Ok(refusal),
    }
}

fn answer(
    db: &Connection,
    path: &Path,
    bearer: &Bearer,
    catalog: &Catalog,
    call: &Call,
) -> Result<Reply, ErrorBox> {
    let id = call.id;
    match &call.route.action {
        Action::List(resource) => list(db, resource, call.page),
        Action::Get(resource) => item(db, resource, id),
        Action::Register => register(db, path, call),
        Action::Power(operation, name) => {
            if !is_empty_object(&call.body) {
                return error(StatusCode::UNPROCESSABLE_ENTITY, "expected_empty_object");
            }
            write(path, call, |tx, bearer| match operation.request(tx, id, None)? {
                Ok(_) => {
                    bearer.record(tx, "api.device_power", &format!("{name}, appareil n° {id}"))?;
                    json_reply(StatusCode::ACCEPTED, json!({"device_id":id,"accepted":true})).map(Ok)
                }
                Err(refusal) if refusal.status == StatusCode::NOT_FOUND => {
                    error(StatusCode::NOT_FOUND, "device_not_found").map(Err)
                }
                Err(refusal) => Ok(Err(refused(&Refusal { code: "device_busy", ..refusal }))),
            })
        }
        Action::DeploymentOptions => match deployment::options(db, id)? {
            Some(options) => json_reply(StatusCode::OK, options),
            None => error(StatusCode::NOT_FOUND, "device_not_found"),
        },
        Action::Launch => launch(path, call),
        Action::Follow => follow(db, path, bearer, catalog, id),
        Action::RemoteHosts => ansible::list(db, call.page),
        Action::RemoteHost => ansible::show(db, id),
        Action::AddRemoteHost => ansible::add(path, call),
        Action::VerifyRemoteHost => ansible::verify(path, call),
        Action::RunRemoteHost => ansible::provision(path, call),
        Action::RemoteRuns => ansible::runs(db, id, call.page),
        Action::RemoteRun => ansible::show_run(db, id, call.run),
        Action::DeviceAnsible(action) => ansible::device(path, call, action),
        Action::Applications => applications::list(db, call.page),
        Action::ApplicationInstall => applications::show(db, id),
        Action::AddApplication => applications::schedule(path, call, None),
        Action::ApplicationOperation(operation) => {
            applications::schedule(path, call, Some(*operation))
        }
        Action::ApplicationAccess => applications::initial_access(path, call),
        Action::Describe => json_reply(StatusCode::OK, serde_json::from_str::<Value>(DESCRIPTION)?),
        Action::Cancel => {
            if !is_empty_object(&call.body) {
                return error(StatusCode::UNPROCESSABLE_ENTITY, "expected_empty_object");
            }
            write(path, call, |tx, bearer| match deployment::cancel(tx, bearer, id)? {
                Ok(()) => json_reply(StatusCode::OK, json!({"id":id,"status":"cancelled"})).map(Ok),
                Err(refusal) => Ok(Err(refused(&refusal))),
            })
        }
    }
}

fn is_empty_object(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .is_ok_and(|value| value.as_object().is_some_and(serde_json::Map::is_empty))
}

fn register(db: &Connection, path: &Path, call: &Call) -> Result<Reply, ErrorBox> {
    let Ok(device) = serde_json::from_slice::<NewDevice>(&call.body) else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_device");
    };
    if device.hostname.len() > 63
        || device.hostname.chars().any(char::is_control)
        || crate::ansible_hosts::names_other_hosts(db, &device.hostname)?
    {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_hostname");
    }
    let Some(mac) = crate::pxe::normalize_mac(&device.mac) else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_device");
    };
    write(path, call, |tx, bearer| {
        let Some(id) = devices::insert(tx, &mac, Some(&device.hostname))? else {
            return error(StatusCode::CONFLICT, "duplicate_device").map(Err);
        };
        bearer.record(tx, "api.device_create", &format!("appareil n° {id}"))?;
        created("devices", StatusCode::CREATED, id).map(Ok)
    })
}

fn created(collection: &str, status: StatusCode, id: i64) -> Result<Reply, ErrorBox> {
    let mut reply = json_reply(status, json!({"id":id}))?;
    reply
        .headers_mut()
        .insert(header::LOCATION, format!("{PREFIX}{collection}/{id}").parse()?);
    Ok(reply)
}

/// La clé d’unicité, propre à ce que `purpose` nomme.
fn unique_key<'a>(call: &'a Call, purpose: &str) -> Result<&'a str, Reply> {
    let Some(key) = call.key.as_deref() else {
        return Err(console_api::error(
            StatusCode::BAD_REQUEST,
            "idempotency_key_required",
            &format!("Envoyez un en-tête « Idempotency-Key », propre à {purpose}."),
            None,
        ));
    };
    if !(1..=128).contains(&key.len()) || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(console_api::error(
            StatusCode::BAD_REQUEST,
            "invalid_idempotency_key",
            "La clé d’unicité compte de 1 à 128 caractères ASCII, sans espace.",
            None,
        ));
    }
    Ok(key)
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, Reply> {
    let request = serde_json::from_slice::<T>(body).map_err(|error| {
        if error.is_data() {
            console_api::error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                &format!("La demande contient un champ inconnu, manquant ou d’un type inattendu : {error}."),
                None,
            )
        } else {
            console_api::error(StatusCode::BAD_REQUEST, "invalid_json", "Le contenu envoyé est illisible.", None)
        }
    })?;
    // Un tableau se lirait par position : une inversion entre deux champs passerait inaperçue.
    if body.trim_ascii_start().starts_with(b"{") {
        Ok(request)
    } else {
        Err(unnamed("La demande est un objet JSON, avec le nom de chaque champ."))
    }
}

fn unnamed(message: &str) -> Reply {
    console_api::error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", message, None)
}

fn launch(path: &Path, call: &Call) -> Result<Reply, ErrorBox> {
    let key = match unique_key(call, "cette installation") {
        Ok(key) => key,
        Err(refusal) => return Ok(refusal),
    };
    let request: deployment::Request = match parse(&call.body) {
        Ok(request) => request,
        Err(refusal) => return Ok(refusal),
    };
    if !serde_json::from_slice::<Value>(&call.body)?["disk"].is_object() {
        return Ok(unnamed("Le disque est un objet JSON, avec le nom de chaque champ."));
    }
    write(path, call, |tx, bearer| {
        let launched = match deployment::launch(tx, bearer, key, &request)? {
            Ok(launched) => launched,
            Err(refusal) => return Ok(Err(refused(&refusal))),
        };
        if !launched.replayed {
            return created("deployments", StatusCode::CREATED, launched.id).map(Ok);
        }
        let mut reply = created("deployments", StatusCode::OK, launched.id)?;
        reply
            .headers_mut()
            .insert("idempotency-replayed", header::HeaderValue::from_static("true"));
        Ok(Ok(reply))
    })
}

/// Le suivi est celui de la console, relu ici pour n’en donner que ce que l’API promet.
fn follow(
    db: &Connection,
    path: &Path,
    bearer: &Bearer,
    catalog: &Catalog,
    id: i64,
) -> Result<Reply, ErrorBox> {
    let reply = console_api::activity::Route::Detail(id).serve(db, path, &bearer.account, catalog, "")?;
    let status = reply.status();
    let body = reply
        .into_body()
        .collect()
        .now_or_never()
        .ok_or("Incomplete deployment")??
        .to_bytes();
    let detail: Value = serde_json::from_slice(&body)?;
    if status != StatusCode::OK || detail["kind"] != "install" {
        return error(StatusCode::NOT_FOUND, "not_found");
    }
    let can_cancel = detail["actions"]["cancel"] == true && deployment::is_plain(db, id)?;
    let steps: Vec<_> = crate::pxe::array_values(&detail["steps"])
        .map(|step| json!({"code":step["code"],"label":step["label"],"state":step["state"],"at":step["at"]}))
        .collect();
    json_reply(
        StatusCode::OK,
        json!({
            "id": id,
            "device_id": detail["device"]["id"].as_str().and_then(|id| id.parse::<i64>().ok()),
            "status": detail["outcome"],
            "requested_by": detail["author"],
            "created_at": detail["created_at"],
            "ended_at": detail["ended_at"],
            "last_signal_at": detail["last_signal_at"],
            "can_cancel": can_cancel,
            "steps": steps,
            "failure": detail["failure"],
            "ansible_failed": detail["ansible_failed"],
        }),
    )
}

fn item(db: &Connection, resource: &Resource, id: i64) -> Result<Reply, ErrorBox> {
    let mut statement = db.prepare(&format!("{} WHERE id=?1", resource.query()))?;
    let mut rows = statement.query([id])?;
    match rows.next()? {
        Some(row) => json_reply(StatusCode::OK, resource.row(row)?),
        None => error(StatusCode::NOT_FOUND, "not_found"),
    }
}

const SIZE: u32 = 100;

/// Une page d’une collection déjà lue en entier.
fn paged(items: Vec<Value>, page: u32) -> Result<Reply, ErrorBox> {
    let pages = items.len().div_ceil(SIZE as usize);
    let items: Vec<_> = items
        .into_iter()
        .skip((page as usize - 1).saturating_mul(SIZE as usize))
        .take(SIZE as usize)
        .collect();
    let next = Some(page).filter(|page| (*page as usize) < pages).map(|page| page + 1);
    json_reply(StatusCode::OK, json!({"items":items,"page":page,"next_page":next}))
}

fn list(db: &Connection, resource: &Resource, page: u32) -> Result<Reply, ErrorBox> {
    let mut query = db.prepare(&format!(
        "{} ORDER BY id DESC LIMIT ?1 OFFSET ?2",
        resource.query()
    ))?;
    let results = query.query_map(
        params![SIZE + 1, i64::from(page - 1) * i64::from(SIZE)],
        |row| resource.row(row),
    )?;
    let mut items = results.collect::<Result<Vec<_>, _>>()?;
    let next = if items.len() > SIZE as usize {
        items.pop();
        page.checked_add(1)
    } else {
        None
    };
    json_reply(
        StatusCode::OK,
        json!({"items":items,"page":page,"next_page":next}),
    )
}

fn insufficient(permission: Permission) -> Result<Reply, ErrorBox> {
    let scope = permission.key();
    let mut reply = json_reply(
        StatusCode::FORBIDDEN,
        json!({"error":"insufficient_scope","scope":scope}),
    )?;
    reply.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        format!(r#"Bearer error="insufficient_scope", scope="{scope}""#).parse()?,
    );
    Ok(reply)
}

fn unauthorized() -> Result<Reply, ErrorBox> {
    let mut reply = error(StatusCode::UNAUTHORIZED, "invalid_token")?;
    reply.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        r#"Bearer realm="TWT Deploy API", error="invalid_token""#.parse()?,
    );
    Ok(reply)
}

fn refused(refusal: &Refusal) -> Reply {
    console_api::error(
        refusal.status,
        refusal.code,
        refusal.message.trim_end(),
        Some(refusal.field.as_ref()).filter(|field| !field.is_empty()),
    )
}

pub(super) fn error(code: StatusCode, message: &str) -> Result<Reply, ErrorBox> {
    json_reply(code, json!({"error":message}))
}
