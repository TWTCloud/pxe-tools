// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    admin::escape,
    groups,
    oidc::{self, SignIn},
    plain,
    setup::redirect,
    ui::ConsoleSection,
    ErrorBox, Reply,
};
use crate::connect;
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fmt::Write, path::Path};

pub(super) const USERS: &str = "/admin/access/users";
pub(super) const TOKENS: &str = "/admin/access/tokens";
pub(super) const PERSONAL_TOKENS: &str = "/admin/profile/tokens";

// Keep the existing NOT NULL timestamp and expiration comparisons for unlimited tokens.
pub(super) const NO_TOKEN_EXPIRATION: i64 = i64::MAX;
const TOKEN_VALIDITIES: &[(&str, &str, i64)] = &[
    ("24h", "24 heures", 1),
    ("7d", "7 jours", 7),
    ("30d", "30 jours (recommandé)", 30),
    ("90d", "90 jours", 90),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Permission {
    DevicesRead = 0,
    DevicesEdit = 1,
    DevicesDelete = 2,
    Power = 3,
    Deploy = 4,
    Disks = 5,
    Wipe = 6,
    Ansible = 7,
    ActivityRead = 8,
    ActivityClose = 9,
    JobsRead = 10,
    PresetsRead = 12,
    PresetsEdit = 13,
    ImagesRead = 14,
    ImagesEdit = 15,
    SettingsRead = 16,
    SettingsEdit = 17,
    Logs = 18,
    RemoteRead = 19,
    RemoteAdd = 20,
    ApplicationsRead = 21,
    ApplicationsWrite = 22,
    ApplicationsAccess = 23,
    Admin = 62,
}

use Permission::*;
const SCOPES: &[(Permission, &str, &str, bool)] = &[
    (DevicesRead, "devices.read", "Consulter l’inventaire", true),
    (
        DevicesEdit,
        "devices.write",
        "Ajouter ou modifier des appareils",
        true,
    ),
    (
        DevicesDelete,
        "devices.delete",
        "Supprimer des appareils",
        false,
    ),
    (
        Power,
        "devices.power",
        "Commander l’alimentation et le démarrage",
        true,
    ),
    (
        Deploy,
        "deployments.write",
        "Programmer les installations",
        true,
    ),
    (
        Disks,
        "disks.diagnose",
        "Programmer des diagnostics non destructifs",
        false,
    ),
    (
        Wipe,
        "disks.wipe",
        "Effacer des disques et lancer des diagnostics en écriture",
        false,
    ),
    (
        Ansible,
        "ansible.run",
        "Exécuter des opérations Ansible",
        true,
    ),
    (
        RemoteRead,
        "remote_hosts.read",
        "Consulter les serveurs distants",
        true,
    ),
    (
        RemoteAdd,
        "remote_hosts.write",
        "Ajouter des serveurs distants",
        true,
    ),
    (
        ApplicationsRead,
        "applications.read",
        "Consulter les applications",
        true,
    ),
    (
        ApplicationsWrite,
        "applications.write",
        "Installer, mettre à jour et sauvegarder les applications",
        true,
    ),
    (
        ApplicationsAccess,
        "applications.access",
        "Remettre ou réinitialiser l’accès aux applications",
        true,
    ),
    (
        ActivityRead,
        "activity.read",
        "Consulter l’activité et les installations",
        true,
    ),
    (
        ActivityClose,
        "activity.close",
        "Clôturer le suivi des opérations",
        false,
    ),
    (JobsRead, "jobs.read", "Consulter l’état des tâches", true),
    (
        PresetsRead,
        "presets.read",
        "Lister les modèles d’installation",
        true,
    ),
    (
        PresetsEdit,
        "presets.write",
        "Consulter les données et gérer les modèles",
        false,
    ),
    (ImagesRead, "images.read", "Consulter les images PXE", true),
    (ImagesEdit, "images.write", "Gérer les images PXE", false),
    (
        SettingsRead,
        "settings.read",
        "Consulter les paramètres généraux",
        false,
    ),
    (
        SettingsEdit,
        "settings.write",
        "Modifier les paramètres généraux",
        false,
    ),
    (Logs, "logs.read", "Consulter les journaux détaillés", false),
];

impl Permission {
    fn bit(self) -> i64 {
        1 << self as u8
    }

    pub(super) fn key(self) -> &'static str {
        SCOPES
            .iter()
            .find(|(scope, ..)| *scope == self)
            .map_or("admin", |(_, key, ..)| key)
    }
}

/// Chaque droit avec sa clé, son libellé et la possibilité de le donner à un jeton.
pub(super) fn scopes() -> impl Iterator<Item = (&'static str, &'static str, bool)> {
    SCOPES.iter().map(|&(_, key, label, api)| (key, label, api))
}

pub(super) fn scope_keys(mask: i64) -> Vec<&'static str> {
    SCOPES
        .iter()
        .filter(|(scope, ..)| mask & scope.bit() != 0)
        .map(|(_, key, ..)| *key)
        .collect()
}

/// `None` pour une clé inconnue ou répétée.
pub(super) fn rights(keys: &[String]) -> Option<i64> {
    keys.iter().try_fold(0, |mask, key| {
        let (scope, ..) = SCOPES.iter().find(|(_, code, ..)| *code == key.as_str())?;
        (mask & scope.bit() == 0).then_some(mask | scope.bit())
    })
}

#[derive(Clone)]
pub(super) struct Account {
    pub(super) id: Option<i64>,
    pub(super) username: String,
    pub(super) admin: bool,
    external: bool,
    permissions: i64,
}

impl Account {
    pub(super) fn allows(&self, permission: Permission) -> bool {
        self.admin || (permission != Admin && self.permissions & permission.bit() != 0)
    }

    pub(super) fn is_external(&self) -> bool {
        self.external
    }

    /// Le nom qui désigne ce compte au journal des accès.
    pub(super) fn recorded_name(&self) -> String {
        if self.external {
            format!("sso:{}", self.username)
        } else {
            self.username.clone()
        }
    }

    pub(super) fn permission_keys(&self) -> Vec<&'static str> {
        SCOPES
            .iter()
            .filter(|(scope, ..)| self.allows(*scope))
            .map(|(_, key, ..)| *key)
            .collect()
    }

    pub(super) fn token_permissions(&self) -> i64 {
        if self.admin {
            api_rights()
        } else {
            self.permissions & api_rights()
        }
    }
}

/// Les droits qu’un jeton peut recevoir.
fn api_rights() -> i64 {
    SCOPES
        .iter()
        .filter(|(_, _, _, api)| *api)
        .fold(0, |bits, (scope, ..)| bits | scope.bit())
}

fn read_account(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    let name: String = row.get(1)?;
    let external: bool = row.get(4)?;
    Ok(Account {
        id: Some(row.get(0)?),
        username: if external {
            name.strip_prefix("sso:").unwrap_or(&name).to_owned()
        } else {
            name
        },
        admin: row.get(2)?,
        permissions: row.get(3)?,
        external,
    })
}

pub(super) fn stored_account(db: &Connection, id: i64) -> rusqlite::Result<Option<Account>> {
    db.query_row(
        "SELECT id,username,is_admin,permissions,external FROM users WHERE id=?1 AND enabled=1",
        [id],
        read_account,
    )
    .optional()
}

/// Un compte de service actif : celui d’un programme, qui ne se connecte jamais.
fn service_account(db: &Connection, id: i64) -> rusqlite::Result<Option<Account>> {
    db.query_row(
        "SELECT id,username,is_admin,permissions,external FROM users
         WHERE id=?1 AND service=1 AND enabled=1",
        [id],
        read_account,
    )
    .optional()
}

