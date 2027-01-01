// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    access::{self, Permission},
    auth_proxy::TrustedProxies,
    bytes, groups,
    oidc::{self, Purpose, SignIn, SignInFlow},
    plain,
    sessions::{self, Sessions},
    single,
    ui::{self, ConsoleSection},
    Reply,
};
use crate::{configured_database, connect};
use base64::{engine::general_purpose::STANDARD, Engine};
use hyper::{
    body::Bytes,
    header::{ACCEPT, AUTHORIZATION, WWW_AUTHENTICATE},
    http::request::Parts,
    Response, StatusCode,
};
use one_auth::Identity as ProviderIdentity;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::{Duration, Instant},
};
use tokio::{sync::Semaphore, task};

pub(super) const DEVICE_STATES: &[(&str, &str)] = &[
    ("unknown", "Inconnu"),
    ("inventorying", "Inventaire en cours"),
    ("discovered", "Détecté"),
    ("configured", "Configuré"),
    ("installing", "Installation en cours"),
    ("installed", "Installé"),
    ("provisioned", "Provisionné"),
    ("failed", "Échec"),
    ("wiping", "Effacement en cours"),
    ("wiped", "Effacé"),
    ("testing", "Diagnostic en cours"),
    ("tested", "Diagnostic terminé"),
];

pub(super) fn device_status_label(status: &str) -> &str {
    DEVICE_STATES.iter().find(|(key, _)| *key == status)
        .map_or(status, |(_, label)| *label)
}

pub(super) enum Action {
    Home,
    Devices,
    Overview(
        Option<Ipv4Addr>,
        Option<Vec<crate::boot_networks::Network>>,
        PathBuf,
    ),
    Device(
        super::devices::DeviceRoute,
        Option<Bytes>,
        Option<super::devices::systems::Library>,
    ),
    Linux(
        i64,
        std::path::PathBuf,
        super::linux_boot::RhelRepositories,
        Option<Bytes>,
    ),
    Register(Option<Bytes>),
    Bulk(super::devices::bulk::Route, Option<Bytes>),
    Images(super::images::Route, Option<Bytes>, Option<String>),
    Presets(Option<Bytes>, PathBuf),
    Preset(super::presets::Route, Option<Bytes>, PathBuf),
    PullPresets,
    Jobs(super::jobs::View),
    Windows(Arc<super::winpe::Editions>, Option<Bytes>),
    WindowsTarget(i64, Arc<super::winpe::Editions>, Option<Ipv4Addr>, Option<Bytes>),
    Activity(super::activity::View, Arc<crate::monitoring::Catalog>),
    Settings(super::settings::Route, Option<Bytes>),
    ConsolePort(super::console_port::Visit),
    Setup(String, Option<Bytes>, Option<&'static super::console::App>),
    ApiSetup(super::onboarding::ApiRoute),
    Certificates(Arc<super::certificates::Certificates>, Option<Bytes>),
    Acme(Arc<super::certificates::Certificates>, Bytes),
    Users(Option<Bytes>),
    Tokens(Option<Bytes>, bool),
    Profile(Option<Bytes>),
    Notifications,
    Session,
    MediaUpload,
    Me,
    ApiDevices(super::console_api::devices::Route),
    ApiDeviceActions(super::console_api::device_actions::Route),
    ApiInstall(
        super::console_api::install::Route,
        super::devices::systems::Library,
        Option<Ipv4Addr>,
    ),
    ApiActivity(
        super::console_api::activity::Route,
        Arc<crate::monitoring::Catalog>,
    ),
    ApiJobs(super::console_api::server_jobs::Route),
    ApiSystems(super::console_api::systems::Route, Option<String>, std::path::PathBuf),
    ApiStorage(super::console_api::storage::Route),
    ApiPresets(super::console_api::presets::Route, std::path::PathBuf),
    ApiSettings(super::console_api::settings::Route, super::console_api::settings::Context),
    ApiAnsible(super::console_api::ansible::Route),
    ApiApplications(super::console_api::applications::Route),
    ApiAccounts(super::console_api::accounts::Route),
    ApiAlpine(super::console_api::alpine::Route, std::path::PathBuf),
    ApiHome(
        Option<Ipv4Addr>,
        Option<Vec<crate::boot_networks::Network>>,
        std::path::PathBuf,
    ),
}

impl Action {
    fn follows_media_import(&self, db: &Connection) -> rusqlite::Result<bool> {
        match self {
            Self::Jobs(view) => view.is_media_import(db),
            Self::ApiJobs(route) => route.is_media_import(db),
            _ => Ok(false),
        }
    }

    fn changes_rights(&self) -> bool {
        match self {
            Self::Users(form) | Self::Profile(form) => form.is_some(),
            Self::ApiAccounts(_) | Self::Settings(super::settings::Route::FactoryReset, _) => true,
            _ => false,
        }
    }

    fn acts_on_devices(&self) -> bool {
        matches!(
            self,
            Self::Device(..)
                | Self::Linux(..)
                | Self::Register(_)
                | Self::WindowsTarget(..)
                | Self::Bulk(..)
                | Self::ApiDevices(super::console_api::devices::Route::Create(_))
                | Self::ApiDeviceActions(_)
                | Self::ApiInstall(..)
                | Self::ApiAnsible(_)
                | Self::ApiApplications(_)
                | Self::ApiPresets(super::console_api::presets::Route::Delete(_), _)
                | Self::Preset(super::presets::Route::Detail(_), ..)
                | Self::ApiSettings(super::console_api::settings::Route::ResetInventory(_), _)
                | Self::Settings(super::settings::Route::ResetDevices, _)
                | Self::Activity(..)
                | Self::ApiActivity(..)
                | Self::Jobs(_)
                | Self::ApiJobs(_)
        )
    }

