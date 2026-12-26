// SPDX-License-Identifier: LGPL-3.0-only

mod api;

pub(super) use api::{serve as serve_api, PREFIX as API};

use super::{
    bytes, console, credential_directory, plain, sessions,
    ui::{self, SetupCodeHelp, WizardStep},
    ErrorBox, Reply,
};
use crate::apt_updates::{self, Phase, State};
use crate::{configured_database, connect, setting, worker::factory_reset};
use hyper::{
    header::{HeaderMap, HeaderValue, CACHE_CONTROL, LOCATION, RETRY_AFTER, SET_COOKIE},
    Response, StatusCode,
};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{sync::Semaphore, task};

const SCHEMA: &str = include_str!("../../../app/db/schema.sqlite.sql");
const SETUP_COOKIE: &str = "__Host-pxe-setup";
const GRANT_AGE: u64 = 15 * 60;
const MAX_GRANTS: usize = 64;
const MAX_CODE_FAILURES: u8 = 5;
const CODE_RETRY_DELAY: Duration = Duration::from_secs(30);
pub(super) const RESET_STATUS: &str = "/init/reset-status";

enum Stage {
    Database,
    Admin,
    Resetting,
    ResetFailed,
    Closed,
}

pub(super) struct Wizard {
    code: Option<String>,
    code_help: SetupCodeHelp,
    write: Arc<Semaphore>,
    grants: Arc<Mutex<HashMap<String, Instant>>>,
    code_attempts: Mutex<CodeAttempts>,
}

#[derive(Default)]
struct CodeAttempts {
    failures: u8,
    reset_at: Option<Instant>,
}

impl CodeAttempts {
    fn check(&mut self, now: Instant, matches_code: bool) -> Result<bool, Duration> {
        if let Some(reset_at) = self.reset_at {
            if now >= reset_at {
                *self = Self::default();
            } else if self.failures >= MAX_CODE_FAILURES {
                return Err(reset_at.duration_since(now));
            }
        }
        if matches_code {
            *self = Self::default();
        } else {
            self.failures += 1;
            self.reset_at = Some(now + CODE_RETRY_DELAY);
        }
        Ok(matches_code)
    }
}

/// Why a code was not even compared.
enum Refusal {
    /// Seconds before the next attempt.
    Wait(u64),
    Unavailable,
}

impl Wizard {
    pub(super) fn new() -> Self {
        let code = credential_directory()
            .ok()
            .and_then(|directory| fs::read_to_string(directory.join("setup-code")).ok())
            .and_then(|value| normalize_setup_code(value.trim()));
        Self {
            code,
            code_help: if std::env::var("PXE_SETUP_IN_CONTAINER").as_deref() == Ok("1") {
                SetupCodeHelp::Container
            } else {
                SetupCodeHelp::Host
            },
            write: Arc::new(Semaphore::new(1)),
            grants: Arc::default(),
            code_attempts: Mutex::default(),
        }
    }

    pub(super) async fn landing(
        &self,
        config: &Path,
        redirect_status: StatusCode,
    ) -> Option<Reply> {
        match read_stage(config).await {
            Some(Stage::Database | Stage::Admin) => {
                Some(redirect(redirect_status, "/init/welcome"))
            }
            Some(Stage::Resetting | Stage::ResetFailed) => Some(redirect(redirect_status, "/init")),
            Some(Stage::Closed) => None,
            None => Some(unavailable()),
        }
    }

    pub(super) async fn resume_before_login(
        &self,
        config: &Path,
        headers: &HeaderMap,
    ) -> Option<Reply> {
        let next = match read_stage(config).await? {
            Stage::Database | Stage::Admin if self.authorized(headers) => "/init/admin",
            Stage::Database | Stage::Admin => "/init/welcome",
            Stage::Resetting | Stage::ResetFailed => "/init",
            Stage::Closed => return None,
        };
        Some(redirect(StatusCode::FOUND, next))
    }