pub(super) fn account(
    db: &Connection,
    username: &str,
    external: bool,
) -> rusqlite::Result<Option<Account>> {
    if !external {
        return db
            .query_row(
                "SELECT id,username,is_admin,permissions,external FROM users
             WHERE username=?1 AND external=0 AND enabled=1 AND service=0",
                [username],
                read_account,
            )
            .optional();
    }
    let account = db
        .query_row(
            "SELECT id,username,is_admin,permissions,external FROM users
         WHERE username=?1 COLLATE BINARY AND external=1 AND enabled=1",
            [format!("sso:{username}")],
            read_account,
        )
        .optional()?;
    if account.is_some() || sso_managed(db)? {
        return Ok(account);
    }
    // Existing proxy deployments keep their policy until an authenticated
    // operator activates account management and becomes its first administrator.
    Ok(Some(Account {
        id: None,
        username: username.to_owned(),
        admin: true,
        external: true,
        permissions: 0,
    }))
}

fn sso_managed(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE external=1)",
        [],
        |row| row.get(0),
    )
}

/// A break-glass account: an active local administrator with a password and no linked identity.
/// It still signs in when the identity provider is down, and when `AUTH_LOCAL_ENABLED=false`
/// keeps password sign-in for it alone. The console always keeps one.
pub(super) const BREAK_GLASS: &str = "u.is_admin=1 AND u.enabled=1 AND u.external=0
    AND COALESCE(u.managed_password_hash,u.password_hash) LIKE '$2%'
    AND NOT EXISTS(SELECT 1 FROM user_identities i WHERE i.user_id=u.id)";

pub(super) fn break_glass_exists(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM users u WHERE {BREAK_GLASS})"),
        [],
        |row| row.get(0),
    )
}

/// Whether `id` is the only break-glass account left.
pub(super) fn last_break_glass(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM users u WHERE u.id=?1 AND {BREAK_GLASS})
               AND NOT EXISTS(SELECT 1 FROM users u WHERE u.id<>?1 AND {BREAK_GLASS})"
        ),
        [id],
        |row| row.get(0),
    )
}

pub(super) fn record(
    db: &Connection,
    actor: &Account,
    action: &str,
    target: &str,
) -> rusqlite::Result<()> {
    record_as(db, &actor.recorded_name(), action, target)
}

pub(super) fn record_as(
    db: &Connection,
    actor: &str,
    action: &str,
    target: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO access_events(actor,operation,target) VALUES(?1,?2,?3)",
        params![actor, action, target],
    )?;
    Ok(())
}

/// Les derniers accès, avec leur part pour les actions de l’API et des serveurs distants : un
/// programme actif ne chasse pas les changements de comptes, de droits et de jetons de l’écran.
pub(super) const RECENT_EVENTS: &str = "access_events WHERE id IN (
      SELECT * FROM (SELECT id FROM access_events WHERE operation NOT LIKE 'api.%' AND operation NOT LIKE 'remote.%' ORDER BY id DESC LIMIT 30)
      UNION ALL
      SELECT * FROM (SELECT id FROM access_events WHERE operation LIKE 'api.%' OR operation LIKE 'remote.%' ORDER BY id DESC LIMIT 30))
    ORDER BY id DESC";

fn token_hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// Un jeton valide : son compte, réduit aux droits du jeton, et ce qui le désigne au journal.
pub(super) struct Bearer {
    pub(super) account: Account,
    pub(super) token: i64,
    name: String,
}

impl Bearer {
    /// `target` ne contient jamais de texte reçu de l’appelant.
    pub(super) fn record(
        &self,
        db: &Connection,
        operation: &str,
        target: &str,
    ) -> rusqlite::Result<()> {
        let trace = format!("{target}, jeton n° {} « {} »", self.token, self.name);
        record(db, &self.account, operation, &trace)
    }
}

pub(super) fn bearer(db: &Connection, token: &str) -> rusqlite::Result<Option<Bearer>> {
    let Some(value) = token.strip_prefix("pxe_") else {
        return Ok(None);
    };
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(None);
    }
    db.query_row(
        "SELECT u.id,u.username,u.is_admin,u.permissions,u.external,t.scopes,t.id,t.name
         FROM api_tokens t JOIN users u ON u.id=t.user_id
         WHERE t.secret_hash=?1 AND t.revoked_at IS NULL AND t.expires_at>unixepoch() AND u.enabled=1",
        [token_hash(token).as_slice()],
        |row| {
            let owner = read_account(row)?;
            let stored: i64 = row.get(5)?;
            Ok(Bearer {
                account: Account {
                    admin: false,
                    permissions: stored & owner.token_permissions(),
                    ..owner
                },
                token: row.get(6)?,
                name: row.get(7)?,
            })
        },
    ).optional()
}

#[derive(Default)]
pub(super) struct Form {
    fields: HashMap<String, String>,
    rights: i64,
    unlink: Vec<i64>,
}