    fn permission(&self, method: &hyper::Method) -> Option<Permission> {
        use super::{
            activity::View as Activity, devices::bulk::Route as Bulk, jobs::View as Job,
            presets::Route as Preset, settings::Route as Setting,
        };
        use Permission::*;
        let read = matches!(*method, hyper::Method::GET | hyper::Method::HEAD);
        let select = |view, edit| if read { view } else { edit };
        Some(match self {
            Self::Devices => DevicesRead,
            Self::Overview(..) => SettingsRead,
            Self::Device(route, form, _) => route.permission(method, form.as_deref()),
            Self::Linux(..) | Self::WindowsTarget(..) => Deploy,
            Self::Register(..) => DevicesEdit,
            Self::ApiDevices(route) => route.permission(),
            Self::ApiDeviceActions(route) => route.permission(),
            Self::ApiInstall(route, ..) => route.permission(),
            Self::ApiActivity(route, _) => route.permission(),
            Self::ApiJobs(route) => route.permission(),
            Self::ApiSystems(route, _, _) => route.permission(),
            Self::ApiStorage(route) => route.permission(),
            Self::ApiPresets(route, _) => route.permission(),
            Self::ApiSettings(route, _) => route.permission(),
            Self::ApiAnsible(route) => route.permission(),
            Self::ApiApplications(route) => route.permission(),
            Self::ApiAccounts(route) => return route.permission(),
            Self::ApiAlpine(route, _) => route.permission(),
            Self::Bulk(Bulk::Delete, _) => DevicesDelete,
            Self::Bulk(..) => Deploy,
            Self::Images(super::images::Route::RedHat, ..) | Self::MediaUpload => ImagesEdit,
            Self::Images(
                super::images::Route::Storage
                | super::images::Route::StorageBrowser
                | super::images::Route::StorageCreate,
                ..,
            ) => Admin,
            Self::Images(..) | Self::Windows(..) => select(ImagesRead, ImagesEdit),
            Self::Presets(..) => select(PresetsRead, PresetsEdit),
            Self::Preset(
                Preset::New
                | Preset::NewFor(_)
                | Preset::Import
                | Preset::Detail(_)
                | Preset::Snapshot(_)
                | Preset::Push(_)
                | Preset::ResolveGit(_)
                | Preset::Duplicate(_)
                | Preset::Options(_),
                _,
                _,
            )
            | Self::PullPresets => PresetsEdit,
            Self::Jobs(Job::Retry(_)) => Admin,
            Self::Jobs(Job::Detail(_) | Job::Poll(_)) => Logs,
            Self::Jobs(Job::List | Job::ListPoll | Job::Status(_) | Job::Latest(_)) => JobsRead,
            Self::Activity(Activity::CancelScheduled(_), _) => Deploy,
            Self::Activity(Activity::ForceComplete(_) | Activity::CancelInstallation(_), _) => {
                ActivityClose
            }
            Self::Activity(
                Activity::Legacy(..)
                | Activity::Installation(_)
                | Activity::Wipe(_)
                | Activity::DiskTest(_)
                | Activity::Download(..),
                _,
            ) => Logs,
            Self::Activity(
                Activity::List
                | Activity::Fragment
                | Activity::DeviceTasks(_)
                | Activity::DeviceProgress(_)
                | Activity::Task(_)
                | Activity::Checklist(_),
                _,
            ) => ActivityRead,
            Self::Settings(Setting::General | Setting::Dns | Setting::Ipxe, _) => {
                select(SettingsRead, SettingsEdit)
            }
            Self::Settings(Setting::ConfigurationTasks | Setting::IpxeTasks, _) => SettingsRead,
            Self::Settings(..)
            | Self::ConsolePort(..)
            | Self::Setup(..)
            | Self::ApiSetup(..)
            | Self::Certificates(..)
            | Self::Acme(..)
            | Self::Users(..) => Admin,
            Self::Home
            | Self::Tokens(..)
            | Self::Profile(_)
            | Self::Notifications
            | Self::Session
            | Self::Me
            | Self::ApiHome(..) => return None,
        })
    }
}

enum Identity {
    Basic(String, Vec<u8>),
    Session(String),
    Forwarded(String),
}

type Attempts = Mutex<HashMap<IpAddr, (Instant, u8)>>;

// A browser opens at most six connections to one server, so loading a page fits within this limit.
const API_READS: usize = 8;

pub(super) struct Console {
    attempts: Attempts,
    starts: Attempts,
    jobs: Semaphore,
    api_reads: Semaphore,
    proxies: TrustedProxies,
    pub(super) sessions: Sessions,
    pub(super) sign_in: Arc<SignIn>,
    /// Pris en lecture du contrôle du droit à la fin d’une action sur un appareil, et en écriture
    /// pour changer un compte : une action acceptée l’est toujours avec les droits du moment.
    pub(super) rights: Arc<RwLock<()>>,
}

impl Console {
    pub(super) fn new() -> Self {
        Self {
            attempts: Mutex::new(HashMap::new()),
            starts: Mutex::new(HashMap::new()),
            jobs: Semaphore::new(2),
            api_reads: Semaphore::new(API_READS),
            proxies: TrustedProxies::from_environment(),
            sessions: Sessions::from_environment(),
            sign_in: Arc::new(SignIn::from_environment()),
            rights: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn for_tests(sessions: Sessions, sign_in: SignIn) -> Self {
        Self {
            attempts: Mutex::new(HashMap::new()),
            starts: Mutex::new(HashMap::new()),
            jobs: Semaphore::new(2),
            api_reads: Semaphore::new(API_READS),
            proxies: TrustedProxies::from_environment(),
            sessions,
            sign_in: Arc::new(sign_in),
            rights: Arc::default(),
        }
    }

    pub(super) fn trusted_proxy(&self, peer: IpAddr) -> bool {
        self.proxies.contains(peer)
    }

    pub(super) async fn login(
        &self,
        request: &Parts,
        peer: IpAddr,
        config: &Path,
        form: Option<Bytes>,
    ) -> Reply {
        let query = request.uri.query().unwrap_or_default();
        let query_next = form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == "next")
            .map(|(_, value)| value);
        let next = sessions::local_next(query_next.as_deref().unwrap_or_default());
        match std::env::var("AUTH_MODE").unwrap_or_default().as_str() {
            "" | "local" => {}
            "authentik" => {
                return if form.is_none() && self.proxies.identity(peer, &request.headers).is_some()
                {
                    super::setup::redirect(StatusCode::FOUND, next)
                } else {
                    sso_required()
                };
            }
            _ => return auth_unavailable(),
        }
        let Some(form) = form else {
            let expiry = form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == "reason")
                .and_then(|(_, value)| sessions::Expiry::parse(&value));
            return sessions::login_page(
                next,
                "",
                expiry.map(sessions::Expiry::message),
                StatusCode::OK,
                &self.sign_in,
            );
        };
        let mut username = None;
        let mut password = None;
        let mut target = None;
        for (key, value) in form_urlencoded::parse(&form) {
            let field = match key.as_ref() {
                "username" => &mut username,
                "password" => &mut password,
                "next" => &mut target,
                _ => continue,
            };
            if field.replace(value).is_some() {
                return plain(StatusCode::BAD_REQUEST, "Invalid login form\n");
            }
        }
        let next = sessions::local_next(target.as_deref().unwrap_or(next));
        let username = username.as_deref().map(str::trim).unwrap_or_default();
        let password = password.as_deref().unwrap_or_default();
        if username.is_empty() || username.len() > 256 || password.is_empty() {
            return sessions::login_page(
                next,
                username,
                Some("Saisissez votre identifiant et votre mot de passe."),
                StatusCode::UNPROCESSABLE_ENTITY,
                &self.sign_in,
            );
        }
        match self.authenticate(&request.headers, peer, config, username, password, next).await {
            Ok((token, next)) => sessions::cookie(&token, &next),
            Err(SignInRefusal::Busy) => {
                plain(StatusCode::SERVICE_UNAVAILABLE, "Le serveur est occupé. Réessayez dans un instant.\n")
            }
            Err(SignInRefusal::Limited) => rate_limited(),
            Err(SignInRefusal::Unavailable) => auth_unavailable(),
            Err(SignInRefusal::Changed) => unauthorized(),
            Err(SignInRefusal::Credentials) => sessions::login_page(
                next,
                username,
                Some("Identifiants incorrects."),
                StatusCode::UNAUTHORIZED,
                &self.sign_in,
            ),
            Err(SignInRefusal::Directory) => sessions::login_page(
                next,
                username,
                Some("Ce compte se connecte par son fournisseur d’identité : ses droits viennent de ses groupes."),
                StatusCode::FORBIDDEN,
                &self.sign_in,
            ),
        }
    }

