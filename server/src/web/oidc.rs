// SPDX-License-Identifier: AGPL-3.0-only

use super::{access, admin::escape, groups, sessions, setup::redirect, ui, ErrorBox, Reply};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::Bytes,
    header::{HeaderMap, HeaderValue, SET_COOKIE},
    StatusCode,
};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client},
    rt::TokioExecutor,
};
use one_auth::{
    oidc::{BeginOptions, Oidc, PendingLogin},
    settings::ProviderKind,
    AsyncHttpClient, AuthSettings, HttpRequest, HttpResponse, Identity,
};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::{self, Write},
    future::Future,
    pin::Pin,
    sync::Mutex,
    time::{Duration, Instant},
};

pub(super) const LOGIN_PREFIX: &str = "/login/oidc/";
pub(super) const LINK_PREFIX: &str = "/admin/profile/oidc/";
const PENDING_COOKIE: &str = "__Host-pxe-oidc";
// one-auth refuses a pending login after 10 minutes: the cookie and the entry live as long.
const PENDING_LIFETIME: Duration = Duration::from_secs(600);
const MAX_PENDING: usize = 1024;
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PROVIDER_RESPONSE: usize = 1 << 20;
const REQUEST_LIFETIME: i64 = 24 * 60 * 60;
const MAX_REQUESTS: i64 = 500;
// Crockford's base32: no I, L, O or U, so a code read aloud or copied by hand stays unambiguous.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LENGTH: usize = 12;
const UNREACHABLE: &str = "Le fournisseur d’identité ne répond pas. Réessayez plus tard, ou connectez-vous avec un compte de secours.";

/// What a sign-in round trip is for.
pub(super) enum Purpose {
    SignIn(SignInFlow),
    /// `session` is the console session that asked for the link: it must still be open when the
    /// provider answers, so that signing out abandons the link.
    Link {
        user_id: i64,
        epoch: i64,
        session: String,
        /// Demandée depuis la nouvelle console, qui retrouve son écran « Mon compte ».
        app: bool,
    },
}

/// Group confirmations belong to one browser sign-in and expire together.
pub(super) struct SignInFlow {
    pub(super) next: String,
    pub(super) origin: String,
    pub(super) confirmed: Vec<(Identity, Vec<String>)>,
    started: Instant,
    account: Option<(i64, i64)>,
    expected: Option<(String, String)>,
    retried: bool,
}

impl SignInFlow {
    pub(super) fn new(next: String, origin: String) -> Self {
        Self {
            next,
            origin,
            confirmed: Vec::new(),
            started: Instant::now(),
            account: None,
            expected: None,
            retried: false,
        }
    }

    pub(super) fn accepts(&self, identity: &Identity, groups: bool) -> bool {
        self.started.elapsed() < PENDING_LIFETIME
            && self.expected.as_ref().is_none_or(|(issuer, subject)| {
                groups && *issuer == identity.issuer && *subject == identity.subject
            })
    }

    /// The awaited provider answered for another person, whose session was open there. Asks it
    /// once to identify the person again.
    pub(super) fn retry(&mut self, identity: &Identity) -> Option<&str> {
        let (issuer, _) = self.expected.as_ref()?;
        if self.retried || *issuer != identity.issuer || self.started.elapsed() >= PENDING_LIFETIME
        {
            return None;
        }
        self.retried = true;
        Some(issuer)
    }

    pub(super) fn confirm(
        &mut self,
        account: (i64, i64),
        identity: Identity,
        groups: Option<Vec<String>>,
    ) -> bool {
        if self.account.is_some_and(|previous| previous != account) {
            return false;
        }
        self.account = Some(account);
        self.retried = false;
        if let Some(groups) = groups {
            self.confirmed.push((identity, groups));
        }
        true
    }

    pub(super) fn next_issuer(&mut self, sources: Vec<(String, String)>) -> Option<&str> {
        self.expected = sources.into_iter().find(|(issuer, subject)| {
            !self
                .confirmed
                .iter()
                .any(|(identity, _)| identity.issuer == *issuer && identity.subject == *subject)
        });
        self.expected.as_ref().map(|(issuer, _)| issuer.as_str())
    }