impl Form {
    pub(super) fn of(
        fields: impl IntoIterator<Item = (&'static str, String)>,
        rights: i64,
        unlink: Vec<i64>,
    ) -> Self {
        Self {
            fields: fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
            rights,
            unlink,
        }
    }

    fn parse(body: &[u8], extra: &[&str]) -> Option<Self> {
        let mut form = Self::default();
        for (key, value) in form_urlencoded::parse(body) {
            if key == "scope" {
                let (scope, ..) = SCOPES.iter().find(|(_, code, ..)| *code == value)?;
                if form.rights & scope.bit() != 0 {
                    return None;
                }
                form.rights |= scope.bit();
            } else if key == "unlink" && extra.contains(&"unlink") {
                let identity = value.parse().ok().filter(|id: &i64| *id > 0)?;
                if form.unlink.contains(&identity) {
                    return None;
                }
                form.unlink.push(identity);
            } else if (!matches!(
                key.as_ref(),
                "action" | "id" | "username" | "password" | "admin" | "enabled" | "name" | "days"
            ) && !extra.contains(&key.as_ref()))
                || form
                    .fields
                    .insert(key.into_owned(), value.into_owned())
                    .is_some()
            {
                return None;
            }
        }
        Some(form)
    }

    fn get(&self, key: &str) -> &str {
        self.fields.get(key).map_or("", String::as_str)
    }

    fn id(&self) -> Option<i64> {
        self.get("id").parse().ok().filter(|id| *id > 0)
    }
}

/// Un refus, commun aux pages et à l’API : statut, champ en cause (vide s’il n’y en a pas un), message.
pub(super) type Refused = (StatusCode, &'static str, &'static str);

fn invalid(field: &'static str, message: &'static str) -> Refused {
    (StatusCode::UNPROCESSABLE_ENTITY, field, message)
}

fn taken(field: &'static str, message: &'static str) -> Refused {
    (StatusCode::CONFLICT, field, message)
}

fn bad(message: &'static str) -> Reply {
    plain(StatusCode::UNPROCESSABLE_ENTITY, message)
}

pub(super) fn denied() -> Reply {
    plain(StatusCode::FORBIDDEN, "Droits insuffisants\n")
}

/// Ce qu’un compte de service n’a jamais : de quoi se connecter, le rôle administrateur, un droit
/// fermé à l’API.
fn service_refusal(form: &Form, administrator: bool, password: bool) -> Option<Refused> {
    if password {
        return Some(invalid("password", "Un compte de service n’a pas de mot de passe\n"));
    }
    if administrator {
        return Some(invalid("admin", "Un compte de service ne peut pas être administrateur\n"));
    }
    if !form.get("code").trim().is_empty() || !form.unlink.is_empty() {
        return Some(invalid("code", "Un compte de service n’a pas d’identité à lier\n"));
    }
    (form.rights & !api_rights() != 0).then(|| {
        invalid("rights", "Un compte de service ne reçoit que des droits ouverts à l’API\n")
    })
}

pub(super) fn users(
    db: &Connection,
    path: &Path,
    actor: &Account,
    form: Option<&[u8]>,
    sign_in: &SignIn,
) -> Result<Reply, ErrorBox> {
    if !actor.admin {
        return Ok(denied());
    }
    let Some(body) = form else {
        return users_page(db, actor, sign_in);
    };
    let extra: &[&str] = if actor.external {
        &["service"]
    } else {
        &["code", "unlink", "provider", "group", "delete", "service"]
    };
    let Some(form) = Form::parse(body, extra) else {
        return Ok(bad("Formulaire de compte invalide\n"));
    };
    let hash = match password_hash(actor, form.get("password"))? {
        Ok(hash) => hash,
        Err((status, _, message)) => return Ok(plain(status, message)),
    };
    let mut write = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = write.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let outcome = change_account(&tx, actor, &form, hash, sign_in)?;
    if let Some((status, _, message)) = outcome {
        return Ok(plain(status, message));
    }
    tx.commit()?;
    Ok(redirect(StatusCode::SEE_OTHER, USERS))
}

/// Calculé avant la transaction, qui n’a pas à attendre bcrypt. Vide : pas de nouveau mot de passe.
pub(super) fn password_hash(
    actor: &Account,
    password: &str,
) -> Result<Result<Option<String>, Refused>, ErrorBox> {
    if password.is_empty() {
        return Ok(Ok(None));
    }
    if actor.external || !(12..=72).contains(&password.len()) || password.contains('\0') {
        return Ok(Err(invalid(
            "password",
            "Le mot de passe doit compter entre 12 et 72 octets UTF-8\n",
        )));
    }
    Ok(Ok(Some(bcrypt::hash(password, bcrypt::DEFAULT_COST)?)))
}

/// Applique une action de compte ou de groupe dans la transaction ouverte. Un refus impose de ne
/// pas la valider.
pub(super) fn change_account(
    tx: &Connection,
    actor: &Account,
    form: &Form,
    hash: Option<String>,
    sign_in: &SignIn,
) -> Result<Option<Refused>, ErrorBox> {
    let action = form.get("action");
    if actor.id.is_none() {
        if action != "activate" || !actor.external || sso_managed(tx)? {
            return Ok(Some(taken("", "Actualisez la gestion des comptes Authentik\n")));
        }
        tx.execute(
            "INSERT INTO users(username,password_hash,is_admin,external)
                    VALUES(?1,'!',1,1)",
            [format!("sso:{}", actor.username)],
        )?;
        record(tx, actor, "authentik.activate", &actor.username)?;
        return Ok(None);
    }
    let Some(current) = stored_account(tx, actor.id.unwrap())?.filter(|user| user.admin) else {
        return Ok(Some((StatusCode::FORBIDDEN, "", "Droits insuffisants\n")));
    };
    let administrator = form.get("admin") == "1";
    let had_break_glass = break_glass_exists(tx)?;
    match action {
        "create" => {
            let username = form.get("username");
            let service = match form.get("service") {
                "" => false,
                "1" => true,
                _ => return Ok(Some(invalid("service", "Type de compte invalide\n"))),
            };
            if service {
                if let Some(refusal) = service_refusal(form, administrator, hash.is_some()) {
                    return Ok(Some(refusal));
                }
            }
            // Un compte de service n’est jamais une identité du proxy, même derrière Authentik.
            let external = current.external && !service;
            let valid = !username.is_empty()
                && username.len() <= 256
                && username.trim() == username
                && if external {
                    !username
                        .bytes()
                        .any(|byte| byte.is_ascii_control() || byte == b',')
                } else {
                    username.len() <= 64
                        && username
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                };
            // Without a password, the account signs in through a provider only.
            let passwordless = !external && !service && hash.is_none() && !sign_in.enabled();
            if !valid || passwordless {
                let field = if valid { "password" } else { "username" };
                return Ok(Some(invalid(field, "Identifiant ou mot de passe invalide\n")));
            }
            let name = if external {
                format!("sso:{username}")
            } else {
                username.to_owned()
            };
            if tx.execute(
                // Old servers ignore roles. Use a separate credential
                // column so they cannot authenticate a managed account.
                "INSERT INTO users(username,password_hash,managed_password_hash,is_admin,permissions,external,service)
                 VALUES(?1,'!',?2,?3,?4,?5,?6) ON CONFLICT(username) DO NOTHING",
                params![name, hash, administrator, form.rights, external, service],
            )? != 1
            {
                return Ok(Some(taken("username", "Identifiant déjà utilisé\n")));
            }
            let created = tx.last_insert_rowid();
            // Derrière Authentik, une personne et un service peuvent porter le même nom.
            let kind = if service { " · compte de service" } else { "" };
            record(tx, &current, "account.create", &format!("{username}{kind}"))?;
            if let Some(refusal) = link_code(tx, &current, created, username, form.get("code"))? {
                return Ok(Some(refusal));
            }
            groups::apply(tx, created, sign_in)?;
        }
        "update" => {
            let Some(id) = form.id() else {
                return Ok(Some(invalid("", "Compte invalide\n")));
            };
            let target = tx
                .query_row(
                    "SELECT username,is_admin,enabled,service FROM users
                     WHERE id=?1 AND (external=?2 OR service=1)",
                    params![id, current.external],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, bool>(1)?,
                            row.get::<_, bool>(2)?,
                            row.get::<_, bool>(3)?,
                        ))
                    },
                )
                .optional()?;
            let Some((name, was_admin, was_enabled, service)) = target else {
                return Ok(Some((StatusCode::NOT_FOUND, "", "Compte introuvable\n")));
            };
            if service {
                if let Some(refusal) = service_refusal(form, administrator, hash.is_some()) {
                    return Ok(Some(refusal));
                }
            }
            let enabled = form.get("enabled") == "1";
            if was_admin && was_enabled && (!administrator || !enabled) {
                let another: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE external=?1 AND is_admin=1 AND enabled=1 AND id<>?2)",
                    params![current.external, id], |row| row.get(0),
                )?;
                if !another {
                    return Ok(Some(taken("", "Conservez au moins un administrateur actif\n")));
                }
            }
            // An administrator inherits every scope. The disabled rights
            // fields are omitted from the browser's form submission.
            tx.execute(
                "UPDATE users SET is_admin=?2,enabled=?3,
                   permissions=CASE WHEN ?2 THEN permissions ELSE ?4 END,
                   managed_password_hash=COALESCE(?5,managed_password_hash,password_hash),password_hash='!',
                   session_epoch=session_epoch+CASE WHEN NOT ?3 OR ?5 IS NOT NULL THEN 1 ELSE 0 END
                 WHERE id=?1",
                params![id, administrator, enabled, form.rights, hash],
            )?;
            record(tx, &current, "account.update", &name)?;
            for identity in &form.unlink {
                let Some(issuer) = tx
                    .query_row(
                        "DELETE FROM user_identities WHERE id=?1 AND user_id=?2 RETURNING issuer",
                        params![identity, id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                else {
                    return Ok(Some(taken("unlink", "Identité introuvable. Actualisez la page.\n")));
                };
                record(tx, &current, "identity.unlink", &format!("{name} · {issuer}"))?;
            }
            if !form.unlink.is_empty() {
                // Sessions opened through the removed identity end with it.
                tx.execute("UPDATE users SET session_epoch=session_epoch+1 WHERE id=?1", [id])?;
            }
            if let Some(refusal) = link_code(tx, &current, id, &name, form.get("code"))? {
                return Ok(Some(refusal));
            }
            // The rights of an account managed by groups come from them, whatever the form
            // says, and only then are its tokens narrowed.
            groups::apply(tx, id, sign_in)?;
            if !enabled || hash.is_some() {
                tx.execute("UPDATE api_tokens SET revoked_at=unixepoch() WHERE user_id=?1 AND revoked_at IS NULL", [id])?;
            } else {
                narrow_tokens(tx, id)?;
            }
        }
        "group-create" | "group-update" => {
            if actor.external {
                return Ok(Some((StatusCode::FORBIDDEN, "", "Droits insuffisants\n")));
            }
            if let Some(refusal) = save_group(tx, &current, form, sign_in)? {
                return Ok(Some(refusal));
            }
        }
        _ => return Ok(Some(invalid("", "Action de compte inconnue\n"))),
    }
    if had_break_glass && !break_glass_exists(tx)? {
        return Ok(Some(taken(
            "",
            "Conservez au moins un compte de secours : un administrateur actif, avec mot de passe et sans identité liée\n",
        )));
    }
    Ok(None)
}