    /// Checks a password and opens a session: its token, and the page to open.
    pub(super) async fn authenticate(
        &self,
        headers: &hyper::HeaderMap,
        peer: IpAddr,
        config: &Path,
        username: &str,
        password: &str,
        next: &str,
    ) -> Result<(String, String), SignInRefusal> {
        let Ok(_permit) = self.jobs.try_acquire() else {
            return Err(SignInRefusal::Busy);
        };
        let Some(window) = self.reserve_attempt(peer) else {
            return Err(SignInRefusal::Limited);
        };
        let config = config.to_owned();
        let sessions = self.sessions.clone();
        let current_token = sessions::token(headers);
        let username = username.to_owned();
        let password = password.to_owned();
        let next = next.to_owned();
        let sign_in = self.sign_in.clone();
        let result = task::spawn_blocking(move || {
            // Exercise bcrypt for unknown accounts as well as existing accounts.
            const UNKNOWN_ACCOUNT_HASH: &str =
                "$2y$12$BivNwfeaFgD7FobF2xFxFeacHAMld9a7bYBP0yCpqXk/Ve6YOFioi";
            let db_path = configured_database(&config)?;
            let db = connect(&db_path, OpenFlags::SQLITE_OPEN_READ_WRITE).ok()?;
            let credential =
                sessions::password_credential(&db, &username, sign_in.local_enabled()).ok()?;
            let verified = bcrypt::verify(password, credential.as_ref().map_or(UNKNOWN_ACCOUNT_HASH, |(hash, _)| hash))
                .unwrap_or(false);
            let Some((hash, epoch)) = credential.filter(|_| verified) else {
                return Some(Err(SignInRefusal::Credentials));
            };
            if super::groups::manages(&db, &username, &sign_in).ok()? {
                return Some(Err(SignInRefusal::Directory));
            }
            if !touch_login(&db, &username, &hash, epoch).ok()? {
                return Some(Err(SignInRefusal::Changed));
            }
            Some(Ok(open_session(
                &db,
                &db_path,
                &sessions,
                username,
                &hash,
                epoch,
                &next,
                current_token.as_deref(),
            )?))
        })
        .await;
        let result = result.ok().flatten().unwrap_or(Err(SignInRefusal::Unavailable));
        if result.is_ok() {
            self.refund_attempt(peer, window);
        }
        result
    }

    /// `GET /login/oidc/{provider}`: starts a sign-in at the provider.
    pub(super) async fn oidc_start(&self, request: &Parts, peer: IpAddr, provider: &str, origin: &str) -> Reply {
        if let Some(reply) = outside_local_mode() {
            return reply;
        }
        if !self.sign_in.knows(provider) {
            return oidc::failure("absent", StatusCode::NOT_FOUND, "Ce fournisseur d’identité n’est pas configuré.");
        }
        if self.reserve_start(peer).is_none() {
            return busy(rate_limited());
        }
        let query = request.uri.query().unwrap_or_default();
        // The page after the callback must not start another round trip by itself.
        let next = form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == "next")
            .map(|(_, value)| sessions::local_next(&value).to_owned())
            .filter(|next| !next.starts_with(oidc::LOGIN_PREFIX) && !next.starts_with(oidc::LINK_PREFIX))
            .unwrap_or_else(|| "/admin/".into());
        let flow = SignInFlow::new(next, origin.to_owned());
        self.sign_in
            .start(provider, origin, Purpose::SignIn(flow))
            .await
    }

