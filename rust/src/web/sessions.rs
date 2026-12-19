// SPDX-License-Identifier: LGPL-3.0-only

use super::{access, oidc::SignIn, plain, setup::redirect, single, ui, ErrorBox, Reply};
use hyper::{
    header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CACHE_CONTROL, COOKIE, SET_COOKIE},
    StatusCode,
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const NAME: &str = "__Host-pxe-session";
pub(super) const ROUTE: &str = "/admin/session";
pub(super) const IDLE_KEY: &str = "session_idle_minutes";
pub(super) const MAX_MINUTES: i64 = 8 * 60;
const LIFETIME: i64 = MAX_MINUTES * 60;
// Keep the expired cookie available to explain the sign-out. The server still rejects it at the deadline.
const COOKIE_AGE: i64 = 24 * 60 * 60;

#[derive(Clone)]
pub(super) struct Sessions {
    path: PathBuf,
    activity: Arc<Mutex<()>>,
}

#[derive(Deserialize, Serialize)]
struct Session {
    user: String,
    fingerprint: String,
    expires: i64,
    #[serde(default)]
    epoch: i64,
    #[serde(default = "default_idle_minutes")]
    idle_minutes: i64,
}

pub(super) enum SessionAccess {
    Active { user: String, remaining: i64 },
    Ended(Expiry),
    Invalid,
}

#[derive(Clone, Copy)]
pub(super) enum Expiry {
    Idle,
    Lifetime,
}

impl Expiry {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "idle" => Some(Self::Idle),
            "expired" => Some(Self::Lifetime),
            _ => None,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Lifetime => "expired",
        }
    }

    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Idle => "Vous avez été déconnecté après une période d’inactivité. Reconnectez-vous pour continuer.",
            Self::Lifetime => "Votre session a atteint sa durée maximale. Reconnectez-vous pour continuer.",
        }
    }
}

fn default_idle_minutes() -> i64 {
    MAX_MINUTES
}

pub(super) fn parse_idle_minutes(value: &str) -> Option<i64> {
    value
        .parse()
        .ok()
        .filter(|minutes| (1..=MAX_MINUTES).contains(minutes))
}

pub(super) fn idle_minutes(db: &Connection) -> rusqlite::Result<i64> {
    Ok(parse_idle_minutes(&crate::setting(db, IDLE_KEY)?).unwrap_or_else(default_idle_minutes))
}