    pub(super) async fn page(
        &self,
        path: &str,
        config: &Path,
        headers: &HeaderMap,
        pxe_active: bool,
        app: Option<&console::App>,
    ) -> Reply {
        match (read_stage(config).await, path) {
            // The React console follows the reset at one address only.
            (Some(Stage::Resetting), path) if app.is_some() && path != "/init" => {
                redirect(StatusCode::FOUND, "/init")
            }
            (Some(Stage::Resetting), _) => {
                app.map_or_else(ui::wizard_reset_waiting, console::App::entrance)
            }
            (Some(Stage::ResetFailed), "/init") => {
                app.map_or_else(|| ui::wizard_reset_failed(!pxe_active), console::App::entrance)
            }
            (Some(Stage::Admin), "/init") if pxe_active => {
                app.map_or_else(ui::wizard_reset_waiting, console::App::entrance)
            }
            _ if pxe_active => not_found(),
            (Some(Stage::Database | Stage::Admin), "/init/welcome") | (Some(Stage::Database), "/init") => {
                if let Some(app) = app {
                    return app.entrance();
                }
                ui::wizard_welcome(&super::startup_updates::welcome_notice(config).await)
            }
            (Some(Stage::Admin), "/init") => redirect(StatusCode::FOUND, "/init/welcome"),
            (Some(Stage::ResetFailed), "/init/welcome")
            | (Some(Stage::Database | Stage::Admin | Stage::ResetFailed), "/init/code") => {
                app.map_or_else(|| self.code_page(StatusCode::OK), console::App::entrance)
            }
            (
                Some(Stage::Database | Stage::Admin | Stage::ResetFailed),
                "/init/admin" | super::UPDATE,
            ) if self.authorized(headers) => {
                app.map_or_else(|| account_page("", [None; 3]), console::App::entrance)
            }
            (
                Some(Stage::Database | Stage::Admin | Stage::ResetFailed),
                "/init/admin" | super::UPDATE,
            ) => {
                redirect(StatusCode::FOUND, "/init/code")
            }
            (Some(Stage::Database | Stage::Admin | Stage::ResetFailed), _) => {
                redirect(StatusCode::FOUND, "/init/admin")
            }
            (Some(Stage::Closed), _) => redirect(
                StatusCode::FOUND,
                app.map_or("/admin/inventaire", |_| console::HOME),
            ),
            (None, _) => unavailable(),
        }
    }

    fn code_page(&self, status: StatusCode) -> Reply {
        let message = match status {
            StatusCode::FORBIDDEN => {
                r#"<p class="wizard-error" role="alert">Code de configuration invalide. Vérifiez le code affiché sur le serveur.</p>"#
            }
            StatusCode::TOO_MANY_REQUESTS => {
                r#"<p class="wizard-error" role="alert">Trop de tentatives. Patientez jusqu’à 30 secondes avant de réessayer.</p>"#
            }
            _ => "",
        };
        let input_mode = if self
            .code
            .as_ref()
            .is_some_and(|code| matches!(code.len(), 8 | 16))
        {
            r#" inputmode="numeric""#
        } else {
            ""
        };
        ui::wizard_with_setup_code(
            self.code_help,
            &format!(
                r#"{message}
<div class="field"><label for="setup-code">Code de configuration</label><input id="setup-code" name="code" type="text"{input_mode} autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="setup-code-format setup-code-prefilled" required>
<small id="setup-code-format">Par exemple <code>0123-4567</code>. Le tiret est facultatif.</small>
<small id="setup-code-prefilled" role="status" hidden>Le code a été renseigné depuis le lien d’installation.</small></div>"#
            ),
            status,
        )
    }

    fn authorized(&self, headers: &HeaderMap) -> bool {
        sessions::token_named(headers, SETUP_COOKIE).is_some_and(|token| {
            self.grants.lock().is_ok_and(|grants| {
                grants
                    .get(&token)
                    .is_some_and(|deadline| *deadline > Instant::now())
            })
        })
    }

    fn check_code(&self, supplied: &str) -> Result<bool, Reply> {
        self.attempt(supplied).map_err(|refusal| {
            let Refusal::Wait(seconds) = refusal else {
                return unavailable();
            };
            let mut reply = self.code_page(StatusCode::TOO_MANY_REQUESTS);
            reply.headers_mut().insert(RETRY_AFTER, seconds.into());
            reply
        })
    }