    /// `POST /admin/profile/oidc/{provider}`, from Mon profil: links the provider's identity to the
    /// signed-in account once its password is given again, so that neither another site nor a
    /// session left open can link an identity.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn oidc_link(
        &self,
        request: &Parts,
        peer: IpAddr,
        config: &Path,
        provider: &str,
        origin: &str,
        form: Bytes,
    ) -> Reply {
        if let Some(reply) = outside_local_mode() {
            return reply;
        }
        let Some(token) = sessions::token(&request.headers) else {
            return sessions::login_required(request, None);
        };
        if !self.sign_in.knows(provider) {
            return plain(StatusCode::NOT_FOUND, "Page introuvable\n");
        }
        let mut password = None;
        let mut app = false;
        for (key, value) in form_urlencoded::parse(&form) {
            match key.as_ref() {
                "current" if password.is_none() => password = Some(value.into_owned()),
                "retour" if !app && value == "app" => app = true,
                _ => return plain(StatusCode::BAD_REQUEST, "Invalid form\n"),
            }
        }
        let password = password.unwrap_or_default();
        let Some(window) = self.reserve_attempt(peer) else {
            return rate_limited();
        };
        let Ok(permit) = self.jobs.try_acquire() else {
            return plain(StatusCode::SERVICE_UNAVAILABLE, "Le serveur est occupé. Réessayez dans un instant.\n");
        };
        let config = config.to_owned();
        let sessions = self.sessions.clone();
        let session = token.clone();
        let local_enabled = self.sign_in.local_enabled();
        let checked = task::spawn_blocking(move || {
            let db = connect(&configured_database(&config)?, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
            let user = match sessions.check(&db, &session, true).ok()? {
                sessions::SessionAccess::Active { user, .. } => user,
                sessions::SessionAccess::Ended(expiry) => return Some(Err(Some(expiry))),
                sessions::SessionAccess::Invalid => return Some(Err(None)),
            };
            let (id, epoch): (i64, i64) = db
                .query_row(
                    "SELECT id,session_epoch FROM users WHERE username=?1 AND external=0 AND enabled=1",
                    [&user],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .ok()?;
            let credential = sessions::password_credential(&db, &user, local_enabled).ok()?;
            let verified = credential.is_some_and(|(hash, current_epoch)| {
                current_epoch == epoch && bcrypt::verify(&password, &hash).unwrap_or(false)
            });
            Some(Ok(if !verified {
                LinkCheck::WrongPassword
            } else if access::last_break_glass(&db, id).ok()? {
                LinkCheck::LastBreakGlass
            } else {
                LinkCheck::Verified { id, epoch }
            }))
        })
        .await;
        drop(permit);
        let notice = |notice: &str| {
            super::setup::redirect(StatusCode::SEE_OTHER, identity_return(app, notice))
        };
        match checked.ok().flatten() {
            None => auth_unavailable(),
            Some(Err(expiry)) => sessions::login_required(request, expiry),
            Some(Ok(LinkCheck::LastBreakGlass)) => notice("last-break-glass"),
            Some(Ok(LinkCheck::WrongPassword)) => notice("wrong-password"),
            Some(Ok(LinkCheck::Verified { id, epoch })) => {
                self.refund_attempt(peer, window);
                let purpose = Purpose::Link {
                    user_id: id,
                    epoch,
                    session: token,
                    app,
                };
                self.sign_in.start_from_form(provider, origin, purpose).await
            }
        }
    }

    /// `GET /login/oidc/{provider}/callback`: finishes a sign-in or a link.
    pub(super) async fn oidc_callback(&self, request: &Parts, config: &Path, provider: &str) -> Reply {
        if let Some(reply) = outside_local_mode() {
            return reply;
        }
        let query = request.uri.query().unwrap_or_default();
        let oidc::Finished {
            identity,
            groups,
            purpose,
        } = match self.sign_in.finish(provider, &request.headers, query).await {
            Ok(finished) => finished,
            Err(reply) => return reply,
        };
        let Ok(permit) = self.jobs.try_acquire() else {
            return oidc::failure(
                "busy",
                StatusCode::SERVICE_UNAVAILABLE,
                "La console est occupée. Recommencez la connexion.",
            );
        };
        let config = config.to_owned();
        let sessions = self.sessions.clone();
        let sign_in = self.sign_in.clone();
        let rights = self.rights.clone();
        let result = task::spawn_blocking(move || {
            // La connexion met à jour les droits tirés des groupes.
            let _changing = rights.write().unwrap_or_else(PoisonError::into_inner);
            let db_path = configured_database(&config)?;
            let mut db = connect(&db_path, OpenFlags::SQLITE_OPEN_READ_WRITE).ok()?;
            match purpose {
                Purpose::SignIn(flow) => finish_oidc_sign_in(
                    &mut db, &db_path, &sessions, &sign_in, flow, identity, groups,
                ),
                Purpose::Link {
                    user_id,
                    epoch,
                    session,
                    app,
                } => {
                    if !matches!(
                        sessions.check(&db, &session, false).ok()?,
                        sessions::SessionAccess::Active { .. }
                    ) {
                        return Some(OidcStep::Reply(oidc::failure(
                            "expired",
                            StatusCode::CONFLICT,
                            "Votre session TWT Deploy a pris fin pendant la liaison. Reconnectez-vous puis recommencez.",
                        )));
                    }
                    let notice = match oidc::link_signed_in(
                        &mut db, identity, groups, &sign_in, user_id, epoch,
                    ).ok()? {
                        oidc::ProfileLink::AccountChanged => {
                            return Some(OidcStep::Reply(oidc::failure(
                                "changed",
                                StatusCode::CONFLICT,
                                "Votre compte a changé pendant la liaison. Reconnectez-vous puis recommencez.",
                            )))
                        }
                        oidc::ProfileLink::LastBreakGlass => "last-break-glass",
                        oidc::ProfileLink::Done(oidc::Link::LinkedElsewhere) => "linked-elsewhere",
                        oidc::ProfileLink::Done(_) => "linked",
                    };
                    let mut reply = ui::guest_continue(
                        "Mon profil",
                        "<p>Retour à votre profil.</p>",
                        &identity_return(app, notice),
                    );
                    oidc::forget_pending(&mut reply);
                    Some(OidcStep::Reply(reply))
                }
            }
        })
        .await;
        drop(permit);
        match result.ok().flatten() {
            Some(OidcStep::Reply(reply)) => reply,
            Some(OidcStep::Confirm(provider, flow)) => {
                let origin = flow.origin.clone();
                self.sign_in
                    .start(&provider, &origin, Purpose::SignIn(flow))
                    .await
            }
            None => busy(auth_unavailable()),
        }
    }

    pub(super) async fn logout(&self, headers: &hyper::HeaderMap) -> Reply {
        match std::env::var("AUTH_MODE").unwrap_or_default().as_str() {
            "" | "local" => {}
            "authentik" => return sso_required(),
            _ => return auth_unavailable(),
        }
        if let Some(token) = sessions::token(headers) {
            let sessions = self.sessions.clone();
            if !task::spawn_blocking(move || sessions.remove(&token))
                .await
                .is_ok_and(|result| result.is_ok())
            {
                return auth_unavailable();
            }
        }
        sessions::cookie("", "/login")
    }

    pub(super) async fn serve(
        &self,
        request: &Parts,
        peer: IpAddr,
        config: &Path,
        action: Action,
    ) -> Reply {
        let identity = match std::env::var("AUTH_MODE").unwrap_or_default().as_str() {
            "" | "local" => {
                let token = sessions::token(&request.headers);
                let use_basic = request.headers.contains_key(AUTHORIZATION)
                    && !(token.is_some() && sessions::browser_request(&request.headers));
                if use_basic {
                    let Some((username, password)) =
                        single(&request.headers, AUTHORIZATION.as_str()).and_then(credentials)
                    else {
                        return sessions::login_required(request, None);
                    };
                    Identity::Basic(username, password)
                } else if let Some(token) = token {
                    Identity::Session(token)
                } else {
                    return sessions::login_required(request, None);
                }
            }
            "authentik" => {
                let Some(user) = self.proxies.identity(peer, &request.headers) else {
                    return sso_required();
                };
                Identity::Forwarded(user.to_owned())
            }
            _ => return auth_unavailable(),
        };
        let api_read = request.uri.path().starts_with(super::console_api::PREFIX)
            && matches!(request.method, hyper::Method::GET | hyper::Method::HEAD);
        let limit = if api_read { &self.api_reads } else { &self.jobs };
        let Ok(_permit) = limit.try_acquire() else {
            return plain(StatusCode::SERVICE_UNAVAILABLE, "Le serveur est occupé. Réessayez dans un instant.\n");
        };
        let changing_password = matches!(&action, Action::Profile(Some(_)))
            || matches!(&action, Action::ApiAccounts(route) if route.changes_password());
        let window = if changing_password || matches!(identity, Identity::Basic(..)) {
            let Some(window) = self.reserve_attempt(peer) else {
                return rate_limited();
            };
            Some(window)
        } else {
            None
        };
        let sessions = self.sessions.clone();
        let profile_token = match &identity {
            Identity::Session(token) if changing_password => Some(token.clone()),
            _ => None,
        };
        let login_required = matches!(identity, Identity::Session(_) | Identity::Basic(..))
            .then(|| sessions::login_required(request, None));
        let activity = if matches!(action, Action::Session) {
            request.method == hyper::Method::POST
        } else {
            sessions::user_navigation(&request.headers)
        };
        let page = request
            .uri
            .query()
            .and_then(|query| {
                form_urlencoded::parse(query.as_bytes()).find_map(|(key, value)| {
                    (key == "page").then(|| value.parse::<u32>().ok()).flatten()
                })
            })
            .unwrap_or(1)
            .max(1);
        let config = config.to_owned();
        let path = request.uri.path().to_owned();
        let method = request.method.clone();
        let query = request.uri.query().unwrap_or_default().to_owned();
        let wants_json = request
            .headers
            .get(ACCEPT)
            .is_some_and(|value| value == "application/json");
        let sign_in = self.sign_in.clone();
        let rights = self.rights.clone();
        let reply = task::spawn_blocking(move || {
            let writes = !matches!(method, hyper::Method::GET | hyper::Method::HEAD);
            let _changing = (writes && action.changes_rights())
                .then(|| rights.write().unwrap_or_else(PoisonError::into_inner));
            let _acting = (writes && action.acts_on_devices())
                .then(|| rights.read().unwrap_or_else(PoisonError::into_inner));
            let mut authenticated = false;
            let mut session_ended = None;
            let reply = (|| {
                let db_path = configured_database(&config)?;
                let db = connect(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
                let (username, external, remaining) = match identity {
                    Identity::Basic(username, password) => {
                        if !sessions::password_credential(&db, &username, sign_in.local_enabled())
                            .ok()?
                            .is_some_and(|(hash, _)| bcrypt::verify(password, &hash).unwrap_or(false))
                            || super::groups::manages(&db, &username, &sign_in).ok()?
                        {
                            return login_required;
                        }
                        (username, false, None)
                    }
                    Identity::Session(token) => match sessions.check(&db, &token, activity).ok()? {
                        sessions::SessionAccess::Active { user, remaining } => {
                            (user, false, Some(remaining))
                        }
                        sessions::SessionAccess::Ended(expiry) => {
                            session_ended = Some(expiry);
                            return None;
                        }
                        sessions::SessionAccess::Invalid => return login_required,
                    },
                    Identity::Forwarded(username) => (username, true, None),
                };
                authenticated = true;
                if matches!(action, Action::Session) {
                    return Some(match remaining {
                        Some(remaining) => super::jobs::json_reply(
                            StatusCode::OK,
                            serde_json::json!({ "remaining": remaining }),
                        ).ok()?,
                        None => plain(StatusCode::FORBIDDEN, "Local browser session required\n"),
                    });
                }
                let Some(account) = access::account(&db, &username, external).ok()? else {
                    return Some(access::denied());
                };
                let _navigation = ui::navigation_for(&account, remaining);
                if action
                    .permission(&method)
                    .is_some_and(|permission| !account.allows(permission))
                    && !(account.allows(Permission::ImagesEdit)
                        && action.follows_media_import(&db).unwrap_or(false))
                {
                    return Some(if path.starts_with("/api/") {
                        access::denied()
                    } else {
                        let mut response = ui::page(
                            ConsoleSection::Tokens,
                            "Accès réservé",
                            &format!(r#"<p>Votre compte ne dispose pas du droit nécessaire.</p><p><a href="{}">Revenir à vos rubriques</a></p>"#, ui::home(&account)),
                        );
                        *response.status_mut() = StatusCode::FORBIDDEN;
                        response
                    });
                }
                if matches!(action, Action::Home) {
                    return Some(super::setup::redirect(StatusCode::FOUND, ui::home(&account)));
                }
                if let Action::Users(form) = &action {
                    return access::users(&db, &db_path, &account, form.as_deref(), &sign_in).ok();
                }
                if matches!(action, Action::Notifications) {
                    return super::notifications::feed(&db, &account, query == "app").ok();
                }
                if matches!(action, Action::Me) {
                    return super::console_api::me(&db, &account, &sign_in).ok();
                }
                if let Action::ApiDevices(route) = &action {
                    return route.serve(&db, &db_path, &account, &query).ok();
                }
                if let Action::ApiDeviceActions(route) = &action {
                    return route.serve(&db_path, &username).ok();
                }
                if let Action::ApiInstall(route, library, client) = &action {
                    return route.serve(&db, &db_path, &account, library, *client).ok();
                }
                if let Action::ApiActivity(route, catalog) = &action {
                    return route.serve(&db, &db_path, &account, catalog, &query).ok();
                }
                if let Action::ApiJobs(route) = &action {
                    return route.serve(&db, &db_path, &account, &query).ok();
                }
                if let Action::ApiSettings(route, context) = &action {
                    return route.serve(&db, &db_path, &account, &username, context).ok();
                }
                if let Action::ApiApplications(route) = &action {
                    return route.serve(&db, &db_path, &account).ok();
                }
                if let Action::ApiAnsible(route) = &action {
                    return route.serve(&db, &db_path, &account).ok();
                }
                if let Action::ApiAccounts(route) = &action {
                    return route
                        .serve(&db, &db_path, &account, &sign_in, &sessions, profile_token.as_deref(), &query)
                        .ok();
                }
                if let Action::ApiPresets(route, root) = &action {
                    return route.serve(&db, &db_path, &account, root).ok();
                }
                if let Action::ApiSystems(route, profile, root) = &action {
                    return route.serve(&db, &db_path, &account, profile.as_deref(), root).ok();
                }
                if let Action::ApiStorage(route) = &action {
                    return route.serve(&db, &db_path, &query).ok();
                }
                if let Action::ApiAlpine(route, http_root) = &action {
                    return route.serve(&db, &db_path, &account, http_root).ok();
                }
                if let Action::ApiHome(address, networks, http_root) = &action {
                    return super::console_api::home::serve(
                        &db, &account, *address, networks.as_deref(), http_root,
                    )
                    .ok();
                }
                if matches!(action, Action::MediaUpload) {
                    return Some(plain(StatusCode::NO_CONTENT, ""));
                }
                if let Action::Overview(address, networks, http_root) = &action {
                    return super::overview::show(
                        &db, &account, *address, networks.as_deref(), http_root, query == "setup=complete",
                    ).ok();
                }
                if let Action::Tokens(form, personal) = &action {
                    return access::tokens(&db, &db_path, &account, form.as_deref(), *personal).ok();
                }
                if let Action::Profile(form) = &action {
                    return match form {
                        Some(form) => super::profile::change_password(
                            &db, &db_path, &account, form, &sessions, profile_token.as_deref(), &sign_in
                        ).ok(),
                        None => super::profile::page(&db, &account, &query, &sign_in).ok(),
                    };
                }
                if let Action::Device(route, form, library) = &action {
                    return route
                        .serve(&db, &db_path, &method, form.as_deref(), &account, library.as_ref())
                        .ok();
                }
                if let Action::Linux(id, root, repositories, form) = &action {
                    return super::devices::linux::serve(
                        &db,
                        &db_path,
                        *id,
                        root,
                        repositories,
                        form.as_deref(),
                        &username,
                        &query,
                    )
                    .ok();
                }
                if let Action::Register(form) = &action {
                    return super::devices::register(&db_path, form.as_deref()).ok();
                }
                if let Action::Bulk(route, form) = &action {
                    return route
                        .serve(&db, &db_path, form.as_deref(), &username, page, &query)
                        .ok();
                }
                if let Action::Activity(view, catalog) = &action {
                    return view.serve(&db, &db_path, (&path, &query), page, catalog, &account).ok();
                }
                if let Action::Jobs(view) = &action {
                    return view.serve(&db, &db_path, page, &query, &account).ok();
                }
                if let Action::WindowsTarget(id, editions, client, form) = &action {
                    return super::devices::windows::serve(&db, &db_path, *id, editions, *client, account.allows(Permission::Ansible), form.as_deref()).ok();
                }
                if let Action::Windows(editions, form) = &action {
                    return editions.settings(&db, &db_path, form.as_deref()).ok();
                }
                if let Action::Presets(form, winpe_root) = &action {
                    return super::presets::serve(&db, &db_path, form.as_deref(), page, &account, winpe_root).ok();
                }
                if let Action::Preset(route, form, winpe_root) = &action {
                    return super::presets::item(*route, &method, &db, &db_path, form.as_deref(), &account, winpe_root)
                        .ok();
                }
                if let Action::PullPresets = &action {
                    return super::presets::pull(&db_path).ok();
                }
                if let Action::Images(route, form, proxmox) = &action {
                    if matches!(*route, super::images::Route::StorageBrowser) {
                        return super::images::browse_storage(&db, &query).ok();
                    }
                    return Some(super::images::serve(
                        *route,
                        &method,
                        &db,
                        &db_path,
                        page,
                        form.as_deref(),
                        &account,
                        proxmox.as_deref(),
                    ));
                }
                if let Action::ApiSetup(route) = &action {
                    return route.serve(&db, &db_path, &username).ok();
                }
                if let Action::Setup(endpoint, form, app) = &action {
                    return Some(super::onboarding::serve(
                        &db,
                        &db_path,
                        endpoint,
                        form.as_deref(),
                        *app,
                    ));
                }
                if let Action::Acme(tls, form) = &action {
                    return Some(tls.configure_acme(form));
                }
                if let Action::Certificates(tls, form) = &action {
                    return Some(match form {
                        Some(data) => tls.import(data),
                        None => tls.page(),
                    });
                }
                if let Action::Settings(route, form) = action {
                    return route.serve(&db, &db_path, form, wants_json, &account, &query).ok();
                }
                if let Action::ConsolePort(visit) = action {
                    return visit.serve(&db, &username).ok();
                }
                super::fleet::render(&db, &account, page, &query, path == super::fleet::FRAGMENT).ok()
            })();
            (reply, authenticated, session_ended)
        })
        .await;
        match reply {
            Ok((_, _, Some(expiry))) => sessions::login_required(request, Some(expiry)),
            Ok((reply, authenticated, None)) => {
                if authenticated
                    && (!changing_password
                        || reply
                            .as_ref()
                            .is_some_and(|page| {
                                page.status() == StatusCode::SEE_OTHER || page.status().is_success()
                            }))
                {
                    if let Some(window) = window {
                        self.refund_attempt(peer, window);
                    }
                }
                reply.unwrap_or_else(console_unavailable)
            }
            Err(_) => console_unavailable(),
        }
    }

    pub(super) fn reserve_attempt(&self, ip: IpAddr) -> Option<Instant> {
        reserve(&self.attempts, ip)
    }

    /// Provider sign-ins are counted apart, so that they never use up the password attempts a
    /// break-glass account needs.
    fn reserve_start(&self, ip: IpAddr) -> Option<Instant> {
        reserve(&self.starts, ip)
    }

    fn refund_attempt(&self, ip: IpAddr, window: Instant) {
        let Ok(mut attempts) = self.attempts.lock() else {
            return;
        };
        if let Some((started, count)) = attempts.get_mut(&ip) {
            if *started == window {
                *count -= 1;
                if *count == 0 {
                    attempts.remove(&ip);
                }
            }
        }
    }
}

fn reserve(attempts: &Attempts, ip: IpAddr) -> Option<Instant> {
    let mut attempts = attempts.lock().ok()?;
    let now = Instant::now();
    attempts.retain(|_, (started, _)| now.duration_since(*started) < Duration::from_secs(60));
    if attempts.len() >= 512 && !attempts.contains_key(&ip) {
        return None;
    }
    let (started, count) = attempts.entry(ip).or_insert((now, 0));
    if *count >= 20 {
        return None;
    }
    *count += 1;
    Some(*started)
}

/// Why a password did not open a session.
pub(super) enum SignInRefusal {
    Credentials,
    /// The account takes its rights from its groups: it signs in at its provider.
    Directory,
    /// The account changed while its password was being checked.
    Changed,
    Limited,
    Busy,
    Unavailable,
}

/// Whether the account asking to link an identity proved it again.
enum LinkCheck {
    Verified { id: i64, epoch: i64 },
    WrongPassword,
    LastBreakGlass,
}

/// Le retour après la liaison d’une identité : deux adresses fixes, jamais une adresse reçue.
fn identity_return(app: bool, notice: &str) -> String {
    let screen = if app { "/app/#/compte" } else { super::profile::ROUTE };
    format!("{screen}?identity={notice}")
}

/// These refusals are plain text; the React console has a screen for them.
fn busy(mut reply: Reply) -> Reply {
    reply.extensions_mut().insert(oidc::Outcome::Failed("busy"));
    reply
}

/// OIDC works with local sessions: the Authentik proxy mode keeps its own sign-in.
pub(super) fn outside_local_mode() -> Option<Reply> {
    match std::env::var("AUTH_MODE").unwrap_or_default().as_str() {
        "" | "local" => None,
        "authentik" => Some(sso_required()),
        _ => Some(auth_unavailable()),
    }
}

/// Records the sign-in, if the account still has this credential and epoch.
fn touch_login(db: &Connection, username: &str, hash: &str, epoch: i64) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "UPDATE users SET last_login_at=CURRENT_TIMESTAMP WHERE username=?1
         AND COALESCE(managed_password_hash,password_hash)=?2 AND session_epoch=?3 AND enabled=1 AND external=0",
        params![username, hash, epoch],
    )? == 1)
}