    fn reauthenticate(&self) -> Option<String> {
        let (issuer, subject) = self.expected.as_ref()?;
        // A provider with another of this person's identities may still have that session open.
        let shared = self
            .confirmed
            .iter()
            .any(|(identity, _)| identity.issuer == *issuer);
        (self.retried || shared).then(|| subject.clone())
    }
}

/// A round trip that came back verified.
pub(super) struct Finished {
    pub(super) identity: Identity,
    /// The groups the provider sent, when it is set to pass them on; `None` otherwise.
    pub(super) groups: Option<Vec<String>>,
    pub(super) purpose: Purpose,
}

struct Pending {
    login: PendingLogin,
    purpose: Purpose,
    created: Instant,
}

pub(super) struct Provider {
    pub(super) name: String,
    pub(super) label: String,
    issuer: String,
    /// Whether `AUTH_OIDC_<NOM>_GROUPS_CLAIM` is set: the accounts it signs in then take their
    /// rights from their groups.
    pub(super) groups: bool,
}

impl Provider {
    /// Whether this provider issued `issuer`. Authentik's issuers end with a slash that the
    /// settings may omit.
    pub(super) fn issued(&self, issuer: &str) -> bool {
        self.issuer.trim_end_matches('/') == issuer.trim_end_matches('/')
    }
}

/// OIDC sign-in and the `auth.local` switch, read once from the `AUTH_*` settings of one-auth.
pub(super) struct SignIn {
    oidc: Option<Oidc>,
    client: Option<ProviderClient>,
    providers: Vec<Provider>,
    settings_valid: bool,
    local_enabled: bool,
    pending: Mutex<HashMap<String, Pending>>,
}

impl SignIn {
    pub(super) fn from_environment() -> Self {
        Self::new(AuthSettings::from_env())
    }

    pub(super) fn new(settings: Result<AuthSettings, one_auth::Error>) -> Self {
        Self::build(settings).unwrap_or_else(|error| {
            eprintln!(
                "Authentication settings are invalid: provider sign-in is off, and only break-glass accounts can use a password. {error}"
            );
            Self {
                oidc: None,
                client: None,
                providers: Vec::new(),
                settings_valid: false,
                local_enabled: false,
                pending: Mutex::default(),
            }
        })
    }

    fn build(settings: Result<AuthSettings, one_auth::Error>) -> Result<Self, ErrorBox> {
        let settings = settings?;
        let oidc = Oidc::new(&settings.oidc)?;
        let enabled = oidc.is_enabled();
        let client = if enabled {
            Some(
                ProviderClient::new()
                    .map_err(|error| format!("system CA certificates: {error}"))?,
            )
        } else {
            None
        };
        let providers = settings
            .oidc
            .providers
            .iter()
            .map(|provider| Provider {
                name: provider.name.clone(),
                label: provider
                    .label
                    .clone()
                    .unwrap_or_else(|| provider.name.clone()),
                issuer: provider
                    .issuer
                    .clone()
                    .unwrap_or_else(|| match provider.kind {
                        ProviderKind::Github => "https://github.com".into(),
                        ProviderKind::Oidc => String::new(),
                    }),
                groups: provider.groups_claim.is_some(),
            })
            .collect::<Vec<_>>();
        // Identities and group mappings belong to an issuer: two providers of one issuer must
        // read groups alike so either can confirm the groups of the same identity.
        let readers: Vec<_> = providers
            .iter()
            .zip(&settings.oidc.providers)
            .map(|(provider, setting)| {
                (
                    provider.issuer.trim_end_matches('/'),
                    &setting.groups_claim,
                    &provider.name,
                )
            })
            .collect();
        for (index, (issuer, claim, name)) in readers.iter().enumerate() {
            if let Some((_, _, other)) =
                readers[index + 1..]
                    .iter()
                    .find(|(other_issuer, other_claim, _)| {
                        other_issuer == issuer && other_claim != claim
                    })
            {
                return Err(format!(
                    "providers {name} and {other} share an issuer but not their GROUPS_CLAIM setting"
                )
                .into());
            }
        }
        Ok(Self {
            oidc: enabled.then_some(oidc),
            client,
            providers,
            settings_valid: true,
            local_enabled: settings.local.enabled,
            pending: Mutex::default(),
        })
    }