/// Links the identity designated by a code that a refused person received.
fn link_code(
    tx: &Connection,
    actor: &Account,
    id: i64,
    name: &str,
    code: &str,
) -> Result<Option<Refused>, ErrorBox> {
    if code.trim().is_empty() {
        return Ok(None);
    }
    let Some((issuer, subject)) = oidc::redeem(tx, code)? else {
        return Ok(Some(invalid("code", "Code de liaison invalide ou expiré\n")));
    };
    if oidc::link(tx, id, &issuer, &subject)? == oidc::Link::LinkedElsewhere {
        return Ok(Some(taken("code", "Cette identité est déjà liée à un autre compte\n")));
    }
    record(tx, actor, "identity.link", &format!("{name} · {issuer}"))?;
    Ok(None)
}

/// Narrows the scopes of the account's tokens to its rights, for good: a right taken away does
/// not come back to a token when it is given again. A token left with no scope is revoked.
pub(super) fn narrow_tokens(db: &Connection, id: i64) -> rusqlite::Result<()> {
    let mask = stored_account(db, id)?.map_or(0, |account| account.token_permissions());
    db.execute(
        "UPDATE api_tokens SET revoked_at=unixepoch() WHERE user_id=?1
                AND revoked_at IS NULL AND (scopes & ?2)=0",
        params![id, mask],
    )?;
    db.execute(
        "UPDATE api_tokens SET scopes=scopes & ?2 WHERE user_id=?1 AND revoked_at IS NULL",
        params![id, mask],
    )?;
    Ok(())
}