pub(super) enum OidcStep {
    Reply(Reply),
    Confirm(String, SignInFlow),
}

pub(super) fn finish_oidc_sign_in(
    db: &mut Connection,
    db_path: &Path,
    sessions: &Sessions,
    sign_in: &SignIn,
    mut flow: SignInFlow,
    identity: ProviderIdentity,
    confirmed: Option<Vec<String>>,
) -> Option<OidcStep> {
    let reply = |reply| Some(OidcStep::Reply(reply));
    let changed = || {
        reply(oidc::failure(
            "changed",
            StatusCode::CONFLICT,
            "Le compte a changé pendant la connexion. Recommencez.",
        ))
    };
    let confirmation = |issuer: &str| {
        sign_in
            .group_providers()
            .find(|(provider, _)| provider.issued(issuer))
            .map(|(provider, _)| provider.name.clone())
    };
    if !flow.accepts(&identity, confirmed.is_some()) {
        if let Some(provider) = flow.retry(&identity).and_then(confirmation) {
            return Some(OidcStep::Confirm(provider, flow));
        }
        return reply(oidc::failure(
            "expired",
            StatusCode::BAD_REQUEST,
            "La confirmation des groupes est invalide ou a expiré. Recommencez la connexion.",
        ));
    }

    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .ok()?;
    let (id, username, hash, epoch) = match oidc::linked_account(&tx, &identity).ok()? {
        oidc::Linked::Active {
            id,
            username,
            hash,
            epoch,
        } => (id, username, hash, epoch),
        oidc::Linked::Disabled => {
            return reply(oidc::failure(
                "disabled",
                StatusCode::FORBIDDEN,
                "Le compte TWT Deploy lié à cette identité est désactivé.",
            ))
        }
        oidc::Linked::Unknown { code } => {
            tx.commit().ok()?;
            return reply(oidc::unknown(&code));
        }
    };
    if !flow.confirm((id, epoch), identity, confirmed) {
        return changed();
    }
    if let Some(issuer) = flow.next_issuer(groups::sources(&tx, id, sign_in).ok()?) {
        let provider = confirmation(issuer)?;
        return Some(OidcStep::Confirm(provider, flow));
    }
    groups::sync(&tx, id, &username, &flow.confirmed, sign_in).ok()?;
    if !touch_login(&tx, &username, &hash, epoch).ok()? {
        return changed();
    }
    tx.commit().ok()?;

    let (token, next) = open_session(
        db, db_path, sessions, username, &hash, epoch, &flow.next, None,
    )?;
    let mut opened = ui::guest_continue("Connexion", "<p>Connexion réussie.</p>", &next);
    opened.extensions_mut().insert(oidc::Outcome::Opened(next));
    sessions::set_cookie(&mut opened, &token);
    oidc::forget_pending(&mut opened);
    reply(opened)
}