    fn attempt(&self, supplied: &str) -> Result<bool, Refusal> {
        let matches_code = normalize_setup_code(supplied)
            .zip(self.code.as_ref())
            .is_some_and(|(supplied, expected)| {
                bool::from(supplied.as_bytes().ct_eq(expected.as_bytes()))
            });
        let Ok(mut attempts) = self.code_attempts.lock() else {
            return Err(Refusal::Unavailable);
        };
        attempts.check(Instant::now(), matches_code).map_err(|delay| {
            Refusal::Wait(delay.as_secs() + u64::from(delay.subsec_nanos() != 0))
        })
    }

    pub(super) async fn install_startup_update(
        &self,
        config: &Path,
        headers: &HeaderMap,
        form: &[u8],
    ) -> Reply {
        let fields: Vec<_> = form_urlencoded::parse(form).collect();
        let (version, code) = match fields.as_slice() {
            [(key, version)] if key == "version" => (version.as_ref(), ""),
            [(key, version), (code_key, code)] if key == "version" && code_key == "code" => {
                (version.as_ref(), code.as_ref())
            }
            _ => return plain(StatusCode::BAD_REQUEST, "Demande invalide\n"),
        };
        if !self.authorized(headers) {
            if code.is_empty() {
                return plain(StatusCode::FORBIDDEN, "Lien de configuration requis\n");
            }
            match self.check_code(code) {
                Ok(true) => {}
                Ok(false) => return plain(StatusCode::FORBIDDEN, "Lien de configuration requis\n"),
                Err(reply) => return reply,
            }
        }
        self.queue_offer(config, version).await
    }