    pub(super) fn enabled(&self) -> bool {
        self.oidc.is_some()
    }

    /// Whether every account with a password may use it. When it is off, only break-glass
    /// administrators may: see `access::BREAK_GLASS`.
    pub(super) fn settings_valid(&self) -> bool {
        self.settings_valid
    }

    pub(super) fn local_enabled(&self) -> bool {
        self.local_enabled
    }

    pub(super) fn providers(&self) -> &[Provider] {
        if self.enabled() {
            &self.providers
        } else {
            &[]
        }
    }

    pub(super) fn knows(&self, provider: &str) -> bool {
        self.providers().iter().any(|known| known.name == provider)
    }

    /// Whether the provider that issued `issuer` passes on groups: an account with such an
    /// identity takes its rights from its groups.
    pub(super) fn reads_groups(&self, issuer: &str) -> bool {
        self.providers()
            .iter()
            .any(|provider| provider.groups && provider.issued(issuer))
    }

    /// The providers that pass on groups, with their issuer as `group_rights` stores it.
    pub(super) fn group_providers(&self) -> impl Iterator<Item = (&Provider, &str)> {
        self.providers()
            .iter()
            .filter(|provider| provider.groups)
            .map(|provider| (provider, provider.issuer.trim_end_matches('/')))
    }

    /// The button label of the provider that issued `issuer`, or the issuer itself.
    pub(super) fn label_for<'a>(&'a self, issuer: &'a str) -> &'a str {
        self.providers
            .iter()
            .find(|provider| provider.issued(issuer))
            .map_or(issuer, |provider| &provider.label)
    }