/// Opens the usual browser session, whatever proved the identity, and gives its token and the
/// page to open.
#[allow(clippy::too_many_arguments)]
fn open_session(
    db: &Connection,
    db_path: &Path,
    sessions: &Sessions,
    username: String,
    hash: &str,
    epoch: i64,
    next: &str,
    obsolete: Option<&str>,
) -> Option<(String, String)> {
    let account = access::account(db, &username, false).ok()??;
    let setup_pending = account.admin && crate::setting(db, "wizard_completed").ok()? != "1";
    let next = if next == "/admin/inventaire" && !account.allows(Permission::DevicesRead) {
        ui::home(&account).to_owned()
    } else if setup_pending {
        super::onboarding::resume(db, next).ok()?.to_owned()
    } else {
        next.to_owned()
    };
    let idle_minutes = sessions::idle_minutes(db).ok()?;
    let token = sessions
        .issue(username, hash, epoch, idle_minutes, obsolete)
        .ok()?;
    if account.admin && !setup_pending && crate::apt_updates::enabled() {
        let db_path = db_path.to_owned();
        drop(task::spawn_blocking(move || {
            if let Err(error) = super::updates::schedule_automatic_check(&db_path) {
                eprintln!("APT update check at login: {error}");
            }
        }));
    }
    Some((token, next))
}