    /// Installs the offer that was shown, never another one.
    async fn queue_offer(&self, config: &Path, version: &str) -> Reply {
        let Some(installed) = super::startup_updates::approved_apt_offer(version) else {
            return plain(StatusCode::CONFLICT, "L’offre de mise à jour a changé\n");
        };
        let Ok(permit) = self.write.clone().try_acquire_owned() else {
            return plain(StatusCode::CONFLICT, "Configuration en cours\n");
        };
        let update = State {
            phase: Phase::InstallQueued,
            initial_setup: true,
            installed: [(apt_updates::CORE.to_owned(), installed)].into(),
            candidates: [(apt_updates::CORE.to_owned(), version.to_owned())].into(),
            ..State::default()
        };
        let config = config.to_owned();
        match task::spawn_blocking(move || {
            let _permit = permit;
            queue_startup_update(&config, &update)
        }).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => {
                eprintln!("Initial APT update: {error}");
                unavailable()
            }
            Err(_) => unavailable(),
        }
    }

    async fn validate_code(&self, config: &Path) -> Reply {
        match self.grant(config).await {
            Ok(token) => setup_cookie(&token, "/init/admin"),
            Err(refusal) => refusal,
        }
    }

    /// Opens the next steps to the browser that gave the code.
    async fn grant(&self, config: &Path) -> Result<String, Reply> {
        let Ok(_permit) = self.write.try_acquire() else {
            return Err(plain(StatusCode::CONFLICT, "Configuration en cours\n"));
        };
        match read_stage(config).await {
            Some(Stage::Database | Stage::Admin | Stage::ResetFailed) => {}
            Some(Stage::Closed) => return Err(closed()),
            Some(Stage::Resetting) => return Err(resetting()),
            None => return Err(unavailable()),
        }
        let Ok(token) = crate::random_token() else {
            return Err(unavailable());
        };
        let Ok(mut grants) = self.grants.lock() else {
            return Err(unavailable());
        };
        let now = Instant::now();
        grants.retain(|_, deadline| *deadline > now);
        if grants.len() == MAX_GRANTS {
            return Err(plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "Trop de validations de code en cours\n",
            ));
        }
        grants.insert(token.clone(), now + Duration::from_secs(GRANT_AGE));
        Ok(token)
    }

    pub(super) async fn submit(
        &self,
        path: &str,
        config: &Path,
        headers: &HeaderMap,
        form: &[u8],
        sessions: &sessions::Sessions,
    ) -> Reply {
        let (step, back) = if path == "/init/admin" {
            (WizardStep::Account, "/init/admin")
        } else {
            (WizardStep::Code, "/init/code")
        };
        let mut fields = HashMap::new();
        for (name, value) in form_urlencoded::parse(form) {
            if fields
                .insert(name.into_owned(), value.into_owned())
                .is_some()
            {
                return ui::wizard_error(
                    step,
                    StatusCode::BAD_REQUEST,
                    "Formulaire invalide.",
                    back,
                );
            }
        }
        let supplied = fields.remove("code");
        let granted = path == "/init/admin" && supplied.is_none() && self.authorized(headers);
        let valid_code = if let Some(supplied) = supplied.as_deref() {
            match self.check_code(supplied) {
                Ok(valid) => valid,
                Err(reply) => return reply,
            }
        } else {
            false
        };
        if path == "/init/code" {
            if !valid_code || !fields.is_empty() {
                return self.code_page(StatusCode::FORBIDDEN);
            }
            return self.validate_code(config).await;
        }
        if !granted && !valid_code {
            let (message, back) = if supplied.is_none() && path == "/init/admin" {
                ("Validez le code de configuration pour continuer. Une validation est valable 15 minutes.", "/init/code")
            } else {
                ("Code de configuration invalide.", "/init/code")
            };
            return ui::wizard_error(step, StatusCode::FORBIDDEN, message, back);
        }
        let credentials = if path == "/init/db" {
            None
        } else {
            let username = fields.remove("username").unwrap_or_default();
            let username = username.trim().to_owned();
            let password = fields.remove("password").unwrap_or_default();
            let confirm = fields.remove("password_confirm").unwrap_or_default();
            let invalid_user = !valid_username(&username);
            let invalid_password = !valid_password(&password);
            let mismatch = password != confirm;
            if invalid_user || invalid_password || mismatch {
                return account_page(
                    &username,
                    [
                        invalid_user.then_some(
                            "Choisissez un identifiant sans deux-points ni caractère de contrôle.",
                        ),
                        invalid_password.then_some("Choisissez un mot de passe d’au moins 12 caractères et de 72 octets maximum."),
                        mismatch.then_some("Les deux mots de passe doivent correspondre."),
                    ],
                );
            }
            Some((username, password))
        };
        if let Some((username, password)) = credentials {
            let browser = granted.then(|| (sessions.clone(), sessions::token(headers)));
            return self
                .open_account(config, username, password, browser, "/init/network")
                .await;
        }
        self.write_setup(config, |config| match stage(config)? {
            Stage::Database => {
                initialize_database(config, None)?;
                Ok(redirect(StatusCode::SEE_OTHER, "/init/admin"))
            }
            Stage::Admin | Stage::ResetFailed => {
                Ok(redirect(StatusCode::SEE_OTHER, "/init/admin"))
            }
            Stage::Resetting => Ok(resetting()),
            Stage::Closed => Ok(closed()),
        })
        .await
    }

    /// Creates the first account. `browser` receives its session, when the code came from there,
    /// and goes on to `next`.
    async fn open_account(
        &self,
        config: &Path,
        username: String,
        password: String,
        browser: Option<(sessions::Sessions, Option<String>)>,
        next: &'static str,
    ) -> Reply {
        let grants = self.grants.clone();
        self.write_setup(config, move |config| {
            let mut reply = create_admin(config, &username, &password, browser.as_ref(), next)?;
            if reply.status() == StatusCode::SEE_OTHER {
                if let Ok(mut grants) = grants.lock() {
                    grants.clear();
                }
                set_setup_cookie(&mut reply, "");
            }
            Ok(reply)
        })
        .await
    }

    /// One change at a time.
    async fn write_setup(
        &self,
        config: &Path,
        change: impl FnOnce(&Path) -> Result<Reply, ErrorBox> + Send + 'static,
    ) -> Reply {
        let Ok(permit) = self.write.clone().try_acquire_owned() else {
            return plain(StatusCode::CONFLICT, "Configuration en cours\n");
        };
        let config = config.to_owned();
        let reply = task::spawn_blocking(move || {
            // Retain the permit even if the HTTP client disconnects.
            let _permit = permit;
            change(&config)
        })
        .await;
        match reply {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => {
                eprintln!("Rust setup: {error}");
                unavailable()
            }
            Err(_) => unavailable(),
        }
    }
}