    /// The provider links and the password notice of the sign-in page.
    pub(super) fn login_options(&self, next: &str) -> String {
        let mut html = String::new();
        if !self.settings_valid {
            html.push_str(r#"<p class="notice" role="alert">La connexion par un fournisseur d’identité est indisponible : ses réglages sont invalides. Le détail figure dans le journal du service. Seuls les comptes de secours peuvent se connecter.</p>"#);
        }
        let providers = self.providers();
        if providers.is_empty() {
            return html;
        }
        let query = if next == "/admin/" {
            String::new()
        } else {
            format!(
                "?next={}",
                form_urlencoded::byte_serialize(next.as_bytes()).collect::<String>()
            )
        };
        html.push_str(r#"<div class="sign-in-providers">"#);
        for provider in providers {
            write!(
                html,
                r#"<a class="button" href="{LOGIN_PREFIX}{}{}">Se connecter avec "#,
                provider.name,
                escaped(&query)
            )
            .expect("write to String");
            escape(&mut html, &provider.label);
            html.push_str("</a>");
        }
        html.push_str("</div>");
        html
    }

    /// Starts a round trip to `provider`, whose callback is on `origin`, from a link: a
    /// redirection to the provider.
    pub(super) async fn start(&self, provider: &str, origin: &str, purpose: Purpose) -> Reply {
        match self.begin(provider, origin, purpose).await {
            Ok((url, key)) => {
                let mut reply = redirect(StatusCode::SEE_OTHER, url);
                pending_cookie(&mut reply, &key);
                reply
            }
            Err(reply) => reply,
        }
    }

    /// Starts a round trip from a form. The console's `form-action 'self'` forbids redirecting a
    /// form submission to the provider, so a page moves on to it.
    pub(super) async fn start_from_form(
        &self,
        provider: &str,
        origin: &str,
        purpose: Purpose,
    ) -> Reply {
        match self.begin(provider, origin, purpose).await {
            Ok((url, key)) => {
                let mut reply = ui::guest_continue(
                    "Fournisseur d’identité",
                    "<p>Redirection vers le fournisseur d’identité.</p>",
                    &url,
                );
                pending_cookie(&mut reply, &key);
                reply
            }
            Err(reply) => reply,
        }
    }

    /// The authorization URL and the key of the browser's pending sign-in cookie.
    async fn begin(
        &self,
        provider: &str,
        origin: &str,
        purpose: Purpose,
    ) -> Result<(String, String), Reply> {
        let (Some(oidc), Some(client)) = (&self.oidc, &self.client) else {
            return Err(failure(
                "absent",
                StatusCode::NOT_FOUND,
                "Aucun fournisseur d’identité n’est configuré.",
            ));
        };
        if !self.knows(provider) {
            return Err(failure(
                "absent",
                StatusCode::NOT_FOUND,
                "Ce fournisseur d’identité n’est pas configuré.",
            ));
        }
        let callback = format!("{origin}{LOGIN_PREFIX}{provider}/callback");
        let options = BeginOptions {
            reauthenticate: match &purpose {
                Purpose::SignIn(flow) => flow.reauthenticate(),
                Purpose::Link { .. } => None,
            },
            ..BeginOptions::default()
        };
        let begin = match oidc.begin(client, provider, &callback, options).await {
            Ok(begin) => begin,
            Err(error) => {
                eprintln!("OIDC sign-in with {provider} could not start: {error}");
                return Err(failure("unreachable", StatusCode::BAD_GATEWAY, UNREACHABLE));
            }
        };
        let unavailable = || {
            failure(
                "busy",
                StatusCode::SERVICE_UNAVAILABLE,
                "La connexion est momentanément indisponible.",
            )
        };
        let Ok(key) = crate::random_token() else {
            return Err(unavailable());
        };
        if !self.keep(
            key.clone(),
            Pending {
                login: begin.pending,
                purpose,
                created: Instant::now(),
            },
        ) {
            return Err(unavailable());
        }
        Ok((begin.authorization_url, key))
    }

    /// Checks the callback of the round trip that this browser started. The pending login is
    /// found through the browser's cookie, never through `state`, and used once.
    pub(super) async fn finish(
        &self,
        provider: &str,
        headers: &HeaderMap,
        query: &str,
    ) -> Result<Finished, Reply> {
        let (Some(oidc), Some(client)) = (&self.oidc, &self.client) else {
            return Err(failure(
                "absent",
                StatusCode::NOT_FOUND,
                "Aucun fournisseur d’identité n’est configuré.",
            ));
        };
        let Some(pending) =
            sessions::token_named(headers, PENDING_COOKIE).and_then(|key| self.take(&key))
        else {
            return Err(failure(
                "expired",
                StatusCode::BAD_REQUEST,
                "Cette connexion a expiré, a déjà servi ou a commencé dans un autre navigateur. Recommencez.",
            ));
        };
        match oidc.finish(client, provider, pending.login, query).await {
            Ok(login) => Ok(Finished {
                groups: self
                    .providers()
                    .iter()
                    .any(|known| known.name == provider && known.groups)
                    .then_some(login.groups),
                identity: login.identity,
                purpose: pending.purpose,
            }),
            Err(error) => {
                eprintln!("OIDC sign-in with {provider} refused: {error}");
                Err(refused(&error))
            }
        }
    }

    fn keep(&self, key: String, pending: Pending) -> bool {
        let Ok(mut entries) = self.pending.lock() else {
            return false;
        };
        entries.retain(|_, entry| entry.created.elapsed() < PENDING_LIFETIME);
        if entries.len() >= MAX_PENDING {
            // Under a flood of starts, the oldest round trip gives way rather than every new one.
            let oldest = entries
                .iter()
                .min_by_key(|(_, entry)| entry.created)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                entries.remove(&oldest);
            }
        }
        entries.insert(key, pending);
        true
    }

    fn take(&self, key: &str) -> Option<Pending> {
        self.pending
            .lock()
            .ok()?
            .remove(key)
            .filter(|entry| entry.created.elapsed() < PENDING_LIFETIME)
    }
}

pub(super) enum Route<'a> {
    Start(&'a str),
    Callback(&'a str),
    Link(&'a str),
}

pub(super) fn route(path: &str) -> Option<Route<'_>> {
    let route = if let Some(rest) = path.strip_prefix(LOGIN_PREFIX) {
        match rest.strip_suffix("/callback") {
            Some(name) => Route::Callback(name),
            None => Route::Start(rest),
        }
    } else {
        Route::Link(path.strip_prefix(LINK_PREFIX)?)
    };
    let (Route::Start(name) | Route::Callback(name) | Route::Link(name)) = route;
    valid_name(name).then_some(route)
}

/// A provider name as one-auth allows it, checked before it reaches a log or a URL.
fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
}

fn escaped(value: &str) -> String {
    let mut html = String::new();
    escape(&mut html, value);
    html
}

fn pending_cookie(reply: &mut Reply, key: &str) {
    let age = if key.is_empty() {
        0
    } else {
        PENDING_LIFETIME.as_secs()
    };
    let value =
        format!("{PENDING_COOKIE}={key}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={age}");
    reply.headers_mut().append(
        SET_COOKIE,
        HeaderValue::from_str(&value).expect("valid pending login cookie"),
    );
}

/// Clears the pending login cookie: it is used once, whatever the outcome.
pub(super) fn forget_pending(reply: &mut Reply) {
    pending_cookie(reply, "");
}

/// How a round trip ended, carried by its page for the React console, which shows its own.
#[derive(Clone)]
pub(super) enum Outcome {
    Failed(&'static str),
    Unknown(String),
    Opened(String),
}

/// The page shown when a provider's answer is not accepted.
fn refused(error: &one_auth::Error) -> Reply {
    match error {
        one_auth::Error::Denied { .. } => {
            failure("denied", StatusCode::FORBIDDEN, "Le fournisseur d’identité a refusé la connexion.")
        }
        one_auth::Error::Unreachable { .. }
        | one_auth::Error::Status { .. }
        | one_auth::Error::Unreadable { .. } => failure("unreachable", StatusCode::BAD_GATEWAY, UNREACHABLE),
        // Unreadable groups refuse the sign-in rather than grant none: the rights
        // they carry must not lapse or linger because of a broken mapping.
        one_auth::Error::InvalidGroups => failure(
            "groups",
            StatusCode::FORBIDDEN,
            "Les groupes transmis par le fournisseur d’identité sont illisibles : la connexion est refusée. Un administrateur doit corriger le fournisseur (liste de noms attendue ; Entra ID n’en transmet plus au-delà de 200).",
        ),
        one_auth::Error::WrongAccount => failure(
            "person",
            StatusCode::BAD_REQUEST,
            "Une autre personne est connectée chez ce fournisseur d’identité. Déconnectez-la, puis recommencez.",
        ),
        _ => failure(
            "invalid",
            StatusCode::BAD_REQUEST,
            "La réponse du fournisseur d’identité est invalide. Recommencez la connexion.",
        ),
    }
}

pub(super) fn failure(cause: &'static str, status: StatusCode, message: &str) -> Reply {
    let mut html = String::from(r#"<p class="notice" role="alert">"#);
    escape(&mut html, message);
    html.push_str(r#"</p><p><a href="/login">Revenir à la connexion</a></p>"#);
    let mut reply = ui::guest("Connexion impossible", &html, status);
    reply.extensions_mut().insert(Outcome::Failed(cause));
    forget_pending(&mut reply);
    reply
}

/// The page shown to a person whose identity is linked to no account.
pub(super) fn unknown(code: &str) -> Reply {
    let html = format!(
        r#"<p class="notice" role="alert">Aucun compte TWT Deploy n’est lié à cette identité.</p>
<p>Transmettez ce code de liaison à un administrateur. Il le saisira dans Comptes et droits pour vous ouvrir l’accès. Le code est valable 24 heures et ne donne aucun accès par lui-même.</p>
<p class="sign-in-code"><code>{code}</code></p><p><a href="/login">Revenir à la connexion</a></p>"#
    );
    let mut reply = ui::guest("Accès à demander", &html, StatusCode::FORBIDDEN);
    reply.extensions_mut().insert(Outcome::Unknown(code.to_owned()));
    forget_pending(&mut reply);
    reply
}

/// The account linked to a verified identity.
pub(super) enum Linked {
    Active {
        id: i64,
        username: String,
        hash: String,
        epoch: i64,
    },
    Disabled,
    Unknown {
        code: String,
    },
}

pub(super) fn linked_account(db: &Connection, identity: &Identity) -> Result<Linked, ErrorBox> {
    let found = db
        .query_row(
            "SELECT u.id,u.username,COALESCE(u.managed_password_hash,u.password_hash),u.session_epoch,u.enabled
             FROM user_identities i JOIN users u ON u.id=i.user_id
             WHERE i.issuer=?1 AND i.subject=?2 AND u.external=0",
            params![identity.issuer, identity.subject],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, bool>(4)?)),
        )
        .optional()?;
    Ok(match found {
        Some((id, username, hash, epoch, true)) => Linked::Active {
            id,
            username,
            hash,
            epoch,
        },
        Some(_) => Linked::Disabled,
        None => Linked::Unknown {
            code: request_code(db, identity)?,
        },
    })
}

/// Records the identity of a refused person under a new code, replacing any older code of theirs.
fn request_code(db: &Connection, identity: &Identity) -> Result<String, ErrorBox> {
    let mut random = [0u8; 8];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| "random code unavailable")?;
    let bits = u64::from_le_bytes(random);
    let code: String = (0..CODE_LENGTH)
        .map(|index| CODE_ALPHABET[((bits >> (index * 5)) & 31) as usize] as char)
        .collect();
    db.execute(
        "DELETE FROM identity_requests WHERE expires_at<=unixepoch() OR (issuer=?1 AND subject=?2)",
        params![identity.issuer, identity.subject],
    )?;
    db.execute(
        "DELETE FROM identity_requests WHERE code_hash IN
           (SELECT code_hash FROM identity_requests ORDER BY expires_at DESC LIMIT -1 OFFSET ?1)",
        [MAX_REQUESTS - 1],
    )?;
    db.execute(
        "INSERT INTO identity_requests(code_hash,issuer,subject,expires_at) VALUES(?1,?2,?3,unixepoch()+?4)",
        params![code_hash(&code).as_slice(), identity.issuer, identity.subject, REQUEST_LIFETIME],
    )?;
    Ok(format!("{}-{}-{}", &code[..4], &code[4..8], &code[8..]))
}

fn code_hash(code: &str) -> [u8; 32] {
    Sha256::digest(code.as_bytes()).into()
}

/// Reads a code as typed: case, spaces and dashes do not matter, and the letters that
/// Crockford's base32 leaves out stand for the digits they look like.
fn normalized_code(raw: &str) -> Option<String> {
    let code: String = raw
        .chars()
        .filter(|char| !matches!(char, '-' | ' '))
        .map(|char| match char.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect();
    (code.len() == CODE_LENGTH && code.bytes().all(|byte| CODE_ALPHABET.contains(&byte)))
        .then_some(code)
}

/// Consumes a code and gives the identity it designates, if it is valid and not expired.
pub(super) fn redeem(db: &Connection, raw: &str) -> rusqlite::Result<Option<(String, String)>> {
    let Some(code) = normalized_code(raw) else {
        return Ok(None);
    };
    db.query_row(
        "DELETE FROM identity_requests WHERE code_hash=?1 AND expires_at>unixepoch() RETURNING issuer,subject",
        [code_hash(&code).as_slice()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Link {
    Linked,
    AlreadyLinked,
    LinkedElsewhere,
}

/// Links (`issuer`, `subject`) to `user_id`. An identity belongs to one account at most.
pub(super) fn link(
    db: &Connection,
    user_id: i64,
    issuer: &str,
    subject: &str,
) -> rusqlite::Result<Link> {
    let owner: Option<i64> = db
        .query_row(
            "SELECT user_id FROM user_identities WHERE issuer=?1 AND subject=?2",
            params![issuer, subject],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match owner {
        Some(owner) if owner == user_id => Link::AlreadyLinked,
        Some(_) => Link::LinkedElsewhere,
        None => {
            db.execute(
                "INSERT INTO user_identities(user_id,issuer,subject) VALUES(?1,?2,?3)",
                params![user_id, issuer, subject],
            )?;
            db.execute(
                "DELETE FROM identity_requests WHERE issuer=?1 AND subject=?2",
                params![issuer, subject],
            )?;
            Link::Linked
        }
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ProfileLink {
    Done(Link),
    AccountChanged,
    LastBreakGlass,
}

/// Links the identity a signed-in person just proved, from Mon profil.
pub(super) fn link_signed_in(
    db: &mut Connection,
    identity: Identity,
    confirmed: Option<Vec<String>>,
    sign_in: &SignIn,
    user_id: i64,
    epoch: i64,
) -> Result<ProfileLink, ErrorBox> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let Some(username) = tx
        .query_row(
            "SELECT username FROM users WHERE id=?1 AND enabled=1 AND external=0 AND session_epoch=?2",
            params![user_id, epoch],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(ProfileLink::AccountChanged);
    };
    let had_break_glass = access::break_glass_exists(&tx)?;
    let outcome = link(&tx, user_id, &identity.issuer, &identity.subject)?;
    if outcome == Link::LinkedElsewhere {
        return Ok(ProfileLink::Done(outcome));
    }
    if outcome == Link::Linked {
        if had_break_glass && !access::break_glass_exists(&tx)? {
            return Ok(ProfileLink::LastBreakGlass);
        }
        access::record_as(
            &tx,
            &username,
            "identity.link",
            &format!("{username} · {}", identity.issuer),
        )?;
    }
    if let Some(confirmed) = confirmed {
        groups::sync(&tx, user_id, &username, &[(identity, confirmed)], sign_in)?;
    }
    tx.commit()?;
    Ok(ProfileLink::Done(outcome))
}

/// The HTTP client one-auth reaches providers with: no redirection, 10 seconds and 1 MiB at most
/// per response, and the system's certificate authorities.
#[derive(Clone)]
pub(super) struct ProviderClient(Client<HttpsConnector<HttpConnector>, Full<Bytes>>);

impl ProviderClient {
    fn new() -> std::io::Result<Self> {
        // Plain HTTP stays possible for one-auth's loopback test issuers; it refuses it elsewhere.
        let connector = HttpsConnectorBuilder::new()
            .with_native_roots()?
            .https_or_http()
            .enable_http1()
            .build();
        Ok(Self(Client::builder(TokioExecutor::new()).build(connector)))
    }
}

#[derive(Debug)]
pub(super) struct ProviderError(String);

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProviderError {}

fn describe(error: &dyn std::error::Error) -> ProviderError {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        write!(message, ": {cause}").expect("write to String");
        source = cause.source();
    }
    ProviderError(message)
}

impl<'c> AsyncHttpClient<'c> for ProviderClient {
    type Error = ProviderError;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, ProviderError>> + Send + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let request = hyper::Request::from_parts(parts, Full::new(Bytes::from(body)));
            let response = tokio::time::timeout(PROVIDER_TIMEOUT, self.0.request(request))
                .await
                .map_err(|_| ProviderError("no answer within 10 seconds".into()))?
                .map_err(|error| describe(&error))?;
            let (parts, body) = response.into_parts();
            let body = tokio::time::timeout(
                PROVIDER_TIMEOUT,
                Limited::new(body, MAX_PROVIDER_RESPONSE).collect(),
            )
            .await
            .map_err(|_| ProviderError("the response took more than 10 seconds".into()))?
            .map_err(|error| describe(error.as_ref()))?
            .to_bytes();
            Ok(hyper::Response::from_parts(parts, body.to_vec()))
        })
    }
}

#[cfg(test)]
mod tests;