impl Sessions {
    pub(super) fn from_environment() -> Self {
        Self {
            path: std::env::var_os("PXE_SESSION_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| "/var/lib/pxe-tools/sessions".into()),
            activity: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn at(path: PathBuf) -> Self {
        Self {
            path,
            activity: Arc::default(),
        }
    }

    fn directory(&self) -> Result<&Path, ErrorBox> {
        if !self.path.is_absolute() {
            return Err("Invalid session directory".into());
        }
        let info = fs::symlink_metadata(&self.path)?;
        // geteuid has no pointer arguments and reads the process identity.
        if !info.is_dir() || info.mode() & 0o077 != 0 || info.uid() != unsafe { libc::geteuid() } {
            return Err("Unprotected session directory".into());
        }
        Ok(&self.path)
    }

    pub(super) fn issue(
        &self,
        user: String,
        password_hash: &str,
        epoch: i64,
        idle_minutes: i64,
        obsolete: Option<&str>,
    ) -> Result<String, ErrorBox> {
        let dir = self.directory()?;
        let token = crate::random_token()?;
        let session = Session {
            user,
            fingerprint: digest(password_hash),
            expires: crate::now() + LIFETIME,
            epoch,
            idle_minutes,
        };
        let stored = dir.join(format!("rust-{}", digest(&token)));
        let bytes = serde_json::to_vec(&session)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&stored)?;
        if let Err(error) = output.write_all(&bytes).and_then(|()| output.sync_all()) {
            let _ = fs::remove_file(&stored);
            return Err(error.into());
        }
        if let Some(token) = obsolete {
            if let Err(error) = self.remove(token) {
                let _ = fs::remove_file(&stored);
                return Err(error);
            }
        }
        self.sweep(dir);
        Ok(token)
    }

    pub(super) fn check(
        &self,
        db: &Connection,
        token: &str,
        activity: bool,
    ) -> Result<SessionAccess, ErrorBox> {
        let Some((file, session)) = self.read(token)? else {
            return Ok(SessionAccess::Invalid);
        };
        if !credential(db, &session.user)?.is_some_and(|(hash, epoch)| {
            epoch == session.epoch && digest(&hash) == session.fingerprint
        }) {
            return Ok(SessionAccess::Invalid);
        }
        // Check and touch under the same lock so a concurrent poll cannot observe an expired session
        // between a successful activity check and its timestamp update.
        let _activity = self
            .activity
            .lock()
            .map_err(|_| "Session activity unavailable")?;
        let now = SystemTime::now();
        let seconds = now.duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let modified = file
            .metadata()?
            .modified()?
            .duration_since(UNIX_EPOCH)?
            .as_secs() as i64;
        let timeout = session.idle_minutes.clamp(1, MAX_MINUTES) * 60;
        let idle_at = modified.min(seconds) + timeout;
        let deadline = idle_at.min(session.expires);
        if deadline <= seconds {
            let reason = if idle_at <= session.expires {
                Expiry::Idle
            } else {
                Expiry::Lifetime
            };
            return Ok(SessionAccess::Ended(reason));
        }
        let deadline = if activity {
            file.set_modified(now)?;
            (seconds + timeout).min(session.expires)
        } else {
            deadline
        };
        Ok(SessionAccess::Active {
            user: session.user,
            remaining: deadline - seconds,
        })
    }

    fn read(&self, token: &str) -> Result<Option<(File, Session)>, ErrorBox> {
        let dir = self.directory()?;
        let path = dir.join(format!("rust-{}", digest(token)));
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
        else {
            return Ok(None);
        };
        let info = file.metadata()?;
        if !info.is_file() || info.len() > 4096 || info.nlink() != 1 || info.mode() & 0o077 != 0 {
            return Ok(None);
        }
        let session: Session = serde_json::from_reader((&file).take(4097))?;
        Ok(Some((file, session)))
    }

    pub(super) fn remove(&self, token: &str) -> Result<(), ErrorBox> {
        let path = self.directory()?.join(format!("rust-{}", digest(token)));
        match fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn sweep(&self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name
                .to_str()
                .and_then(|name| name.strip_prefix("rust-"))
                .is_some_and(|name| {
                    name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            {
                continue;
            }
            if fs::symlink_metadata(entry.path()).is_ok_and(|info| {
                info.is_file()
                    && info
                        .modified()
                        .ok()
                        .and_then(|time| time.elapsed().ok())
                        .is_some_and(|duration| duration.as_secs() as i64 >= COOKIE_AGE)
            }) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn digest(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The credential a password sign-in checks: every local account's, or only a break-glass
/// account's when `AUTH_LOCAL_ENABLED=false`.
pub(super) fn password_credential(
    db: &Connection,
    user: &str,
    local_enabled: bool,
) -> rusqlite::Result<Option<(String, i64)>> {
    if local_enabled {
        return credential(db, user);
    }
    db.query_row(
        &format!(
            "SELECT COALESCE(u.managed_password_hash,u.password_hash),u.session_epoch FROM users u
             WHERE u.username=?1 AND {}",
            access::BREAK_GLASS
        ),
        [user],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

pub(super) fn credential(db: &Connection, user: &str) -> rusqlite::Result<Option<(String, i64)>> {
    db.query_row(
        "SELECT COALESCE(managed_password_hash,password_hash),session_epoch FROM users
         WHERE username=?1 AND enabled=1 AND external=0",
        [user],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

pub(super) fn token(headers: &HeaderMap) -> Option<String> {
    token_named(headers, NAME)
}

pub(super) fn token_named(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut tokens = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter_map(|(key, value)| (key == name).then_some(value));
    let value = tokens.next()?;
    (tokens.next().is_none()
        && value.len() == 32
        && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then(|| value.to_owned())
}

pub(super) fn cookie(token: &str, next: &str) -> Reply {
    let mut ret = redirect(StatusCode::SEE_OTHER, next);
    set_cookie(&mut ret, token);
    ret
}

pub(super) fn set_cookie(reply: &mut Reply, token: &str) {
    let age = if token.is_empty() { 0 } else { COOKIE_AGE };
    let value = format!("{NAME}={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={age}");
    reply
        .headers_mut()
        .insert(SET_COOKIE, value.parse().expect("valid session cookie"));
}

pub(super) fn local_next(next: &str) -> &str {
    let decoded = percent_encoding::percent_decode_str(next).decode_utf8();
    if next.is_ascii()
        && next.starts_with('/')
        && decoded.is_ok_and(|path| {
            path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains('\\')
                && !path
                    .bytes()
                    .any(|byte| byte.is_ascii_control() || byte == b' ')
        })
    {
        next
    } else {
        "/admin/"
    }
}

fn browser_fetch(headers: &HeaderMap) -> bool {
    single(headers, "x-pxe-console-request") == Some("1")
        || matches!(
            single(headers, "sec-fetch-mode"),
            Some("cors" | "same-origin" | "no-cors")
        )
}

pub(super) fn browser_request(headers: &HeaderMap) -> bool {
    browser_fetch(headers) || single(headers, "sec-fetch-mode") == Some("navigate")
}

pub(super) fn user_navigation(headers: &HeaderMap) -> bool {
    single(headers, "sec-fetch-mode") == Some("navigate")
        && single(headers, "sec-fetch-user") == Some("?1")
}

pub(super) fn login_required(
    request: &hyper::http::request::Parts,
    expiry: Option<Expiry>,
) -> Reply {
    let headers = &request.headers;
    if browser_fetch(headers) {
        let mut reply = plain(StatusCode::UNAUTHORIZED, "Authentication required\n");
        reply
            .headers_mut()
            .insert("x-pxe-login-required", HeaderValue::from_static("1"));
        reply
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(expiry) = expiry {
            reply.headers_mut().insert(
                "x-pxe-session-ended",
                HeaderValue::from_static(expiry.code()),
            );
        }
        return reply;
    }
    let readable = matches!(request.method, hyper::Method::GET | hyper::Method::HEAD);
    let navigation = single(headers, "sec-fetch-mode") == Some("navigate");
    if navigation && !readable {
        return redirect(StatusCode::SEE_OTHER, login_target(None, expiry));
    }
    if readable
        && (navigation
            || (!headers.contains_key(AUTHORIZATION)
                && (super::onboarding::is_route(request.uri.path())
                    || headers
                        .get_all(ACCEPT)
                        .iter()
                        .filter_map(|value| value.to_str().ok())
                        .flat_map(|value| value.split(','))
                        .any(|mime| {
                            mime.split(';')
                                .next()
                                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/html"))
                        }))))
    {
        let next = local_next(
            request
                .uri
                .path_and_query()
                .map(|value| value.as_str())
                .unwrap_or("/admin/"),
        );
        return redirect(StatusCode::FOUND, login_target(Some(next), expiry));
    }
    super::admin::unauthorized()
}

fn login_target(next: Option<&str>, expiry: Option<Expiry>) -> String {
    let mut query = form_urlencoded::Serializer::new(String::new());
    if let Some(next) = next {
        query.append_pair("next", next);
    }
    if let Some(expiry) = expiry {
        query.append_pair("reason", expiry.code());
    }
    let query = query.finish();
    if query.is_empty() {
        "/login".into()
    } else {
        format!("/login?{query}")
    }
}

pub(super) fn login_page(
    next: &str,
    username: &str,
    warning: Option<&str>,
    status: StatusCode,
    sign_in: &SignIn,
) -> Reply {
    let providers = !sign_in.providers().is_empty();
    let mut form = String::from(if providers {
        "<p>Connectez-vous avec votre fournisseur d’identité.</p>"
    } else {
        "<p>Utilisez votre compte PXE Tools.</p>"
    });
    if let Some(warning) = warning {
        form.push_str(if status == StatusCode::OK {
            r#"<p class="notice notice--session" role="status">"#
        } else {
            r#"<p class="notice" role="alert">"#
        });
        super::admin::escape(&mut form, warning);
        form.push_str("</p>");
    }
    form.push_str(&sign_in.login_options(next));
    let break_glass_only = !sign_in.local_enabled();
    if break_glass_only {
        form.push_str(if providers {
            r#"<details class="sign-in-break-glass"><summary>Compte de secours</summary>"#
        } else {
            r#"<details class="sign-in-break-glass" open><summary>Compte de secours</summary>"#
        });
        form.push_str("<p>La connexion par mot de passe est réservée aux comptes de secours.</p>");
    } else if providers {
        form.push_str(r#"<p class="sign-in-separator">ou avec un mot de passe</p>"#);
    }
    form.push_str(
        r#"<form class="form-stack" method="post" action="/login"><input type="hidden" name="next" value=""#,
    );
    super::admin::escape(&mut form, next);
    form.push_str(r#"">
<div class="field"><label for="login-username">Identifiant</label><input id="login-username" name="username" autocomplete="username" autocapitalize="none" spellcheck="false" maxlength="256" required value=""#);
    super::admin::escape(&mut form, &username.chars().take(256).collect::<String>());
    form.push_str(r#""></div>
<div class="field"><label for="login-password">Mot de passe</label><input id="login-password" type="password" name="password" autocomplete="current-password" required></div>
<button type="submit">Se connecter</button></form>"#);
    if break_glass_only {
        form.push_str("</details>");
    }
    ui::guest("Connexion", &form, status)
}