fn valid_username(username: &str) -> bool {
    !username.is_empty()
        && username.len() <= 256
        && !username.contains(':')
        && !username.chars().any(char::is_control)
}

/// The rule of every other account (`profile.rs`, `access.rs`); bcrypt ignores what follows 72 bytes.
fn valid_password(password: &str) -> bool {
    password.chars().count() >= 12 && password.len() <= 72 && !password.contains('\0')
}

fn account_page(username: &str, errors: [Option<&str>; 3]) -> Reply {
    let mut html = String::new();
    if errors.iter().any(Option::is_some) {
        html.push_str(r#"<p class="wizard-error" role="alert">Vérifiez les champs signalés, puis ressaisissez le mot de passe.</p>"#);
    }
    html.push_str(r#"<form class="form-stack" method="post" action="/init/admin"><div class="form-stack wizard-account-fields">"#);
    for (index, (id, name, label, attrs, password_label)) in [
        (
            "setup-user",
            "username",
            "Identifiant",
            r#"autocomplete="username" maxlength="256""#,
            None,
        ),
        (
            "setup-password",
            "password",
            "Mot de passe",
            r#"type="password" autocomplete="new-password" minlength="12" maxlength="72""#,
            Some("le mot de passe"),
        ),
        (
            "setup-confirm",
            "password_confirm",
            "Confirmer le mot de passe",
            r#"type="password" autocomplete="new-password" minlength="12" maxlength="72""#,
            Some("la confirmation du mot de passe"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let invalid = if errors[index].is_some() {
            r#" aria-invalid="true""#
        } else {
            ""
        };
        html.push_str(&format!(r#"<div class="field"><label for="{id}">{label}</label>"#));
        if password_label.is_some() {
            html.push_str(r#"<div class="setup-password-field">"#);
        }
        html.push_str(&format!(r#"<input id="{id}" name="{name}" {attrs}{invalid} aria-describedby="{id}-help" required"#));
        if index == 0 {
            html.push_str(r#" value=""#);
            super::admin::escape(&mut html, username);
            html.push('"');
        }
        html.push('>');
        if let Some(password_label) = password_label {
            html.push_str(&format!(
                r#"<button class="button--quiet setup-password-toggle" type="button" data-setup-password-toggle aria-controls="{id}" aria-label="Afficher {password_label}" data-show="Afficher {password_label}" data-hide="Masquer {password_label}" hidden><span data-password-show>{eye}</span><span data-password-hide hidden>{eye_off}</span></button></div>"#,
                eye = ui::icon("M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6S2 12 2 12z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z"),
                eye_off = ui::icon("m3 3 18 18 M10 10a3 3 0 0 0 4 4 M7.2 7.3C3.9 9.1 2 12 2 12s3.6 6 10 6c1.4 0 2.7-.3 3.8-.8 M10.8 6.1 12 6c6.4 0 10 6 10 6s-.8 1.4-2.5 2.9"),
            ));
        }
        html.push_str(&format!(r#"<small id="{id}-help">"#));
        super::admin::escape(
            &mut html,
            errors[index].unwrap_or(if index == 1 {
                "Au moins 12 caractères."
            } else {
                ""
            }),
        );
        html.push_str("</small></div>");
    }
    html.push_str(r#"</div><div class="form-actions wizard-footer"><a class="button button--quiet" href="/init/code">Retour au code</a><button type="submit">Créer le compte</button></div></form>"#);
    ui::wizard(
        Some(WizardStep::Account),
        "Créer le compte d’administration",
        &html,
        if errors.iter().any(Option::is_some) {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::OK
        },
    )
}

pub(super) async fn reset_status(config: &Path, pxe_active: bool) -> Reply {
    let state = match read_stage(config).await {
        Some(Stage::Resetting) => "pending",
        Some(Stage::Admin) if pxe_active => "pending",
        Some(Stage::ResetFailed) => "failed",
        Some(Stage::Database) if pxe_active => "idle",
        Some(Stage::Database | Stage::Admin) => "ready",
        Some(Stage::Closed) => "idle",
        None => return unavailable(),
    };
    super::jobs::json_reply(StatusCode::OK, serde_json::json!({ "state": state, "network_active": pxe_active }))
        .expect("valid factory reset status")
}

fn setup_cookie(token: &str, target: &str) -> Reply {
    let mut reply = redirect(StatusCode::SEE_OTHER, target);
    set_setup_cookie(&mut reply, token);
    reply
}

fn set_setup_cookie(reply: &mut Reply, token: &str) {
    let age = if token.is_empty() { 0 } else { GRANT_AGE };
    let value =
        format!("{SETUP_COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={age}");
    reply
        .headers_mut()
        .append(SET_COOKIE, value.parse().expect("valid setup cookie"));
}

fn normalize_setup_code(code: &str) -> Option<String> {
    let code = code.replace(['-', ' '], "");
    match code.len() {
        8 | 16 if code.bytes().all(|byte| byte.is_ascii_digit()) => Some(code),
        // Also accept credentials generated by older launchers during an upgrade.
        12 | 48 if code.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            Some(code.to_ascii_lowercase())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_code_cooldown_expires_without_extending_on_blocked_attempts() {
        let now = Instant::now();
        let mut attempts = CodeAttempts::default();
        for _ in 0..MAX_CODE_FAILURES {
            assert_eq!(attempts.check(now, false), Ok(false));
        }
        assert_eq!(attempts.check(now, true), Err(CODE_RETRY_DELAY));
        let elapsed = Duration::from_secs(10);
        assert_eq!(
            attempts.check(now + elapsed, false),
            Err(CODE_RETRY_DELAY - elapsed)
        );
        assert_eq!(attempts.check(now + CODE_RETRY_DELAY, true), Ok(true));
        assert_eq!(attempts.check(now + CODE_RETRY_DELAY, false), Ok(false));
    }

    #[test]
    fn the_first_account_needs_twelve_characters_like_the_others() {
        assert!(!valid_password("onze-lettre"));
        assert!(valid_password("douze-lettre"));
        assert!(!valid_password("éééééé"), "twelve bytes are not twelve characters");
        assert!(valid_password(&"a".repeat(72)));
        assert!(!valid_password(&"a".repeat(73)));
        assert!(!valid_password("douze\0lettres"));
    }

    #[test]
    fn successful_code_clears_previous_failures() {
        let now = Instant::now();
        let mut attempts = CodeAttempts::default();
        for _ in 0..(MAX_CODE_FAILURES - 1) {
            assert_eq!(attempts.check(now, false), Ok(false));
        }
        assert_eq!(attempts.check(now, true), Ok(true));
        for _ in 0..MAX_CODE_FAILURES {
            assert_eq!(attempts.check(now, false), Ok(false));
        }
    }
}

async fn read_stage(config: &Path) -> Option<Stage> {
    let config = config.to_owned();
    task::spawn_blocking(move || stage(&config))
        .await
        .ok()?
        .ok()
}

pub(super) async fn before_account(config: &Path) -> bool {
    matches!(read_stage(config).await, Some(Stage::Database | Stage::Admin))
}

fn stage(config: &Path) -> Result<Stage, ErrorBox> {
    match fs::symlink_metadata(config) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Stage::Database),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let path = configured_database(config).ok_or("Invalid SQLite configuration")?;
    let db = connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let read = db.unchecked_transaction()?;
    if setup_closed(&read)? {
        return Ok(Stage::Closed);
    }
    if factory_reset::pending(&read)? {
        return Ok(Stage::Resetting);
    }
    if setting(&read, "db_init_done")? == "1" {
        let status = factory_reset::latest_status(&read)?;
        return Ok(if matches!(status.as_deref(), Some("failed" | "skipped")) {
            Stage::ResetFailed
        } else {
            Stage::Admin
        });
    }
    Err("Existing SQLite database is not initialized".into())
}

fn setup_closed(db: &Connection) -> rusqlite::Result<bool> {
    let users: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |row| row.get(0))?;
    Ok(users || setting(db, "admin_created")? == "1" || setting(db, "wizard_completed")? == "1")
}

fn queue_startup_update(config: &Path, update: &State) -> Result<Reply, ErrorBox> {
    match stage(config)? {
        Stage::Database => initialize_database(config, Some(update))?,
        Stage::Admin => {
            let path = configured_database(config).ok_or("Invalid SQLite configuration")?;
            let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if setup_closed(&tx)? || factory_reset::pending(&tx)?
                || setting(&tx, "rust_setup_pending")? != "1" || setting(&tx, "pxe_enabled")? != "off"
                || State::read(&tx)?.phase.pending()
            {
                return Ok(plain(StatusCode::CONFLICT, "Configuration ou mise à jour en cours\n"));
            }
            super::onboarding::store(&tx, apt_updates::KEY, &serde_json::to_string(update)?)?;
            tx.commit()?;
        }
        _ => return Ok(not_found()),
    }
    Ok(redirect(StatusCode::SEE_OTHER, "/init/welcome"))
}

fn initialize_database(config: &Path, update: Option<&State>) -> Result<(), ErrorBox> {
    let root = std::env::var_os("PXE_SETUP_DATA_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/var/lib/pxe-tools".into());
    let path = std::env::var_os("PXE_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("pxe-tools.sqlite"));
    if !path.is_absolute()
        || path.parent() != Some(root.as_path())
        || path
            .extension()
            .is_none_or(|extension| extension != "sqlite")
        || path
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .any(u8::is_ascii_control)
        || !fs::symlink_metadata(&root)?.is_dir()
        || path.to_str().is_none()
    {
        return Err("Invalid path for a new SQLite database".into());
    }
    let driver = std::env::var("PXE_DB_DRIVER").unwrap_or_default();
    if !driver.is_empty() && !driver.eq_ignore_ascii_case("sqlite") {
        return Err("Only SQLite is supported by the setup wizard".into());
    }
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&path)?;
            if !metadata.is_file() || metadata.nlink() != 1 {
                return Err("Existing SQLite path must be a private regular file".into());
            }
        }
        Err(error) => return Err(error.into()),
    }
    let mut db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let empty: bool = transaction.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)",
        [],
        |row| row.get(0),
    )?;
    if empty {
        transaction.execute_batch(SCHEMA)?;
        transaction.execute_batch(
            "INSERT INTO settings(key, value) VALUES
             ('db_init_done', '1'), ('admin_created', '0'), ('wizard_completed', '0'),
             ('pxe_enabled', 'off'), ('dhcp_proxy_enabled', 'off'),
             ('rust_setup_pending', '1');",
        )?;
    } else if setting(&transaction, "rust_setup_pending")? != "1" || setup_closed(&transaction)? {
        return Err("Existing SQLite data requires its original db.conf".into());
    }
    if let Some(update) = update {
        if State::read(&transaction)?.phase.pending() || setting(&transaction, "pxe_enabled")? != "off" {
            return Err("Initial setup already has a pending operation".into());
        }
        super::onboarding::store(&transaction, apt_updates::KEY, &serde_json::to_string(update)?)?;
    }
    transaction.commit()?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    write_config(config, &path)?;
    Ok(())
}

fn write_config(config: &Path, sqlite_path: &Path) -> Result<(), ErrorBox> {
    let parent = config.parent().ok_or("Missing SQLite config directory")?;
    let temporary = parent.join(format!(".db.conf-{}", crate::random_token()?));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| -> Result<(), ErrorBox> {
        let mut file = file;
        serde_json::to_writer(
            &mut file,
            &serde_json::json!({"driver": "sqlite", "path": sqlite_path}),
        )?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::hard_link(&temporary, config)?;
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    fs::remove_file(temporary)?;
    result
}

pub(crate) fn adopt_existing_database(config: &Path, path: &Path) -> Result<(), ErrorBox> {
    let metadata = fs::symlink_metadata(path)?;
    if !path.is_absolute()
        || path.to_str().is_none()
        || path
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .any(u8::is_ascii_control)
        || !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.len() == 0
    {
        return Err("Existing SQLite path must be an absolute, private regular file".into());
    }
    write_config(config, path)
}

fn create_admin(
    config: &Path,
    username: &str,
    password: &str,
    browser: Option<&(sessions::Sessions, Option<String>)>,
    next: &str,
) -> Result<Reply, ErrorBox> {
    match stage(config)? {
        Stage::Database => initialize_database(config, None)?,
        Stage::Closed => return Ok(closed()),
        Stage::Resetting => return Ok(resetting()),
        Stage::Admin | Stage::ResetFailed => {}
    }
    let hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
    let path = configured_database(config).ok_or("Invalid SQLite configuration")?;
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if factory_reset::pending(&transaction)? {
        return Ok(resetting());
    }
    if setup_closed(&transaction)? || setting(&transaction, "db_init_done")? != "1" {
        return Ok(closed());
    }
    if apt_updates::enabled() {
        let update = State::read(&transaction)?;
        if update.initial_setup && update.phase.pending() {
            return Ok(plain(StatusCode::CONFLICT, "Mise à jour de PXE Tools en cours\n"));
        }
    }
    transaction.execute(
        "INSERT INTO users(username, password_hash, is_admin) VALUES (?1, ?2, 1)",
        params![username, hash],
    )?;
    transaction.execute(
        "INSERT INTO settings(key, value) VALUES ('admin_created', '1')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )?;
    transaction.execute("DELETE FROM settings WHERE key='rust_setup_pending'", [])?;
    transaction.commit()?;
    let Some((sessions, obsolete)) = browser else {
        return Ok(redirect(StatusCode::SEE_OTHER, "/admin/inventaire"));
    };
    if matches!(
        std::env::var("AUTH_MODE").unwrap_or_default().as_str(),
        "" | "local"
    ) {
        match first_session(&db, username, &hash, sessions, obsolete.as_deref()) {
            Ok(token) => return Ok(sessions::cookie(&token, next)),
            Err(error) => eprintln!("Initial browser session: {error}"),
        }
    }
    Ok(redirect(StatusCode::SEE_OTHER, "/login"))
}

fn first_session(
    db: &Connection,
    username: &str,
    hash: &str,
    sessions: &sessions::Sessions,
    obsolete: Option<&str>,
) -> Result<String, ErrorBox> {
    let idle = sessions::idle_minutes(db)?;
    if db.execute(
        "UPDATE users SET last_login_at=CURRENT_TIMESTAMP WHERE username=?1
         AND COALESCE(managed_password_hash,password_hash)=?2 AND session_epoch=0 AND enabled=1 AND external=0",
        params![username, hash],
    )? != 1
    {
        return Err("Initial account changed".into());
    }
    sessions.issue(username.to_owned(), hash, 0, idle, obsolete)
}

fn closed() -> Reply {
    plain(
        StatusCode::CONFLICT,
        "Le compte initial est déjà configuré\n",
    )
}

fn resetting() -> Reply {
    plain(StatusCode::CONFLICT, "Réinitialisation en cours\n")
}

fn unavailable() -> Reply {
    plain(
        StatusCode::SERVICE_UNAVAILABLE,
        "Configuration initiale indisponible\n",
    )
}

pub(super) fn not_found() -> Reply {
    let mut reply = plain(StatusCode::NOT_FOUND, "Page introuvable\n");
    reply
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    reply
}

pub(super) fn redirect(status: StatusCode, target: impl AsRef<str>) -> Reply {
    Response::builder()
        .status(status)
        .header(LOCATION, target.as_ref())
        .header("Cache-Control", "no-store")
        .body(bytes(""))
        .expect("valid setup redirect")
}