/// Creates, changes or deletes the rights given to a provider's group, then recalculates every
/// account managed by groups.
fn save_group(
    tx: &Connection,
    actor: &Account,
    form: &Form,
    sign_in: &SignIn,
) -> Result<Option<Refused>, ErrorBox> {
    let administrator = form.get("admin") == "1";
    let (label, name, operation) = if form.get("action") == "group-create" {
        let name = form.get("group");
        if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
            return Ok(Some(invalid("group", "Nom de groupe invalide\n")));
        }
        let Some((provider, issuer)) = sign_in
            .group_providers()
            .find(|(provider, _)| provider.name == form.get("provider"))
        else {
            return Ok(Some(invalid("provider", "Ce fournisseur ne transmet pas de groupes\n")));
        };
        if !administrator && form.rights == 0 {
            return Ok(Some(invalid("rights", "Choisissez le rôle administrateur ou au moins un droit\n")));
        }
        if tx.execute(
            "INSERT INTO group_rights(issuer,name,is_admin,permissions) VALUES(?1,?2,?3,?4)
             ON CONFLICT(issuer,name) DO NOTHING",
            params![issuer, name, administrator, form.rights],
        )? != 1
        {
            return Ok(Some(taken("group", "Ce groupe a déjà des droits : modifiez-les\n")));
        }
        (provider.label.clone(), name.to_owned(), "group.create")
    } else {
        let Some(id) = form.id() else {
            return Ok(Some(invalid("", "Groupe invalide\n")));
        };
        let deleting = form.get("delete") == "1";
        if !deleting && !administrator && form.rights == 0 {
            return Ok(Some(invalid("rights", "Choisissez le rôle administrateur ou au moins un droit\n")));
        }
        let changed = if deleting {
            tx.query_row(
                "DELETE FROM group_rights WHERE id=?1 RETURNING issuer,name",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
        } else {
            tx.query_row(
                "UPDATE group_rights SET is_admin=?2,permissions=?3 WHERE id=?1 RETURNING issuer,name",
                params![id, administrator, form.rights],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
        }
        .optional()?;
        let Some((issuer, name)) = changed else {
            return Ok(Some(taken("", "Groupe introuvable. Actualisez la page.\n")));
        };
        let operation = if deleting { "group.delete" } else { "group.update" };
        (sign_in.label_for(&issuer).to_owned(), name, operation)
    };
    record(tx, actor, operation, &format!("{label} · {name}"))?;
    groups::apply_all(tx, sign_in)?;
    Ok(None)
}

/// The rights of an account or a group, in words.
fn rights_summary(admin: bool, permissions: i64) -> String {
    if admin {
        return "Administrateur".into();
    }
    let labels: Vec<&str> = SCOPES
        .iter()
        .filter(|(scope, ..)| permissions & scope.bit() != 0)
        .map(|(_, _, label, _)| *label)
        .collect();
    if labels.is_empty() {
        "Aucun droit".into()
    } else {
        labels.join(", ")
    }
}

fn token_expiration(db: &Connection, form: &Form) -> rusqlite::Result<Option<i64>> {
    let now: i64 = db.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
    let days = match form.get("validity") {
        "" => form
            .get("days")
            .parse()
            .ok()
            .filter(|days| (1..=365).contains(days)),
        "never" => return Ok(Some(NO_TOKEN_EXPIRATION)),
        "custom" => {
            let local = form.get("expires_at");
            if local.len() != 16 || !local.is_ascii() {
                return Ok(None);
            }
            // The browser supplies the selected date's UTC offset, including daylight
            // saving time. Without JavaScript the form labels the input as UTC.
            let offset = match form.get("expiry_offset") {
                "" => 0,
                value => match value.parse::<i64>() {
                    Ok(value) if (-840..=840).contains(&value) => value,
                    _ => return Ok(None),
                },
            };
            let timestamp: Option<i64> = db.query_row(
                "SELECT CASE WHEN strftime('%Y-%m-%dT%H:%M',?1,'+0 seconds')=?1
                         THEN unixepoch(?1) END",
                [local],
                |row| row.get(0),
            )?;
            return Ok(timestamp
                .map(|seconds| seconds - offset * 60)
                .filter(|seconds| *seconds > now && *seconds <= 253_402_300_799));
        }
        value => TOKEN_VALIDITIES
            .iter()
            .find(|(key, ..)| *key == value)
            .map(|(_, _, days)| *days),
    };
    Ok(days.map(|days| now + days * 86_400))
}

pub(super) fn tokens(
    db: &Connection,
    path: &Path,
    actor: &Account,
    form: Option<&[u8]>,
    personal: bool,
) -> Result<Reply, ErrorBox> {
    let Some(id) = actor.id else {
        return Ok(redirect(StatusCode::SEE_OTHER, USERS));
    };
    let route = if personal { PERSONAL_TOKENS } else { TOKENS };
    let section = if personal || !actor.admin {
        ConsoleSection::Tokens
    } else {
        ConsoleSection::Accounts
    };
    let Some(body) = form else {
        return tokens_page(db, actor, route, section, None);
    };
    let Some(form) = Form::parse(body, &["validity", "expires_at", "expiry_offset", "account"])
    else {
        return Ok(bad("Formulaire de jeton invalide\n"));
    };
    let mut write = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = write.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(actor) = stored_account(&tx, id)? else {
        return Ok(denied());
    };
    let outcome = change_token(&tx, &actor, &form, personal)?;
    let issued = match outcome {
        Ok(issued) => issued,
        Err((StatusCode::UNPROCESSABLE_ENTITY, _, message)) if form.get("action") == "create" => {
            drop(tx);
            let mut response = tokens_page(db, &actor, route, section, Some((&form, message)))?;
            *response.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
            return Ok(response);
        }
        Err((status, _, message)) => return Ok(plain(status, message)),
    };
    tx.commit()?;
    let Some((_, secret)) = issued else {
        return Ok(redirect(StatusCode::SEE_OTHER, route));
    };
    Ok(super::ui::page(
        section,
        "Nouveau secret d’API",
        &format!(
            r#"<nav class="page-links" aria-label="Retour"><a class="back-link" href="{route}">{}Retour à la liste des jetons</a></nav>
<section class="panel panel--form form-stack"><p>Copiez ce secret maintenant. Il est affiché une seule fois.</p><div class="field">
<label for="token-secret">Jeton d’API</label><textarea id="token-secret" rows="3" readonly>{secret}</textarea></div>
</section>"#,
            super::ui::icon(super::ui::ARROW_LEFT),
        ),
    ))
}

/// Crée, renouvelle ou révoque un jeton dans la transaction ouverte. Rend le jeton et son secret
/// quand il y en a un nouveau : la base n’en garde que l’empreinte.
pub(super) fn change_token(
    tx: &Connection,
    actor: &Account,
    form: &Form,
    personal: bool,
) -> Result<Result<Option<(i64, String)>, Refused>, ErrorBox> {
    let action = form.get("action");
    if action == "revoke" {
        let Some(token) = form.id() else {
            return Ok(Err(invalid("", "Jeton invalide\n")));
        };
        let owner = tx
            .query_row(
                "UPDATE api_tokens SET revoked_at=unixepoch() WHERE id=?1 AND revoked_at IS NULL
                           AND (user_id=?2 OR ?3) RETURNING user_id",
                params![token, actor.id, actor.admin && !personal],
                |row| row.get(0),
            )
            .optional()?;
        let Some(owner) = owner else {
            return Ok(Err((StatusCode::NOT_FOUND, "", "Jeton introuvable\n")));
        };
        let service = service_account(tx, owner)?;
        record(tx, actor, "token.revoke", &token_target(token, service.as_ref()))?;
        return Ok(Ok(None));
    }
    // Un compte de service ne se connecte pas : un administrateur crée ses jetons. Il ne peut pas en
    // créer au nom d’une autre personne.
    let service = match form.get("account") {
        "" => None,
        id => {
            let id = id.parse().unwrap_or_default();
            match service_account(tx, id)?.filter(|_| actor.admin && !personal) {
                Some(service) => Some(service),
                None => {
                    return Ok(Err(invalid("account", "Choisissez un compte de service actif\n")))
                }
            }
        }
    };
    let owner = service.as_ref().unwrap_or(actor);
    let allowed = form.rights != 0 && form.rights & !owner.token_permissions() == 0;
    let name = form.get("name").trim();
    let expiration = if action == "create" {
        let deadline = token_expiration(tx, form)?;
        if !allowed {
            return Ok(Err(invalid(
                "rights",
                if service.is_some() {
                    "Cochez au moins un droit d’API parmi ceux du compte de service."
                } else {
                    "Cochez au moins un droit d’API parmi ceux dont votre compte dispose."
                },
            )));
        }
        if name.is_empty() || name.len() > 100 || name.chars().any(char::is_control) {
            return Ok(Err(invalid("name", "Saisissez un nom court pour identifier le jeton.")));
        }
        if deadline.is_none() {
            return Ok(Err(invalid(
                "expires_at",
                "Choisissez une durée valide ou indiquez une date et une heure d’expiration futures.",
            )));
        }
        deadline
    } else {
        if !allowed {
            return Ok(Err(invalid("rights", "Choisissez des droits d’API dont vous disposez\n")));
        }
        None
    };
    let secret = format!("pxe_{}", crate::random_hex::<32>()?);
    let fingerprint = token_hash(&secret);
    let token = match action {
        "create" => {
            tx.execute(
                "INSERT INTO api_tokens(user_id,name,secret_hash,scopes,expires_at)
                        VALUES(?1,?2,?3,?4,?5)",
                params![owner.id, name, fingerprint.as_slice(), form.rights, expiration],
            )?;
            tx.last_insert_rowid()
        }
        "rotate" => {
            let Some(token) = form.id() else {
                return Ok(Err(invalid("", "Jeton invalide\n")));
            };
            if tx.execute("UPDATE api_tokens SET secret_hash=?3,scopes=?4,rotated_at=unixepoch()
                           WHERE id=?1 AND user_id=?2 AND revoked_at IS NULL AND expires_at>unixepoch()",
                params![token,owner.id,fingerprint.as_slice(),form.rights])? != 1 {
                return Ok(Err((StatusCode::NOT_FOUND, "", "Jeton introuvable ou expiré\n")));
            }
            token
        }
        _ => return Ok(Err(invalid("", "Action de jeton inconnue\n"))),
    };
    record(
        tx,
        actor,
        if action == "create" {
            "token.create"
        } else {
            "token.rotate"
        },
        &token_target(token, service.as_ref()),
    )?;
    Ok(Ok(Some((token, secret))))
}

/// Le jeton tel que le journal le nomme, avec le service qui l’utilise.
fn token_target(token: i64, service: Option<&Account>) -> String {
    match service {
        Some(service) => format!("{token} · {}", service.username),
        None => token.to_string(),
    }
}

fn checkboxes(
    html: &mut String,
    offered: i64,
    selected: i64,
    account_admin: Option<bool>,
) -> std::fmt::Result {
    let attributes = match account_admin {
        Some(true) => " data-account-rights disabled",
        Some(false) => " data-account-rights",
        None => "",
    };
    let inherited = account_admin == Some(true);
    write!(
        html,
        r#"<fieldset class="permission-fields"{attributes}><legend>Droits</legend>"#
    )?;
    if account_admin.is_some() {
        html.push_str(r#"<p class="permission-inheritance">Le rôle administrateur donne tous les droits. Décochez « Administrateur » pour choisir les droits individuellement.</p>"#);
    }
    for (scope, code, label, _) in SCOPES {
        if offered & scope.bit() == 0 {
            continue;
        }
        let assigned = selected & scope.bit() != 0;
        let fallback = if inherited && assigned {
            " data-assigned"
        } else {
            ""
        };
        let checked = if inherited || assigned {
            " checked"
        } else {
            ""
        };
        write!(
            html,
            r#"<label class="check-label"><input type="checkbox" name="scope" value="{code}"{fallback}{checked}> {label}</label>"#
        )?;
    }
    html.push_str("</fieldset>");
    Ok(())
}

fn account_dialog(
    html: &mut String,
    id: &str,
    account: Option<&str>,
    fields: &str,
) -> std::fmt::Result {
    let (title, action, submit) = if account.is_some() {
        ("Modifier le compte", "update", "Enregistrer")
    } else {
        ("Ajouter un compte", "create", "Créer le compte")
    };
    dialog(html, id, (title, account), action, submit, fields)
}

/// A dialog of Comptes et droits: `heading` is its title and the name it is about.
fn dialog(
    html: &mut String,
    id: &str,
    (title, account): (&str, Option<&str>),
    action: &str,
    submit: &str,
    fields: &str,
) -> std::fmt::Result {
    write!(
        html,
        r##"<dialog class="account-dialog" id="{id}" aria-labelledby="{id}-title">
<form method="post" action="{USERS}">
<input type="hidden" name="action" value="{action}">
<header class="account-dialog-header"><h2 id="{id}-title" tabindex="-1" autofocus>{title}</h2>"##
    )?;
    if let Some(account) = account {
        html.push_str(r#"<p class="muted">"#);
        escape(html, account);
        html.push_str("</p>");
    }
    write!(
        html,
        r##"</header><div class="account-dialog-body form-stack">
<p class="account-dialog-error" role="alert" tabindex="-1" hidden></p>
{fields}</div>
<footer class="account-dialog-actions"><a class="button button--quiet" href="#accounts-list" data-account-close>Annuler</a>
<button type="submit">{submit}</button></footer></form></dialog>"##
    )
}

/// What the account dialog shows instead of the rights fields of an account managed by groups.
fn group_rights_notice(
    fields: &mut String,
    db: &Connection,
    linked: &[(i64, String)],
    admin: bool,
    permissions: i64,
    sign_in: &SignIn,
) -> Result<(), ErrorBox> {
    fields.push_str(r#"<fieldset class="group-rights-notice"><legend>Droits</legend><p>Les droits de ce compte viennent de ses groupes, recalculés à chaque connexion par le fournisseur : modifiez-les dans « Groupes des fournisseurs ».</p><p><strong>"#);
    escape(fields, &rights_summary(admin, permissions));
    fields.push_str("</strong></p>");
    for (identity, issuer) in linked.iter().filter(|(_, issuer)| sign_in.reads_groups(issuer)) {
        let received = groups::received(db, *identity)?;
        fields.push_str(r#"<p class="muted">Groupes reçus de "#);
        escape(fields, sign_in.label_for(issuer));
        fields.push_str(" : ");
        if received.is_empty() {
            fields.push_str("aucun");
        } else {
            for (index, group) in received.iter().enumerate() {
                if index > 0 {
                    fields.push_str(", ");
                }
                fields.push_str("<code>");
                escape(fields, group);
                fields.push_str("</code>");
            }
        }
        fields.push_str(".</p>");
    }
    fields.push_str("</fieldset>");
    Ok(())
}

/// The rights given to the groups of providers that pass them on.
fn group_section(
    html: &mut String,
    db: &Connection,
    offered: i64,
    sign_in: &SignIn,
) -> Result<(), ErrorBox> {
    let providers: Vec<_> = sign_in.group_providers().collect();
    if providers.is_empty() {
        return Ok(());
    }
    html.push_str(r##"<h2 id="group-rights">Groupes des fournisseurs</h2>
<p>Les membres d’un groupe reçoivent ses droits à leur connexion par le fournisseur. Le nom se compare à l’identique, casse comprise : copiez-le depuis « Groupes reçus » dans la fiche d’un compte. Les comptes de secours ne sont jamais concernés.</p>
<div class="accounts-toolbar"><a class="button" href="#add-group" aria-haspopup="dialog" data-account-open>Donner des droits à un groupe</a></div>"##);
    let mut fields = String::new();
    if let [(provider, _)] = providers.as_slice() {
        write!(fields, r#"<input type="hidden" name="provider" value="{}">"#, provider.name)?;
    } else {
        fields.push_str(r#"<div class="field"><label for="group-provider">Fournisseur</label><select id="group-provider" name="provider" required>"#);
        for (provider, _) in &providers {
            write!(fields, r#"<option value="{}">"#, provider.name)?;
            escape(&mut fields, &provider.label);
            fields.push_str("</option>");
        }
        fields.push_str("</select></div>");
    }
    fields.push_str(r#"<div class="field"><label for="group-name">Groupe</label><input id="group-name" name="group" required maxlength="512" autocomplete="off" spellcheck="false" aria-describedby="group-name-help"><small id="group-name-help">Tel que le fournisseur l’envoie, par exemple <code>/pxe/operateurs</code> pour un chemin Keycloak.</small></div>
<label class="check-label"><input type="checkbox" name="admin" value="1"> Administrateur</label>"#);
    checkboxes(&mut fields, offered, 0, Some(false))?;
    let mut dialogs = String::new();
    dialog(
        &mut dialogs,
        "add-group",
        ("Donner des droits à un groupe", None),
        "group-create",
        "Enregistrer",
        &fields,
    )?;
    html.push_str(r#"<ul class="accounts-list" aria-label="Groupes des fournisseurs">"#);
    let mappings = groups::mappings(db)?;
    if mappings.is_empty() {
        html.push_str(r#"<li class="account-row account-row--group"><span class="muted">Aucun groupe n’a de droits : les comptes gérés par groupes n’en ont aucun.</span></li>"#);
    }
    for mapping in mappings {
        let id = mapping.id;
        let label = sign_in.label_for(&mapping.issuer);
        write!(html, r#"<li class="account-row account-row--group"><div class="account-identity"><strong id="group-name-{id}"><code>"#)?;
        escape(html, &mapping.name);
        html.push_str(r#"</code></strong><span class="muted">"#);
        escape(html, label);
        html.push_str(" · ");
        escape(html, &rights_summary(mapping.admin, mapping.permissions));
        write!(
            html,
            r##"</span></div><a class="button button--quiet" href="#edit-group-{id}" aria-haspopup="dialog" aria-labelledby="group-edit-{id} group-name-{id}" id="group-edit-{id}" data-account-open>Modifier</a></li>"##
        )?;
        let admin = if mapping.admin { " checked" } else { "" };
        fields.clear();
        write!(
            fields,
            r#"<input type="hidden" name="id" value="{id}">
<label class="check-label"><input type="checkbox" name="admin" value="1"{admin}> Administrateur</label>"#
        )?;
        checkboxes(&mut fields, offered, mapping.permissions, Some(mapping.admin))?;
        fields.push_str(r#"<label class="check-label"><input type="checkbox" name="delete" value="1"> Retirer les droits de ce groupe</label>"#);
        let heading = format!("{} · {label}", mapping.name);
        dialog(
            &mut dialogs,
            &format!("edit-group-{id}"),
            ("Droits du groupe", Some(&heading)),
            "group-update",
            "Enregistrer",
            &fields,
        )?;
    }
    html.push_str("</ul>");
    html.push_str(&dialogs);
    Ok(())
}

fn users_page(db: &Connection, actor: &Account, sign_in: &SignIn) -> Result<Reply, ErrorBox> {
    let mut html = String::new();
    if actor.id.is_none() {
        write!(
            html,
            r#"<section class="panel panel--form"><p>L’activation associe les identités Authentik à des comptes explicites. Votre compte devient le premier administrateur. Ajoutez ensuite les identités à autoriser.</p>
<form method="post" action="{USERS}"><button name="action" value="activate">Activer la gestion des comptes Authentik</button></form></section>"#
        )?;
        return Ok(super::ui::page(
            ConsoleSection::Accounts,
            "Comptes et droits",
            &html,
        ));
    }
    let offered = SCOPES
        .iter()
        .fold(0, |bits, (scope, ..)| bits | scope.bit());
    let username_label = if actor.external {
        "Identifiant Authentik"
    } else {
        "Identifiant"
    };
    write!(
        html,
        r##"<div class="accounts-toolbar">
<a class="button" href="#add-account" aria-haspopup="dialog" data-account-open>Ajouter un compte</a>
<a class="button button--quiet" href="#add-service" aria-haspopup="dialog" data-account-open>Ajouter un compte de service</a>
<a href="{TOKENS}">Jetons de tous les comptes</a>
</div><ul class="accounts-list" id="accounts-list" aria-label="Comptes">"##
    )?;
    let mut fields = String::new();
    write!(
        fields,
        r#"<div class="field"><label for="new-account">{username_label}</label><input id="new-account" name="username" required maxlength="256" autocomplete="off"></div>"#
    )?;
    if !actor.external && sign_in.enabled() {
        fields.push_str(r#"<div class="field"><label for="new-password">Mot de passe initial (facultatif)</label><input id="new-password" type="password" name="password" minlength="12" maxlength="72" autocomplete="new-password" aria-describedby="new-password-help"><small id="new-password-help">12 caractères minimum. Laissez vide pour un compte qui se connecte seulement par un fournisseur d’identité.</small></div>
<div class="field"><label for="new-code">Code de liaison (facultatif)</label><input id="new-code" name="code" maxlength="20" autocomplete="off" autocapitalize="characters" spellcheck="false" aria-describedby="new-code-help"><small id="new-code-help">Code affiché à la personne quand son fournisseur d’identité l’a authentifiée sans compte TWT Deploy.</small></div>"#);
    } else if !actor.external {
        fields.push_str(r#"<div class="field"><label for="new-password">Mot de passe initial</label><input id="new-password" type="password" name="password" minlength="12" maxlength="72" autocomplete="new-password" required><small>12 caractères minimum.</small></div>"#);
    }
    fields.push_str(r#"<label class="check-label"><input type="checkbox" name="admin" value="1"> Administrateur</label>"#);
    checkboxes(&mut fields, offered, 0, Some(false))?;
    let mut dialogs = String::new();
    account_dialog(&mut dialogs, "add-account", None, &fields)?;
    fields.clear();
    fields.push_str(r#"<p>Pour un programme : il utilise seulement l’API et ne peut pas se connecter à la console. Ses jetons restent valables au départ de la personne qui les a créés.</p>
<input type="hidden" name="service" value="1">
<div class="field"><label for="new-service">Nom du service</label><input id="new-service" name="username" required maxlength="64" autocomplete="off" spellcheck="false" aria-describedby="new-service-help"><small id="new-service-help">Lettres sans accent, chiffres, point, tiret et trait de soulignement.</small></div>"#);
    checkboxes(&mut fields, api_rights(), 0, None)?;
    dialog(
        &mut dialogs,
        "add-service",
        ("Ajouter un compte de service", None),
        "create",
        "Créer le compte",
        &fields,
    )?;
    let mut identities: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    let managed_by_groups = |linked: &[(i64, String)]| {
        linked
            .iter()
            .any(|(_, issuer)| sign_in.reads_groups(issuer))
    };
    let mut linked = db.prepare("SELECT user_id,id,issuer FROM user_identities ORDER BY id")?;
    let mut linked = linked.query([])?;
    while let Some(row) = linked.next()? {
        identities
            .entry(row.get(0)?)
            .or_default()
            .push((row.get(1)?, row.get(2)?));
    }
    let mut rows = db.prepare(&format!(
        "SELECT u.id,u.username,u.is_admin,u.enabled,u.permissions,
                COALESCE(u.managed_password_hash,u.password_hash) LIKE '$2%',{BREAK_GLASS},u.service
         FROM users u WHERE u.external=?1 OR u.service=1 ORDER BY u.username"
    ))?;
    let mut rows = rows.query([actor.external])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        let name = if actor.external {
            name.strip_prefix("sso:").unwrap_or(&name)
        } else {
            &name
        };
        let is_admin: bool = row.get(2)?;
        let admin = if is_admin { " checked" } else { "" };
        let active: bool = row.get(3)?;
        let enabled = if active { " checked" } else { "" };
        let (status, tone) = if active {
            ("Actif", " status-badge--success")
        } else {
            ("Désactivé", "")
        };
        let service: bool = row.get(7)?;
        let role = if service {
            "Compte de service · API seulement"
        } else if is_admin {
            "Administrateur"
        } else {
            "Accès personnalisé"
        };
        let linked = identities.remove(&id).unwrap_or_default();
        let mut methods = String::new();
        if !actor.external && !service {
            let has_password: bool = row.get(5)?;
            let mut names: Vec<&str> = linked.iter().map(|(_, issuer)| sign_in.label_for(issuer)).collect();
            if has_password {
                names.insert(0, "mot de passe");
            }
            methods.push_str(" · ");
            if names.is_empty() {
                methods.push_str("aucun moyen de connexion");
            } else {
                escape(&mut methods, &names.join(", "));
            }
            if row.get::<_, bool>(6)? {
                methods.push_str(" · compte de secours");
            }
            if managed_by_groups(&linked) {
                methods.push_str(" · droits par groupes");
            }
        }
        let dialog_id = format!("edit-account-{id}");
        write!(
            html,
            r#"<li class="account-row"><div class="account-identity"><strong id="account-name-{id}">"#
        )?;
        escape(&mut html, name);
        write!(
            html,
            r##"</strong><span class="muted">{role}{methods}</span></div>
<span class="status-badge{tone}">{status}</span>
<a class="button button--quiet" href="#{dialog_id}" aria-haspopup="dialog" aria-labelledby="account-edit-{id} account-name-{id}" id="account-edit-{id}" data-account-open>Modifier</a></li>"##
        )?;
        let managed = !actor.external && managed_by_groups(&linked);
        fields.clear();
        write!(
            fields,
            r#"<input type="hidden" name="id" value="{id}">
<label class="check-label"><input type="checkbox" name="enabled" value="1"{enabled}> Compte actif</label>"#
        )?;
        if !managed && !service {
            write!(
                fields,
                r#"<label class="check-label"><input type="checkbox" name="admin" value="1"{admin}> Administrateur</label>"#
            )?;
        }
        if !actor.external && !service {
            write!(
                fields,
                r#"<div class="field"><label for="account-password-{id}">Nouveau mot de passe (facultatif)</label><input id="account-password-{id}" type="password" name="password" minlength="12" maxlength="72" autocomplete="new-password"></div>"#
            )?;
        }
        if !actor.external && !service && (sign_in.enabled() || !linked.is_empty()) {
            fields.push_str(r#"<fieldset class="permission-fields"><legend>Fournisseurs d’identité</legend>"#);
            for (identity, issuer) in &linked {
                write!(
                    fields,
                    r#"<label class="check-label"><input type="checkbox" name="unlink" value="{identity}"> Délier "#
                )?;
                escape(&mut fields, sign_in.label_for(issuer));
                fields.push_str("</label>");
            }
            if sign_in.enabled() {
                write!(
                    fields,
                    r#"<div class="field"><label for="account-code-{id}">Code de liaison</label><input id="account-code-{id}" name="code" maxlength="20" autocomplete="off" autocapitalize="characters" spellcheck="false" aria-describedby="account-code-help-{id}"><small id="account-code-help-{id}">Code affiché à la personne quand son fournisseur d’identité l’a authentifiée sans compte TWT Deploy.</small></div>"#
                )?;
            }
            fields.push_str("</fieldset>");
        }
        if managed {
            group_rights_notice(&mut fields, db, &linked, is_admin, row.get(4)?, sign_in)?;
        } else if service {
            checkboxes(&mut fields, api_rights(), row.get(4)?, None)?;
        } else {
            checkboxes(&mut fields, offered, row.get(4)?, Some(is_admin))?;
        }
        account_dialog(&mut dialogs, &dialog_id, Some(name), &fields)?;
    }
    html.push_str("</ul>");
    html.push_str(&dialogs);
    if !actor.external {
        group_section(&mut html, db, offered, sign_in)?;
    }
    let mut events = db.prepare(&format!(
        "SELECT datetime(created_at,'unixepoch'),actor,operation,target FROM {RECENT_EVENTS}"
    ))?;
    let mut events = events.query([])?;
    html.push_str(r#"<h2>Journal des accès</h2><div class="table-region"><table><thead><tr><th>Date (UTC)</th><th>Compte</th><th>Action</th><th>Cible</th></tr></thead><tbody>"#);
    while let Some(row) = events.next()? {
        html.push_str("<tr>");
        for col in 0..4 {
            html.push_str("<td>");
            escape(&mut html, &row.get::<_, String>(col)?);
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div>");
    Ok(super::ui::page(
        ConsoleSection::Accounts,
        "Comptes et droits",
        &html,
    ))
}

fn token_dialog(
    html: &mut String,
    route: &str,
    offered: i64,
    services: &[(i64, String)],
    draft: Option<(&Form, &str)>,
) -> std::fmt::Result {
    let reopen = if draft.is_some() {
        " data-dialog-reopen"
    } else {
        ""
    };
    write!(
        html,
        r#"<dialog class="account-dialog" id="create-api-token" aria-labelledby="create-api-token-title"{reopen}>
<form method="post" action="{route}" data-token-create>
<input type="hidden" name="action" value="create">
<header class="account-dialog-header"><h2 id="create-api-token-title" tabindex="-1" autofocus>Créer un jeton d’API</h2></header>
<div class="account-dialog-body form-stack">"#,
    )?;
    if let Some((_, error)) = draft {
        html.push_str(r#"<p class="account-dialog-error" role="alert" tabindex="-1">"#);
        escape(html, error);
        html.push_str("</p>");
    }
    let get = |key| draft.map_or("", |(form, _)| form.get(key));
    if !services.is_empty() {
        html.push_str(r#"<div class="field"><label for="token-account">Compte</label><select id="token-account" name="account" aria-describedby="token-account-help"><option value="">Mon compte</option>"#);
        for (id, name) in services {
            let selected = if get("account") == id.to_string() { " selected" } else { "" };
            write!(html, r#"<option value="{id}"{selected}>"#)?;
            escape(html, name);
            html.push_str("</option>");
        }
        html.push_str(r#"</select><small id="token-account-help">Le jeton d’un compte de service ne reçoit que les droits de ce compte. Pour le remplacer sans coupure, créez le nouveau, mettez-le en place, puis révoquez l’ancien.</small></div>"#);
    }
    html.push_str(r#"<div class="field"><label for="token-name">Nom du jeton</label>
<input id="token-name" name="name" maxlength="100" required placeholder="Ex. suivi du parc" value=""#);
    escape(html, get("name"));
    html.push_str(r#""></div><div class="token-expiration form-stack">
<div class="field"><label for="token-validity">Validité</label><select id="token-validity" name="validity" data-token-validity>"#);
    let validity = get("validity");
    let validity = if matches!(validity, "never" | "custom")
        || TOKEN_VALIDITIES
            .iter()
            .any(|(value, ..)| *value == validity)
    {
        validity
    } else {
        "30d"
    };
    for (value, label) in TOKEN_VALIDITIES
        .iter()
        .map(|&(value, label, _)| (value, label))
        .chain([
            ("never", "Sans expiration"),
            ("custom", "Date et heure personnalisées"),
        ])
    {
        let selected = if value == validity { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )?;
    }
    html.push_str(r#"</select></div>
<div class="field token-custom-expiry"><label for="token-expires-at">Date et heure d’expiration</label>
<input type="datetime-local" id="token-expires-at" name="expires_at" aria-describedby="token-expiry-timezone" max="9999-12-31T23:59" value=""#);
    escape(html, get("expires_at"));
    html.push_str(r#""><small id="token-expiry-timezone">Heure UTC. Choisissez une date et une heure futures.</small>
<input type="hidden" name="expiry_offset"></div></div>"#);
    checkboxes(
        html,
        offered,
        draft.map_or(0, |(form, _)| form.rights),
        None,
    )?;
    write!(
        html,
        r#"</div><footer class="account-dialog-actions"><a class="button button--quiet" href="{route}" data-form-close>Annuler</a>
<button type="submit">Créer le jeton</button></footer></form></dialog>"#,
    )
}

fn tokens_page(
    db: &Connection,
    actor: &Account,
    route: &str,
    section: ConsoleSection,
    draft: Option<(&Form, &str)>,
) -> Result<Reply, ErrorBox> {
    let personal = route == PERSONAL_TOKENS;
    let back = if personal || !actor.admin {
        (super::profile::ROUTE, "Retour au profil")
    } else {
        (USERS, "Retour aux comptes")
    };
    let mut html = format!(
        r#"<div class="token-toolbar"><nav aria-label="Retour"><a class="back-link" href="{}">{}{}</a></nav>"#,
        back.0,
        super::ui::icon(super::ui::ARROW_LEFT),
        back.1,
    );
    let offered = actor.token_permissions();
    if offered != 0 {
        write!(
            html,
            r##"<a class="button" href="#create-api-token" aria-haspopup="dialog" data-form-open>{}Créer un jeton</a>"##,
            super::ui::icon("M12 5v14M5 12h14"),
        )?;
    }
    html.push_str(r#"</div><p class="token-intro">Donnez à un outil l’accès à l’API avec les droits dont il a besoin.</p>"#);
    let mut rows = db.prepare(
        "SELECT t.id,t.name,t.user_id,u.username,t.scopes,
                strftime('%d/%m/%Y à %H:%M',COALESCE(t.revoked_at,t.expires_at),'unixepoch'),
                t.expires_at<=unixepoch(),t.revoked_at IS NOT NULL,t.expires_at
         FROM api_tokens t JOIN users u ON u.id=t.user_id
         WHERE t.user_id=?1 OR ?2 ORDER BY t.id DESC",
    )?;
    let mut rows = rows.query(params![actor.id, actor.admin && !personal])?;
    let mut found = false;
    while let Some(row) = rows.next()? {
        if !found {
            html.push_str(r#"<ul class="token-list" role="list" aria-label="Jetons d’API">"#);
            found = true;
        }
        let id: i64 = row.get(0)?;
        let own = Some(row.get::<_, i64>(2)?) == actor.id;
        let revoked: bool = row.get(7)?;
        let expired: bool = row.get(6)?;
        let (tone, status) = if revoked {
            ("neutral", "Révoqué")
        } else if expired {
            ("warning", "Expiré")
        } else {
            ("success", "Actif")
        };
        let rights = row.get::<_, i64>(4)?;
        html.push_str(
            r#"<li><details class="token-row"><summary><span class="token-identity"><strong>"#,
        );
        escape(&mut html, &row.get::<_, String>(1)?);
        html.push_str(r#"</strong><span class="record-meta">"#);
        if !own {
            escape(&mut html, &row.get::<_, String>(3)?);
            html.push_str(" · ");
        }
        if !revoked && row.get::<_, i64>(8)? == NO_TOKEN_EXPIRATION {
            html.push_str("Sans expiration");
        } else if let Some(date) = row.get::<_, Option<String>>(5)? {
            let label = if revoked {
                "Révoqué le "
            } else if expired {
                "Expiré le "
            } else {
                "Expire le "
            };
            html.push_str(label);
            escape(&mut html, &date);
            html.push_str(" UTC");
        } else {
            html.push_str("Date d’expiration indisponible");
        }
        html.push_str("</span></span>");
        super::ui::status_badge(&mut html, tone, status);
        html.push_str(
            r#"</summary><div class="token-row-body form-stack"><h2>Droits de ce jeton</h2><ul>"#,
        );
        for (scope, _, label, _) in SCOPES {
            if rights & scope.bit() != 0 {
                write!(html, "<li>{label}</li>")?;
            }
        }
        html.push_str("</ul>");
        if own && !revoked && !expired && offered != 0 {
            write!(
                html,
                r#"<form class="form-stack permission-form" method="post" action="{route}">
<input type="hidden" name="id" value="{id}"><p>La rotation invalide le secret précédent. Elle applique les droits sélectionnés et conserve la validité du jeton.</p>"#,
            )?;
            checkboxes(&mut html, offered, rights, None)?;
            html.push_str(r#"<div class="form-actions"><button class="button--quiet" name="action" value="rotate">Renouveler le secret</button></div></form>"#);
        }
        if !revoked && !expired {
            write!(
                html,
                r#"<form class="permission-form" method="post" action="{route}"><input type="hidden" name="id" value="{id}">
<button class="button--danger" name="action" value="revoke">Révoquer le jeton</button></form>"#,
            )?;
        }
        html.push_str("</div></details></li>");
    }
    if found {
        html.push_str("</ul>");
    } else {
        html.push_str(if offered == 0 {
            r#"<p class="panel panel--form">Votre compte ne dispose d’aucun droit d’API. Demandez un accès à votre administrateur.</p>"#
        } else {
            r#"<div class="panel table-empty"><strong>Aucun jeton d’API</strong></div>"#
        });
    }
    if offered != 0 {
        let services = if actor.admin && !personal {
            db.prepare("SELECT id,username FROM users WHERE service=1 AND enabled=1 ORDER BY username")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        token_dialog(&mut html, route, offered, &services, draft)?;
    } else if let Some((_, message)) = draft {
        html.push_str(r#"<p class="account-dialog-error" role="alert">"#);
        escape(&mut html, message);
        html.push_str("</p>");
    }
    Ok(super::ui::page(
        section,
        if personal {
            "Mes jetons d’API"
        } else {
            "Jetons d’API"
        },
        &html,
    ))
}
