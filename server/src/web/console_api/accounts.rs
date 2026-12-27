// SPDX-License-Identifier: LGPL-3.0-only

//! Comptes, droits des groupes, jetons et mot de passe pour la nouvelle console. Les règles sont
//! celles des pages HTML.

#[cfg(test)]
mod tests;

use super::{
    device_actions::{read, Nothing},
    devices::device_id as row_id,
    error, method_not_allowed, sentence,
    settings::write,
};
use crate::web::{
    access::{self, Account, Form, Permission, Refused},
    groups,
    jobs::json_reply,
    oidc::SignIn,
    profile::{self, PasswordChange},
    sessions::{self, Sessions},
    ErrorBox, Reply,
};
use hyper::{Method, StatusCode};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Password {
    current: String,
    password: String,
    confirm: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct NewToken {
    name: String,
    rights: Vec<String>,
    validity: String,
    /// `AAAA-MM-JJTHH:MM`, en temps universel, pour la validité `custom`.
    #[serde(default)]
    expires_at: String,
    /// Le compte de service qui reçoit le jeton ; vide pour son propre compte.
    #[serde(default)]
    account: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Rotation {
    rights: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct NewAccount {
    username: String,
    #[serde(default)]
    password: String,
    admin: bool,
    rights: Vec<String>,
    #[serde(default)]
    code: String,
    #[serde(default)]
    service: bool,
}

/// Un champ absent garde sa valeur : modifier un compte ne lui retire rien en silence.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct AccountChange {
    enabled: Option<bool>,
    admin: Option<bool>,
    rights: Option<Vec<String>>,
    #[serde(default)]
    password: String,
    #[serde(default)]
    unlink: Vec<String>,
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct NewGroup {
    provider: String,
    group: String,
    admin: bool,
    rights: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct GroupChange {
    admin: bool,
    rights: Vec<String>,
}

pub(in crate::web) enum Route {
    SignIn,
    Password(Option<Password>),
    Tokens,
    NewToken(Option<NewToken>),
    Rotate(i64, Option<Rotation>),
    Revoke(i64, Option<Nothing>),
    Accounts,
    NewAccount(Option<NewAccount>),
    Change(i64, Option<AccountChange>),
    Activate(Option<Nothing>),
    NewGroup(Option<NewGroup>),
    Group(i64, Option<GroupChange>),
    DeleteGroup(i64, Option<Nothing>),
    Events,
}

impl Route {
    /// `None` : l’adresse ne concerne pas les comptes.
    pub(super) fn find(
        path: &str,
        method: &Method,
        body: Option<&Value>,
    ) -> Result<Option<Self>, Reply> {
        let body = body.unwrap_or(&Value::Null);
        let readable = matches!(*method, Method::GET | Method::HEAD);
        let segments: Vec<_> = path.split('/').collect();
        let route = match (&segments[..], method) {
            (["me", "sign-in"], _) if readable => Some(Self::SignIn),
            (["me", "password"], &Method::POST) => Some(Self::Password(read(body))),
            (["tokens"], _) if readable => Some(Self::Tokens),
            (["tokens"], &Method::POST) => Some(Self::NewToken(read(body))),
            (["tokens", id, "rotate"], &Method::POST) => {
                row_id(id).map(|id| Self::Rotate(id, read(body)))
            }
            (["tokens", id], &Method::DELETE) => row_id(id).map(|id| Self::Revoke(id, read(body))),
            (["accounts"], _) if readable => Some(Self::Accounts),
            (["accounts"], &Method::POST) => Some(Self::NewAccount(read(body))),
            (["accounts", "activate"], &Method::POST) => Some(Self::Activate(read(body))),
            (["accounts", id], &Method::PATCH) => row_id(id).map(|id| Self::Change(id, read(body))),
            (["group-rights"], &Method::POST) => Some(Self::NewGroup(read(body))),
            (["group-rights", id], &Method::PUT) => {
                row_id(id).map(|id| Self::Group(id, read(body)))
            }
            (["group-rights", id], &Method::DELETE) => {
                row_id(id).map(|id| Self::DeleteGroup(id, read(body)))
            }
            (["access-events"], _) if readable => Some(Self::Events),
            (
                ["me", "sign-in" | "password"]
                | ["tokens" | "accounts" | "group-rights" | "access-events"]
                | ["tokens" | "accounts" | "group-rights", _]
                | ["tokens", _, "rotate"],
                _,
            ) => return Err(method_not_allowed()),
            _ => None,
        };
        Ok(route)
    }

    /// Chacun gère son mot de passe et ses jetons ; le reste revient à un administrateur.
    pub(in crate::web) fn permission(&self) -> Option<Permission> {
        match self {
            Self::SignIn
            | Self::Password(_)
            | Self::Tokens
            | Self::NewToken(_)
            | Self::Rotate(..)
            | Self::Revoke(..) => None,
            _ => Some(Permission::Admin),
        }
    }

    /// Le mot de passe actuel se devine aussi : les essais sont comptés comme des connexions.
    pub(in crate::web) fn changes_password(&self) -> bool {
        matches!(self, Self::Password(_))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::web) fn serve(
        &self,
        db: &Connection,
        path: &Path,
        account: &Account,
        sign_in: &SignIn,
        sessions: &Sessions,
        token: Option<&str>,
        query: &str,
    ) -> Result<Reply, ErrorBox> {
        match self {
            Self::SignIn => Ok(json_reply(
                StatusCode::OK,
                sign_in_view(db, account, sign_in)?,
            )?),
            Self::Password(Some(body)) => password(db, path, account, body, sessions, token),
            Self::Tokens => {
                let all = form_urlencoded::parse(query.as_bytes())
                    .any(|(key, value)| key == "all" && value == "true");
                tokens(db, account, all)
            }
            Self::NewToken(Some(body)) => {
                let Some(rights) = access::rights(&body.rights) else {
                    return Ok(unknown_right());
                };
                let form = Form::of(
                    [
                        ("action", "create".to_owned()),
                        ("name", body.name.clone()),
                        ("validity", body.validity.clone()),
                        ("expires_at", body.expires_at.clone()),
                        ("account", body.account.clone()),
                    ],
                    rights,
                    Vec::new(),
                );
                change_token(path, account, &form, StatusCode::CREATED)
            }
            Self::Rotate(id, Some(body)) => {
                let Some(rights) = access::rights(&body.rights) else {
                    return Ok(unknown_right());
                };
                let form = Form::of(
                    [("action", "rotate".to_owned()), ("id", id.to_string())],
                    rights,
                    Vec::new(),
                );
                change_token(path, account, &form, StatusCode::OK)
            }
            Self::Revoke(id, Some(_)) => {
                let form = Form::of(
                    [("action", "revoke".to_owned()), ("id", id.to_string())],
                    0,
                    Vec::new(),
                );
                change_token(path, account, &form, StatusCode::OK)
            }
            Self::Accounts => Ok(json_reply(StatusCode::OK, accounts(db, account, sign_in)?)?),
            Self::NewAccount(Some(body)) => create(path, account, sign_in, body),
            Self::Change(id, Some(body)) => change(path, account, sign_in, *id, body),
            Self::Activate(Some(_)) => {
                let form = Form::of([("action", "activate".to_owned())], 0, Vec::new());
                apply(path, account, sign_in, &form, None)
            }
            Self::NewGroup(Some(body)) => {
                let Some(rights) = access::rights(&body.rights) else {
                    return Ok(unknown_right());
                };
                let form = Form::of(
                    [
                        ("action", "group-create".to_owned()),
                        ("provider", body.provider.clone()),
                        ("group", body.group.clone()),
                        ("admin", flag(body.admin)),
                    ],
                    rights,
                    Vec::new(),
                );
                apply(path, account, sign_in, &form, None)
            }
            Self::Group(id, Some(body)) => {
                let Some(rights) = access::rights(&body.rights) else {
                    return Ok(unknown_right());
                };
                let form = Form::of(
                    [
                        ("action", "group-update".to_owned()),
                        ("id", id.to_string()),
                        ("admin", flag(body.admin)),
                    ],
                    rights,
                    Vec::new(),
                );
                apply(path, account, sign_in, &form, None)
            }
            Self::DeleteGroup(id, Some(_)) => {
                let form = Form::of(
                    [
                        ("action", "group-update".to_owned()),
                        ("id", id.to_string()),
                        ("delete", flag(true)),
                    ],
                    0,
                    Vec::new(),
                );
                apply(path, account, sign_in, &form, None)
            }
            Self::Events => Ok(json_reply(StatusCode::OK, events(db)?)?),
            Self::Password(None)
            | Self::NewToken(None)
            | Self::Rotate(_, None)
            | Self::Revoke(_, None)
            | Self::NewAccount(None)
            | Self::Change(_, None)
            | Self::Activate(None)
            | Self::NewGroup(None)
            | Self::Group(_, None)
            | Self::DeleteGroup(_, None) => Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
                "La demande est incomplète, ou contient un champ inconnu ou d’un type inattendu.",
                None,
            )),
        }
    }
}

/// Les cases à cocher des formulaires : « 1 » ou rien.
fn flag(value: bool) -> String {
    if value { "1" } else { "" }.to_owned()
}

/// Un refus des règles communes, avec le code que la console sait reconnaître.
fn answer((status, field, message): Refused) -> Reply {
    let code = match status {
        StatusCode::CONFLICT => "conflict",
        StatusCode::NOT_FOUND => "not_found",
        StatusCode::FORBIDDEN => "forbidden",
        _ => "invalid_request",
    };
    error(
        status,
        code,
        &sentence(message),
        (!field.is_empty()).then_some(field),
    )
}

fn invalid(field: &'static str, message: &'static str) -> Reply {
    answer((StatusCode::UNPROCESSABLE_ENTITY, field, message))
}

fn unknown_right() -> Reply {
    invalid("rights", "Droit inconnu ou répété.")
}

fn forbidden() -> Reply {
    answer((StatusCode::FORBIDDEN, "", "Droits insuffisants."))
}

/// Derrière Authentik, tant que la gestion des comptes n’est pas activée, personne n’a de compte.
fn unmanaged() -> Reply {
    answer((
        StatusCode::CONFLICT,
        "",
        "Activez d’abord la gestion des comptes.",
    ))
}

fn done() -> Result<Reply, ErrorBox> {
    Ok(json_reply(StatusCode::OK, json!({}))?)
}

fn rights_list() -> Vec<Value> {
    access::scopes()
        .map(|(key, label, api)| json!({ "key": key, "label": label, "api": api }))
        .collect()
}

fn sign_in_view(db: &Connection, account: &Account, sign_in: &SignIn) -> Result<Value, ErrorBox> {
    let Some(id) = account.id.filter(|_| !account.is_external()) else {
        return Ok(json!({
            "password": "external", "providers": false, "methods": [], "break_glass": false,
            "last_break_glass": false, "link": [], "link_by_password": false,
        }));
    };
    let methods = profile::methods(db, id)?;
    let password = if !methods.password {
        "provider"
    } else if !methods.password_usable(sign_in) {
        "reserved"
    } else {
        "available"
    };
    let mut names: Vec<&str> = methods
        .issuers
        .iter()
        .map(|issuer| sign_in.label_for(issuer))
        .collect();
    if methods.password {
        names.insert(0, "Mot de passe");
    }
    let link: Vec<Value> = if sign_in.enabled() && !methods.last_break_glass {
        sign_in
            .providers()
            .iter()
            .filter(|provider| !methods.issuers.iter().any(|issuer| provider.issued(issuer)))
            .map(|provider| {
                json!({ "name": provider.name, "label": provider.label, "groups": provider.groups })
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(json!({
        "password": password,
        "providers": sign_in.enabled(),
        "methods": names,
        "break_glass": methods.break_glass,
        "last_break_glass": methods.last_break_glass,
        "link": link,
        "link_by_password": methods.password_usable(sign_in),
    }))
}

fn password(
    db: &Connection,
    path: &Path,
    account: &Account,
    body: &Password,
    sessions: &Sessions,
    token: Option<&str>,
) -> Result<Reply, ErrorBox> {
    let outcome = profile::update_password(
        db,
        path,
        account,
        &body.current,
        &body.password,
        &body.confirm,
        sessions,
        token,
    )?;
    Ok(match outcome {
        PasswordChange::Denied => forbidden(),
        PasswordChange::Refused(status, field, message) => answer((status, field, message)),
        PasswordChange::Changed(session) => {
            let signed_out = session.is_none();
            let mut reply = json_reply(StatusCode::OK, json!({ "signed_out": signed_out }))?;
            sessions::set_cookie(&mut reply, session.as_deref().unwrap_or_default());
            reply
        }
    })
}

fn tokens(db: &Connection, account: &Account, all: bool) -> Result<Reply, ErrorBox> {
    let Some(id) = account.id else {
        return Ok(unmanaged());
    };
    if all && !account.admin {
        return Ok(forbidden());
    }
    let mut statement = db.prepare(
        "SELECT t.id,t.name,u.username,t.user_id,t.scopes,
                t.revoked_at IS NOT NULL,t.expires_at<=unixepoch(),
                CASE WHEN t.expires_at<>?3 THEN strftime('%Y-%m-%dT%H:%M:%SZ',t.expires_at,'unixepoch') END,
                strftime('%Y-%m-%dT%H:%M:%SZ',t.revoked_at,'unixepoch'),u.service
         FROM api_tokens t JOIN users u ON u.id=t.user_id
         WHERE t.user_id=?1 OR ?2 ORDER BY t.id DESC",
    )?;
    let listed = statement
        .query_map(params![id, all, access::NO_TOKEN_EXPIRATION], |row| {
            let owner: String = row.get(2)?;
            let state = if row.get(5)? {
                "revoked"
            } else if row.get(6)? {
                "expired"
            } else {
                "active"
            };
            Ok(json!({
                "id": row.get::<_, i64>(0)?.to_string(),
                "name": row.get::<_, String>(1)?,
                "owner": owner.strip_prefix("sso:").unwrap_or(&owner),
                "own": row.get::<_, i64>(3)? == id,
                "service": row.get::<_, bool>(9)?,
                "rights": access::scope_keys(row.get(4)?),
                "state": state,
                "expires_at": row.get::<_, Option<String>>(7)?,
                "revoked_at": row.get::<_, Option<String>>(8)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json_reply(
        StatusCode::OK,
        json!({
            "rights": rights_list(),
            "offered": access::scope_keys(account.token_permissions()),
            "tokens": listed,
        }),
    )?)
}

fn change_token(
    path: &Path,
    account: &Account,
    form: &Form,
    issued: StatusCode,
) -> Result<Reply, ErrorBox> {
    let Some(id) = account.id else {
        return Ok(unmanaged());
    };
    write(path, |tx| {
        let Some(actor) = access::stored_account(tx, id)? else {
            return Ok(forbidden());
        };
        Ok(match access::change_token(tx, &actor, form, false)? {
            Ok(Some((token, secret))) => {
                json_reply(issued, json!({ "id": token.to_string(), "secret": secret }))?
            }
            Ok(None) => json_reply(StatusCode::OK, json!({}))?,
            Err(refusal) => answer(refusal),
        })
    })
}

fn apply(
    path: &Path,
    account: &Account,
    sign_in: &SignIn,
    form: &Form,
    hash: Option<String>,
) -> Result<Reply, ErrorBox> {
    write(path, |tx| {
        match access::change_account(tx, account, form, hash, sign_in)? {
            Some(refusal) => Ok(answer(refusal)),
            None => done(),
        }
    })
}

fn create(
    path: &Path,
    account: &Account,
    sign_in: &SignIn,
    body: &NewAccount,
) -> Result<Reply, ErrorBox> {
    let Some(rights) = access::rights(&body.rights) else {
        return Ok(unknown_right());
    };
    if account.is_external() && !body.code.is_empty() {
        return Ok(invalid(
            "code",
            "Les comptes Authentik n’ont pas de code de liaison.",
        ));
    }
    let hash = match access::password_hash(account, &body.password)? {
        Ok(hash) => hash,
        Err(refusal) => return Ok(answer(refusal)),
    };
    let form = Form::of(
        [
            ("action", "create".to_owned()),
            ("username", body.username.clone()),
            ("admin", flag(body.admin)),
            ("code", body.code.clone()),
            ("service", flag(body.service)),
        ],
        rights,
        Vec::new(),
    );
    apply(path, account, sign_in, &form, hash)
}

fn change(
    path: &Path,
    account: &Account,
    sign_in: &SignIn,
    id: i64,
    body: &AccountChange,
) -> Result<Reply, ErrorBox> {
    if account.is_external() && !(body.code.is_empty() && body.unlink.is_empty()) {
        return Ok(invalid(
            "code",
            "Les comptes Authentik n’ont pas d’identité à lier.",
        ));
    }
    let Some(unlink) = body
        .unlink
        .iter()
        .map(|identity| row_id(identity))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(invalid("unlink", "Identité inconnue."));
    };
    let rights = match &body.rights {
        Some(keys) => match access::rights(keys) {
            Some(rights) => Some(rights),
            None => return Ok(unknown_right()),
        },
        None => None,
    };
    let hash = match access::password_hash(account, &body.password)? {
        Ok(hash) => hash,
        Err(refusal) => return Ok(answer(refusal)),
    };
    write(path, |tx| {
        let current = tx
            .query_row(
                "SELECT is_admin,enabled,permissions FROM users
                 WHERE id=?1 AND (external=?2 OR service=1)",
                params![id, account.is_external()],
                |row| {
                    Ok((
                        row.get::<_, bool>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((admin, enabled, permissions)) = current else {
            return Ok(answer((StatusCode::NOT_FOUND, "", "Compte introuvable.")));
        };
        let form = Form::of(
            [
                ("action", "update".to_owned()),
                ("id", id.to_string()),
                ("admin", flag(body.admin.unwrap_or(admin))),
                ("enabled", flag(body.enabled.unwrap_or(enabled))),
                ("code", body.code.clone()),
            ],
            rights.unwrap_or(permissions),
            unlink,
        );
        match access::change_account(tx, account, &form, hash, sign_in)? {
            Some(refusal) => Ok(answer(refusal)),
            None => done(),
        }
    })
}

fn accounts(db: &Connection, account: &Account, sign_in: &SignIn) -> Result<Value, ErrorBox> {
    let managed = account.id.is_some();
    let external = account.is_external();
    let mut listed = Vec::new();
    if managed {
        let mut statement = db.prepare(&format!(
            "SELECT u.id,u.username,u.is_admin,u.enabled,u.permissions,
                    COALESCE(u.managed_password_hash,u.password_hash) LIKE '$2%',{},u.service
             FROM users u WHERE u.external=?1 OR u.service=1 ORDER BY u.username",
            access::BREAK_GLASS
        ))?;
        let mut linked =
            db.prepare("SELECT id,issuer FROM user_identities WHERE user_id=?1 ORDER BY id")?;
        let mut rows = statement.query([external])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let name: String = row.get(1)?;
            let identities = linked
                .query_map([id], |identity| {
                    Ok((identity.get::<_, i64>(0)?, identity.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut by_groups = false;
            let mut shown = Vec::new();
            for (identity, issuer) in &identities {
                let received = if sign_in.reads_groups(issuer) {
                    by_groups = true;
                    Some(groups::received(db, *identity)?)
                } else {
                    None
                };
                shown.push(json!({
                    "id": identity.to_string(),
                    "label": sign_in.label_for(issuer),
                    "groups": received,
                }));
            }
            listed.push(json!({
                "id": id.to_string(),
                "username": name.strip_prefix("sso:").filter(|_| external).unwrap_or(&name),
                "admin": row.get::<_, bool>(2)?,
                "enabled": row.get::<_, bool>(3)?,
                "current": account.id == Some(id),
                "rights": access::scope_keys(row.get(4)?),
                "password": !external && row.get::<_, bool>(5)?,
                "break_glass": row.get::<_, bool>(6)?,
                "by_groups": !external && by_groups,
                "service": row.get::<_, bool>(7)?,
                "identities": shown,
            }));
        }
    }
    let group_providers: Vec<Value> = sign_in
        .group_providers()
        .filter(|_| managed && !external)
        .map(|(provider, _)| json!({ "name": provider.name, "label": provider.label }))
        .collect();
    let mut mappings = Vec::new();
    if !group_providers.is_empty() {
        for mapping in groups::mappings(db)? {
            mappings.push(json!({
                "id": mapping.id.to_string(),
                "provider": sign_in.label_for(&mapping.issuer),
                "name": mapping.name,
                "admin": mapping.admin,
                "rights": access::scope_keys(mapping.permissions),
            }));
        }
    }
    Ok(json!({
        "managed": managed,
        "external": external,
        "providers": sign_in.enabled(),
        "rights": rights_list(),
        "accounts": listed,
        "group_providers": group_providers,
        "groups": mappings,
    }))
}

fn events(db: &Connection) -> Result<Value, ErrorBox> {
    let mut statement = db.prepare(
        "SELECT strftime('%Y-%m-%dT%H:%M:%SZ',created_at,'unixepoch'),actor,operation,target
         FROM access_events ORDER BY id DESC LIMIT 30",
    )?;
    let events = statement
        .query_map([], |row| {
            Ok(json!({
                "at": row.get::<_, String>(0)?,
                "actor": row.get::<_, String>(1)?,
                "operation": row.get::<_, String>(2)?,
                "target": row.get::<_, String>(3)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({ "events": events }))
}