fn console_unavailable() -> Reply {
    plain(StatusCode::SERVICE_UNAVAILABLE, "Console unavailable\n")
}

fn auth_unavailable() -> Reply {
    plain(
        StatusCode::SERVICE_UNAVAILABLE,
        "Authentication is unavailable\n",
    )
}

fn sso_required() -> Reply {
    plain(
        StatusCode::UNAUTHORIZED,
        "Authentik authentication required\n",
    )
}

fn rate_limited() -> Reply {
    Response::builder()
        .status(StatusCode::TOO_MANY_REQUESTS)
        .header("Retry-After", "60")
        .body(bytes("Try again later\n"))
        .expect("valid rate limit response")
}

fn credentials(value: &str) -> Option<(String, Vec<u8>)> {
    let (scheme, payload) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") || payload.len() > 1024 {
        return None;
    }
    let decoded = STANDARD.decode(payload).ok()?;
    let colon = decoded.iter().position(|byte| *byte == b':')?;
    let (username, password) = decoded.split_at(colon);
    let username = std::str::from_utf8(username).ok()?;
    if username.is_empty() || username.len() > 256 {
        return None;
    }
    Some((username.to_owned(), password[1..].to_vec()))
}

pub(super) fn unauthorized() -> Reply {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(
            WWW_AUTHENTICATE,
            r#"Basic realm="TWT Deploy", charset="UTF-8""#,
        )
        .header("Cache-Control", "no-store")
        .body(bytes("Authentication required\n"))
        .expect("valid challenge response")
}

pub(super) fn escape(output: &mut String, value: &str) {
    for char in value.chars() {
        match char {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(char),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_an_installation_needs_the_right_to_schedule_one() {
        let view = super::super::activity::View::for_route("/actions/3/cancel").unwrap();
        let permission = Action::Activity(view, Default::default()).permission(&hyper::Method::POST);
        assert!(matches!(permission, Some(Permission::Deploy)));
    }
}
