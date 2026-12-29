// SPDX-License-Identifier: AGPL-3.0-only

use super::super::{
    access,
    admin::{Action, Console},
    sessions::{SessionAccess, Sessions},
    testing::{html, DatabaseFile},
};
use super::*;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use hyper::{
    body::Incoming, header::LOCATION, http::request::Parts, server::conn::http1,
    service::service_fn, Method, Request, Response,
};
use hyper_util::rt::TokioIo;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    fs,
    net::{IpAddr, Ipv4Addr},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::net::TcpListener;

const CLIENT_ID: &str = "pxe-tools";
const PEER: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const ORIGIN: &str = "https://console.test";
const SESSION_COOKIE: &str = "__Host-pxe-session";
const PASSWORD: &str = "un mot de passe de test";

fn signing_key() -> EcdsaKeyPair {
    let random = SystemRandom::new();
    let document = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, document.as_ref(), &random).unwrap()
}

/// An OpenID provider on 127.0.0.1 whose token endpoint answers with the ID token a test hands
/// it, once.
struct FakeProvider {
    issuer: String,
    key: EcdsaKeyPair,
    id_token: Arc<Mutex<Option<String>>>,
    server: tokio::task::JoinHandle<()>,
}

impl FakeProvider {
    async fn start() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let key = signing_key();
        let point = key.public_key().as_ref();
        let keys = json!({"keys": [{
            "kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": "test",
            "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&point[33..65]),
        }]})
        .to_string();
        let discovery = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/keys"),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["ES256"],
        })
        .to_string();
        let id_token = Arc::new(Mutex::new(None::<String>));
        let answers = Arc::new((discovery, keys, id_token.clone()));
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let answers = answers.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request: Request<Incoming>| {
                        let answers = answers.clone();
                        async move {
                            let (discovery, keys, id_token) = &*answers;
                            let (status, body) = match (request.method(), request.uri().path()) {
                                (&Method::GET, "/.well-known/openid-configuration") => {
                                    (200, discovery.clone())
                                }
                                (&Method::GET, "/keys") => (200, keys.clone()),
                                (&Method::POST, "/token") => match id_token.lock().unwrap().take() {
                                    Some(token) => (
                                        200,
                                        json!({"access_token": "access", "token_type": "Bearer",
                                               "expires_in": 300, "id_token": token})
                                        .to_string(),
                                    ),
                                    None => (400, json!({"error": "invalid_grant"}).to_string()),
                                },
                                _ => (404, String::new()),
                            };
                            Ok::<_, Infallible>(
                                Response::builder()
                                    .status(status)
                                    .header("content-type", "application/json")
                                    .body(Full::new(Bytes::from(body)))
                                    .unwrap(),
                            )
                        }
                    });
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Self {
            issuer,
            key,
            id_token,
            server,
        }
    }

    /// The claims of a valid ID token for `subject`, in answer to the round trip of `nonce`.
    fn claims(&self, subject: &str, nonce: &str) -> Value {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        json!({"iss": self.issuer, "sub": subject, "aud": CLIENT_ID, "iat": now, "exp": now + 300,
               "nonce": nonce})
    }

    fn issue(&self, claims: &Value) {
        self.issue_signed(claims, &self.key);
    }

    fn issue_signed(&self, claims: &Value, key: &EcdsaKeyPair) {
        let header = json!({"alg": "ES256", "typ": "JWT", "kid": "test"}).to_string();
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let signature = key.sign(&SystemRandom::new(), signed.as_bytes()).unwrap();
        *self.id_token.lock().unwrap() = Some(format!(
            "{signed}.{}",
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        ));
    }
}

impl Drop for FakeProvider {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn sign_in(issuer: &str, local_enabled: bool, groups: bool) -> SignIn {
    let mut variables = HashMap::from([
        ("AUTH_OIDC_PROVIDERS", "test".to_owned()),
        ("AUTH_OIDC_TEST_ISSUER", issuer.to_owned()),
        ("AUTH_OIDC_TEST_CLIENT_ID", CLIENT_ID.to_owned()),
        (
            "AUTH_OIDC_TEST_CLIENT_SECRET",
            crate::random_token().unwrap(),
        ),
        ("AUTH_OIDC_TEST_LABEL", "Fournisseur de test".to_owned()),
        ("AUTH_LOCAL_ENABLED", local_enabled.to_string()),
    ]);
    if groups {
        variables.insert("AUTH_OIDC_TEST_GROUPS_CLAIM", "groups".to_owned());
    }
    SignIn::new(AuthSettings::from_vars(|name| variables.get(name).cloned()))
}

/// A console with its database and session directory, and the round trips a browser makes.
///
/// Accounts: `root`, the only break-glass administrator; `alice`, linked to `alice-sub` and
/// without a password; `dave`, with a password and no identity.
struct Bench {
    provider: Option<FakeProvider>,
    issuer: String,
    local_enabled: bool,
    groups: bool,
    database: DatabaseFile,
    root: PathBuf,
    config: PathBuf,
    console: Console,
}

struct Started {
    cookie: String,
    state: String,
    nonce: String,
}

impl Bench {
    async fn new() -> Self {
        let provider = FakeProvider::start().await;
        let issuer = provider.issuer.clone();
        Self::with(Some(provider), issuer, true)
    }

    /// A provider set to pass on the `groups` claim.
    async fn with_groups() -> Self {
        let provider = FakeProvider::start().await;
        let issuer = provider.issuer.clone();
        let mut bench = Self::with(Some(provider), issuer, true);
        bench.groups = true;
        bench.console = Console::for_tests(
            Sessions::at(bench.root.join("sessions")),
            sign_in(&bench.issuer, true, true),
        );
        bench
    }

    /// A provider that no longer answers.
    async fn provider_down(local_enabled: bool) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        Self::with(None, issuer, local_enabled)
    }

    fn with(provider: Option<FakeProvider>, issuer: String, local_enabled: bool) -> Self {
        let hash = bcrypt::hash(PASSWORD, 4).unwrap();
        let database =
            DatabaseFile::new("INSERT INTO settings(key,value) VALUES('wizard_completed','1');");
        database
            .open()
            .execute_batch(&format!(
                "INSERT INTO users(id,username,password_hash,is_admin) VALUES(1,'root','{hash}',1);
                 INSERT INTO users(id,username,password_hash) VALUES(2,'alice','!');
                 INSERT INTO users(id,username,password_hash) VALUES(3,'dave','{hash}');
                 INSERT INTO user_identities(user_id,issuer,subject) VALUES(2,'{issuer}','alice-sub');"
            ))
            .unwrap();
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-oidc-{}",
            crate::random_hex::<8>().unwrap()
        ));
        let sessions = root.join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o700)).unwrap();
        let config = root.join("database.json");
        fs::write(
            &config,
            json!({"driver": "sqlite", "path": database.0}).to_string(),
        )
        .unwrap();
        let console = Console::for_tests(
            Sessions::at(sessions),
            sign_in(&issuer, local_enabled, false),
        );
        Self {
            provider,
            issuer,
            local_enabled,
            groups: false,
            database,
            root,
            config,
            console,
        }
    }

    fn provider(&self) -> &FakeProvider {
        self.provider.as_ref().expect("a running provider")
    }

    async fn start(&self) -> Started {
        let reply = self
            .console
            .oidc_start(&get("/login/oidc/test", None), PEER, "test", ORIGIN)
            .await;
        self.started(reply)
    }

    /// The round trip that `reply` starts, by a redirection or, after a form, by a page that
    /// moves on to the provider.
    fn started(&self, reply: Reply) -> Started {
        let key = cookie(&reply, PENDING_COOKIE).expect("a pending sign-in cookie");
        let location = if reply.status() == StatusCode::OK {
            continue_target(&html(reply))
        } else {
            assert_eq!(reply.status(), StatusCode::SEE_OTHER);
            reply.headers()[LOCATION].to_str().unwrap().to_owned()
        };
        let (endpoint, query) = location.split_once('?').unwrap();
        assert_eq!(endpoint, format!("{}/authorize", self.issuer));
        let query: HashMap<String, String> = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        assert_eq!(
            query["redirect_uri"],
            format!("{ORIGIN}/login/oidc/test/callback")
        );
        assert_eq!(query["client_id"], CLIENT_ID);
        Started {
            cookie: format!("{PENDING_COOKIE}={key}"),
            state: query["state"].clone(),
            nonce: query["nonce"].clone(),
        }
    }

    async fn callback(&self, cookie: Option<&str>, state: &str) -> Reply {
        let uri = format!("/login/oidc/test/callback?code=the-code&state={state}");
        self.console
            .oidc_callback(&get(&uri, cookie), &self.config, "test")
            .await
    }

    /// A complete round trip for `subject`.
    async fn sign_in_as(&self, subject: &str) -> Reply {
        let started = self.start().await;
        self.provider()
            .issue(&self.provider().claims(subject, &started.nonce));
        self.callback(Some(&started.cookie), &started.state).await
    }

    async fn password(&self, username: &str) -> Reply {
        let form = format!(
            "username={username}&password={}",
            PASSWORD.replace(' ', "+")
        );
        let request = Request::post("/login")
            .header("host", "console.test")
            .body(())
            .unwrap();
        self.console
            .login(
                &request.into_parts().0,
                PEER,
                &self.config,
                Some(Bytes::from(form)),
            )
            .await
    }

    /// A request to the console with HTTP Basic credentials: 403 once they are accepted, since
    /// this route wants a browser session, 401 when they are refused.
    async fn basic(&self, username: &str) -> Reply {
        let credentials = STANDARD.encode(format!("{username}:{PASSWORD}"));
        let request = Request::get("/admin/session")
            .header("host", "console.test")
            .header("authorization", format!("Basic {credentials}"))
            .body(())
            .unwrap();
        self.console
            .serve(&request.into_parts().0, PEER, &self.config, Action::Session)
            .await
    }

    /// Submits the link form of Mon profil for `provider`, from the session `token`.
    async fn link(&self, token: &str, password: &str) -> Reply {
        let form = form_urlencoded::Serializer::new(String::new())
            .append_pair("current", password)
            .finish();
        self.submit_link(token, form).await
    }

    async fn submit_link(&self, token: &str, form: String) -> Reply {
        let request = Request::post("/admin/profile/oidc/test")
            .header("host", "console.test")
            .header("cookie", format!("{SESSION_COOKIE}={token}"))
            .body(())
            .unwrap();
        self.console
            .oidc_link(
                &request.into_parts().0,
                PEER,
                &self.config,
                "test",
                ORIGIN,
                Bytes::from(form),
            )
            .await
    }

    fn session_user(&self, reply: &Reply) -> Option<String> {
        let token = cookie(reply, SESSION_COOKIE)?;
        match self
            .console
            .sessions
            .check(&self.database.open(), &token, false)
            .unwrap()
        {
            SessionAccess::Active { user, .. } => Some(user),
            _ => None,
        }
    }

    /// A complete round trip for `subject`, with `groups` as its groups claim, left out when
    /// it is `null`.
    async fn sign_in_with_groups(&self, subject: &str, groups: Value) -> Reply {
        let started = self.start().await;
        let mut claims = self.provider().claims(subject, &started.nonce);
        if !groups.is_null() {
            claims["groups"] = groups;
        }
        self.provider().issue(&claims);
        self.callback(Some(&started.cookie), &started.state).await
    }

    /// Whether `username` is an administrator, and its rights.
    fn rights(&self, username: &str) -> (bool, i64) {
        self.database
            .open()
            .query_row(
                "SELECT is_admin,permissions FROM users WHERE username=?1",
                [username],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    /// Comptes et droits, as `root` sees it.
    fn accounts_page(&self) -> String {
        let db = self.database.open();
        let actor = access::account(&db, "root", false).unwrap().unwrap();
        html(
            access::users(
                &db,
                &self.database.0,
                &actor,
                None,
                &sign_in(&self.issuer, self.local_enabled, self.groups),
            )
            .unwrap(),
        )
    }

    /// Submits the account form of Comptes et droits as `root`.
    fn manage_accounts(&self, form: &str) -> Reply {
        let db = self.database.open();
        let actor = access::account(&db, "root", false).unwrap().unwrap();
        access::users(
            &db,
            &self.database.0,
            &actor,
            Some(form.as_bytes()),
            &sign_in(&self.issuer, self.local_enabled, self.groups),
        )
        .unwrap()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn get(uri: &str, cookie: Option<&str>) -> Parts {
    let mut request = Request::get(uri).header("host", "console.test");
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    request.body(()).unwrap().into_parts().0
}

fn cookie(reply: &Reply, name: &str) -> Option<String> {
    reply
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next()?.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
}

/// Where a continuation page moves on to.
fn continue_target(page: &str) -> String {
    let start =
        page.find("content=\"0;url=").expect("a continuation page") + "content=\"0;url=".len();
    page[start..start + page[start..].find('"').unwrap()].replace("&amp;", "&")
}

fn link_code(page: &str) -> String {
    let start = page.find("<code>").expect("a link code") + "<code>".len();
    page[start..start + page[start..].find("</code>").unwrap()].to_owned()
}

#[tokio::test]
async fn a_linked_person_signs_in_with_the_usual_session_and_signs_out() {
    let bench = Bench::new().await;
    let reply = bench.sign_in_as("alice-sub").await;
    assert_eq!(reply.status(), StatusCode::OK);
    assert_eq!(bench.session_user(&reply).as_deref(), Some("alice"));
    assert_eq!(cookie(&reply, PENDING_COOKIE).as_deref(), Some(""));
    let session = reply
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with(SESSION_COOKIE))
        .unwrap()
        .to_owned();
    assert!(session.ends_with("; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=86400"));
    let token = cookie(&reply, SESSION_COOKIE).unwrap();
    assert!(html(reply).contains(r#"<meta http-equiv="refresh" content="0;url=/admin/">"#));

    let headers = get("/logout", Some(&format!("{SESSION_COOKIE}={token}"))).headers;
    bench.console.logout(&headers).await;
    assert!(matches!(
        bench
            .console
            .sessions
            .check(&bench.database.open(), &token, false)
            .unwrap(),
        SessionAccess::Invalid
    ));
}

#[tokio::test]
async fn a_callback_is_used_once() {
    let bench = Bench::new().await;
    let started = bench.start().await;
    bench
        .provider()
        .issue(&bench.provider().claims("alice-sub", &started.nonce));
    let reply = bench.callback(Some(&started.cookie), &started.state).await;
    assert_eq!(reply.status(), StatusCode::OK);

    bench
        .provider()
        .issue(&bench.provider().claims("alice-sub", &started.nonce));
    let replayed = bench.callback(Some(&started.cookie), &started.state).await;
    assert_eq!(replayed.status(), StatusCode::BAD_REQUEST);
    assert!(cookie(&replayed, SESSION_COOKIE).is_none());
}

#[tokio::test]
async fn a_callback_needs_the_browser_and_the_state_of_its_round_trip() {
    let bench = Bench::new().await;
    let started = bench.start().await;
    bench
        .provider()
        .issue(&bench.provider().claims("alice-sub", &started.nonce));
    let elsewhere = bench.callback(None, &started.state).await;
    assert_eq!(elsewhere.status(), StatusCode::BAD_REQUEST);
    assert!(cookie(&elsewhere, SESSION_COOKIE).is_none());

    // A callback carrying another round trip's state, as a forged link would.
    let first = bench.start().await;
    let second = bench.start().await;
    bench
        .provider()
        .issue(&bench.provider().claims("alice-sub", &second.nonce));
    let forged = bench.callback(Some(&first.cookie), &second.state).await;
    assert_eq!(forged.status(), StatusCode::BAD_REQUEST);
    assert!(cookie(&forged, SESSION_COOKIE).is_none());
    // The refused round trip is spent.
    bench
        .provider()
        .issue(&bench.provider().claims("alice-sub", &first.nonce));
    assert_eq!(
        bench
            .callback(Some(&first.cookie), &first.state)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn a_forged_id_token_is_refused() {
    let bench = Bench::new().await;
    let other_key = signing_key();
    for forgery in ["nonce", "aud", "iss", "signature", "expired"] {
        let started = bench.start().await;
        let mut claims = bench.provider().claims("alice-sub", &started.nonce);
        match forgery {
            "nonce" => claims["nonce"] = json!("another-round-trip"),
            "aud" => claims["aud"] = json!("another-application"),
            "iss" => claims["iss"] = json!("http://127.0.0.1:1"),
            "expired" => claims["exp"] = json!(claims["iat"].as_u64().unwrap() - 600),
            _ => {}
        }
        if forgery == "signature" {
            bench.provider().issue_signed(&claims, &other_key);
        } else {
            bench.provider().issue(&claims);
        }
        let reply = bench.callback(Some(&started.cookie), &started.state).await;
        assert_eq!(reply.status(), StatusCode::BAD_REQUEST, "{forgery}");
        assert!(cookie(&reply, SESSION_COOKIE).is_none(), "{forgery}");
    }
    assert_eq!(bench.sign_in_as("alice-sub").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn an_unknown_person_is_refused_until_an_administrator_links_their_code() {
    let bench = Bench::new().await;
    let refused = bench.sign_in_as("bob-sub").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(cookie(&refused, SESSION_COOKIE).is_none());
    let code = link_code(&html(refused));
    assert_eq!(code.len(), 14);

    assert_eq!(
        bench
            .manage_accounts("action=create&username=bob&code=0000-0000-0000")
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let created = bench.manage_accounts(&format!(
        "action=create&username=bob&code={}",
        code.to_lowercase()
    ));
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let reply = bench.sign_in_as("bob-sub").await;
    assert_eq!(bench.session_user(&reply).as_deref(), Some("bob"));
    // The code served once.
    assert_eq!(
        bench
            .manage_accounts(&format!("action=update&id=3&enabled=1&code={code}"))
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn unlinking_an_identity_ends_its_sessions() {
    let bench = Bench::new().await;
    let reply = bench.sign_in_as("alice-sub").await;
    let token = cookie(&reply, SESSION_COOKIE).unwrap();
    let identity: i64 = bench
        .database
        .open()
        .query_row(
            "SELECT id FROM user_identities WHERE user_id=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let updated = bench.manage_accounts(&format!("action=update&id=2&enabled=1&unlink={identity}"));
    assert_eq!(updated.status(), StatusCode::SEE_OTHER);
    assert!(matches!(
        bench
            .console
            .sessions
            .check(&bench.database.open(), &token, false)
            .unwrap(),
        SessionAccess::Invalid
    ));
    assert_eq!(
        bench.sign_in_as("alice-sub").await.status(),
        StatusCode::FORBIDDEN
    );
}

/// La nouvelle console retrouve son écran ; la destination ne vient jamais de la demande.
#[tokio::test]
async fn a_link_asked_by_the_new_console_returns_there_and_nowhere_else() {
    let bench = Bench::new().await;
    let token = cookie(&bench.password("dave").await, SESSION_COOKIE).unwrap();
    for form in [
        "current=x&retour=https%3A%2F%2Fattaque.test",
        "current=x&retour=%2Fapp",
        "current=x&retour=app&retour=app",
        "current=x&next=%2Fapp",
    ] {
        let refused = bench.submit_link(&token, form.to_owned()).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{form}");
    }
    let form = form_urlencoded::Serializer::new(String::new())
        .append_pair("current", "pas le bon mot de passe")
        .append_pair("retour", "app")
        .finish();
    let refused = bench.submit_link(&token, form).await;
    assert_eq!(
        refused.headers()[LOCATION],
        "/app/#/compte?identity=wrong-password"
    );

    let form = form_urlencoded::Serializer::new(String::new())
        .append_pair("current", PASSWORD)
        .append_pair("retour", "app")
        .finish();
    let started = bench.started(bench.submit_link(&token, form).await);
    bench
        .provider()
        .issue(&bench.provider().claims("dave-sub", &started.nonce));
    let linked = bench.callback(Some(&started.cookie), &started.state).await;
    assert_eq!(continue_target(&html(linked)), "/app/#/compte?identity=linked");
}

#[tokio::test]
async fn a_signed_in_account_links_its_identity_from_its_profile() {
    let bench = Bench::new().await;
    let token = cookie(&bench.password("dave").await, SESSION_COOKIE).unwrap();
    let refused = bench.link(&token, "pas le bon mot de passe").await;
    assert_eq!(refused.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        refused.headers()[LOCATION],
        "/admin/profile?identity=wrong-password"
    );
    assert_eq!(cookie(&refused, PENDING_COOKIE), None);

    let started = bench.started(bench.link(&token, PASSWORD).await);
    bench
        .provider()
        .issue(&bench.provider().claims("dave-sub", &started.nonce));
    let linked = bench.callback(Some(&started.cookie), &started.state).await;
    assert_eq!(linked.status(), StatusCode::OK);
    assert!(html(linked).contains("url=/admin/profile?identity=linked"));
    let reply = bench.sign_in_as("dave-sub").await;
    assert_eq!(bench.session_user(&reply).as_deref(), Some("dave"));
}

#[tokio::test]
async fn signing_out_abandons_a_link_in_progress() {
    let bench = Bench::new().await;
    let token = cookie(&bench.password("dave").await, SESSION_COOKIE).unwrap();
    let started = bench.started(bench.link(&token, PASSWORD).await);
    let signed_out = Request::get("/logout")
        .header("cookie", format!("{SESSION_COOKIE}={token}"))
        .body(())
        .unwrap();
    bench
        .console
        .logout(&signed_out.into_parts().0.headers)
        .await;
    bench
        .provider()
        .issue(&bench.provider().claims("intruder-sub", &started.nonce));
    let reply = bench.callback(Some(&started.cookie), &started.state).await;
    assert_eq!(reply.status(), StatusCode::CONFLICT);
    let linked: i64 = bench
        .database
        .open()
        .query_row(
            "SELECT count(*) FROM user_identities WHERE subject='intruder-sub'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked, 0);
}

#[tokio::test]
async fn the_page_after_a_sign_in_never_starts_another_round_trip() {
    let bench = Bench::new().await;
    for next in [
        "/admin/profile/oidc/test",
        "/login/oidc/test",
        "/admin/jobs",
    ] {
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("next", next)
            .finish();
        let started = bench.started(
            bench
                .console
                .oidc_start(
                    &get(&format!("/login/oidc/test?{query}"), None),
                    PEER,
                    "test",
                    ORIGIN,
                )
                .await,
        );
        bench
            .provider()
            .issue(&bench.provider().claims("alice-sub", &started.nonce));
        let page = html(bench.callback(Some(&started.cookie), &started.state).await);
        let expected = if next == "/admin/jobs" {
            next
        } else {
            "/admin/"
        };
        assert_eq!(continue_target(&page), expected, "next={next}");
    }
}

#[tokio::test]
async fn the_console_keeps_a_break_glass_account() {
    let bench = Bench::new().await;
    let token = cookie(&bench.password("root").await, SESSION_COOKIE).unwrap();
    let reply = bench.link(&token, PASSWORD).await;
    assert_eq!(reply.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        reply.headers()[LOCATION],
        "/admin/profile?identity=last-break-glass"
    );

    let code = link_code(&html(bench.sign_in_as("root-sub").await));
    let refused =
        bench.manage_accounts(&format!("action=update&id=1&admin=1&enabled=1&code={code}"));
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let linked: i64 = bench
        .database
        .open()
        .query_row(
            "SELECT count(*) FROM user_identities WHERE user_id=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked, 0);
}

#[tokio::test]
async fn a_break_glass_password_works_while_the_provider_is_down() {
    let bench = Bench::provider_down(false).await;
    let started = bench
        .console
        .oidc_start(&get("/login/oidc/test", None), PEER, "test", ORIGIN)
        .await;
    assert_eq!(started.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(cookie(&started, PENDING_COOKIE).as_deref(), Some(""));

    let reply = bench.password("root").await;
    assert_eq!(reply.status(), StatusCode::SEE_OTHER);
    assert_eq!(bench.session_user(&reply).as_deref(), Some("root"));
    // With AUTH_LOCAL_ENABLED=false, a password is for break-glass accounts only.
    assert_eq!(
        bench.password("dave").await.status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn passwords_stay_open_to_every_local_account_by_default() {
    let bench = Bench::provider_down(true).await;
    let reply = bench.password("dave").await;
    assert_eq!(bench.session_user(&reply).as_deref(), Some("dave"));
}

#[test]
fn invalid_settings_close_provider_sign_in_and_keep_break_glass_passwords() {
    let sign_in = SignIn::new(AuthSettings::from_vars(|name| {
        (name == "AUTH_OIDC_PROVIDERS").then(|| "test".to_owned())
    }));
    assert!(!sign_in.enabled());
    assert!(!sign_in.local_enabled());
    assert!(sign_in
        .login_options("/admin/")
        .contains("réglages sont invalides"));
}

#[test]
fn providers_of_one_issuer_must_read_groups_alike() {
    let variables = HashMap::from([
        ("AUTH_OIDC_PROVIDERS", "one,two"),
        (
            "AUTH_OIDC_ONE_ISSUER",
            "https://sso.example.test/realms/main",
        ),
        ("AUTH_OIDC_ONE_CLIENT_ID", "pxe-one"),
        ("AUTH_OIDC_ONE_CLIENT_SECRET", "a-test-secret-one"),
        ("AUTH_OIDC_ONE_GROUPS_CLAIM", "groups"),
        (
            "AUTH_OIDC_TWO_ISSUER",
            "https://sso.example.test/realms/main/",
        ),
        ("AUTH_OIDC_TWO_CLIENT_ID", "pxe-two"),
        ("AUTH_OIDC_TWO_CLIENT_SECRET", "a-test-secret-two"),
    ]);
    let read = |variables: &HashMap<&str, &str>| {
        SignIn::new(AuthSettings::from_vars(|name| {
            variables.get(name).map(|value| (*value).to_owned())
        }))
    };
    assert!(!read(&variables).enabled());
    let mut alike = variables.clone();
    alike.insert("AUTH_OIDC_TWO_GROUPS_CLAIM", "groups");
    assert!(read(&alike).enabled());
}

#[test]
fn routes_accept_provider_names_only() {
    assert!(matches!(
        route("/login/oidc/keycloak"),
        Some(Route::Start("keycloak"))
    ));
    assert!(matches!(
        route("/login/oidc/keycloak/callback"),
        Some(Route::Callback("keycloak"))
    ));
    assert!(matches!(
        route("/admin/profile/oidc/my-sso"),
        Some(Route::Link("my-sso"))
    ));
    for path in [
        "/login/oidc/",
        "/login/oidc/Keycloak",
        "/login/oidc/a/b",
        "/login/oidc/-x",
        "/admin/profile/oidc/../x",
    ] {
        assert!(route(path).is_none(), "{path}");
    }
}

#[test]
fn link_codes_tolerate_how_people_copy_them() {
    assert_eq!(
        normalized_code("abcd-efgh-jkmn").as_deref(),
        Some("ABCDEFGHJKMN")
    );
    assert_eq!(
        normalized_code(" O0IL 1234 5678 ").as_deref(),
        Some("001112345678")
    );
    assert!(normalized_code("ABCD-EFGH-JKM").is_none());
    assert!(normalized_code("ABCD-EFGH-JKMU").is_none());
}

// Rights of `devices.read` and `devices.power`, as `users.permissions` stores them.
const DEVICES_READ: i64 = 1;
const POWER: i64 = 1 << 3;

fn confirmation_bench() -> Bench {
    let mut bench = Bench::with(None, "https://first.example.test".to_owned(), false);
    let client_secret = crate::random_token().unwrap();
    let variables = HashMap::from([
        ("AUTH_LOCAL_ENABLED", "false"),
        ("AUTH_OIDC_PROVIDERS", "first,second,other"),
        ("AUTH_OIDC_FIRST_ISSUER", bench.issuer.as_str()),
        ("AUTH_OIDC_FIRST_CLIENT_ID", CLIENT_ID),
        ("AUTH_OIDC_FIRST_CLIENT_SECRET", client_secret.as_str()),
        ("AUTH_OIDC_FIRST_GROUPS_CLAIM", "groups"),
        ("AUTH_OIDC_SECOND_ISSUER", "https://second.example.test"),
        ("AUTH_OIDC_SECOND_CLIENT_ID", CLIENT_ID),
        ("AUTH_OIDC_SECOND_CLIENT_SECRET", client_secret.as_str()),
        ("AUTH_OIDC_SECOND_GROUPS_CLAIM", "groups"),
        ("AUTH_OIDC_OTHER_ISSUER", "https://other.example.test"),
        ("AUTH_OIDC_OTHER_CLIENT_ID", CLIENT_ID),
        ("AUTH_OIDC_OTHER_CLIENT_SECRET", client_secret.as_str()),
    ]);
    let sign_in = SignIn::new(AuthSettings::from_vars(|name| {
        variables.get(name).map(ToString::to_string)
    }));
    bench.console = Console::for_tests(Sessions::at(bench.root.join("sessions")), sign_in);
    bench.database.open().execute_batch(
        "INSERT INTO user_identities(user_id,issuer,subject) VALUES
            (2,'https://second.example.test','alice-sub'),(2,'https://other.example.test','alice-sub');
         INSERT INTO group_rights(issuer,name,is_admin,permissions) VALUES
            ('https://first.example.test','admins',1,0),('https://first.example.test','readers',0,1),
            ('https://second.example.test','operators',0,8);
         INSERT INTO identity_groups(identity_id,name) VALUES(1,'admins');
         UPDATE users SET is_admin=1 WHERE id=2;",
    ).unwrap();
    bench
}

fn verified_step(
    bench: &Bench,
    flow: SignInFlow,
    provider: &str,
    groups: Option<&[&str]>,
) -> crate::web::admin::OidcStep {
    answered_for(bench, flow, provider, "alice-sub", groups)
}

fn answered_for(
    bench: &Bench,
    flow: SignInFlow,
    provider: &str,
    subject: &str,
    groups: Option<&[&str]>,
) -> crate::web::admin::OidcStep {
    let identity = Identity {
        issuer: format!("https://{provider}.example.test"),
        subject: subject.into(),
        email: None,
        email_verified: false,
    };
    crate::web::admin::finish_oidc_sign_in(
        &mut bench.database.open(),
        &bench.database.0,
        &bench.console.sessions,
        &bench.console.sign_in,
        flow,
        identity,
        groups.map(|groups| groups.iter().map(|name| (*name).to_owned()).collect()),
    )
    .unwrap()
}

fn next_confirmation(step: crate::web::admin::OidcStep, expected: &str) -> SignInFlow {
    match step {
        crate::web::admin::OidcStep::Confirm(provider, flow) => {
            assert_eq!(provider, expected);
            flow
        }
        crate::web::admin::OidcStep::Reply(_) => panic!("a group confirmation is required"),
    }
}

fn opened_session(bench: &Bench, step: crate::web::admin::OidcStep) {
    let crate::web::admin::OidcStep::Reply(reply) = step else {
        panic!("a session is expected when all groups are confirmed");
    };
    assert_eq!(bench.session_user(&reply).as_deref(), Some("alice"));
}

#[test]
fn a_provider_without_groups_waits_for_the_group_confirmations() {
    let bench = confirmation_bench();
    let flow = SignInFlow::new("/admin/".into(), ORIGIN.into());
    let flow = next_confirmation(verified_step(&bench, flow, "other", None), "first");
    let flow = next_confirmation(verified_step(&bench, flow, "first", Some(&[])), "second");
    opened_session(&bench, verified_step(&bench, flow, "second", Some(&[])));
    assert_eq!(bench.rights("alice"), (false, 0));
}

#[test]
fn a_provider_with_groups_keeps_only_the_confirmed_rights() {
    for (groups, rights) in [(&[][..], 0), (&["operators"][..], POWER)] {
        let bench = confirmation_bench();
        let flow = SignInFlow::new("/admin/".into(), ORIGIN.into());
        let flow = next_confirmation(verified_step(&bench, flow, "second", Some(groups)), "first");
        opened_session(&bench, verified_step(&bench, flow, "first", Some(&[])));
        assert_eq!(bench.rights("alice"), (false, rights));
    }
}

#[test]
fn confirmed_group_providers_combine_their_rights() {
    let bench = confirmation_bench();
    let flow = SignInFlow::new("/admin/".into(), ORIGIN.into());
    let flow = next_confirmation(
        verified_step(&bench, flow, "first", Some(&["readers"])),
        "second",
    );
    opened_session(
        &bench,
        verified_step(&bench, flow, "second", Some(&["operators"])),
    );
    assert_eq!(bench.rights("alice"), (false, DEVICES_READ | POWER));
    assert_eq!(bench.rights("root"), (true, 0));
}

#[test]
fn another_person_signed_in_at_the_provider_is_asked_to_identify_again_once() {
    let bench = confirmation_bench();
    let flow = SignInFlow::new("/admin/".into(), ORIGIN.into());
    let flow = next_confirmation(verified_step(&bench, flow, "first", Some(&[])), "second");
    assert_eq!(flow.reauthenticate(), None);
    let stranger = |flow| answered_for(&bench, flow, "second", "someone-else", Some(&["operators"]));

    let flow = next_confirmation(stranger(flow), "second");
    assert_eq!(flow.reauthenticate().as_deref(), Some("alice-sub"));
    let crate::web::admin::OidcStep::Reply(refused) = stranger(flow) else {
        panic!("the second wrong answer ends the sign-in");
    };
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(bench.session_user(&refused), None);
}

#[test]
fn a_second_answer_for_another_person_names_the_cause() {
    let reply = refused(&one_auth::Error::WrongAccount);
    assert!(matches!(reply.extensions().get::<Outcome>(), Some(Outcome::Failed("person"))));
}

#[tokio::test]
async fn the_last_local_administrator_keeps_password_access() {
    let bench = confirmation_bench();
    let identity = Identity {
        issuer: bench.issuer.clone(),
        subject: "root-sub".into(),
        email: None,
        email_verified: false,
    };
    let result = link_signed_in(
        &mut bench.database.open(),
        identity,
        Some(vec!["readers".into()]),
        &bench.console.sign_in,
        1,
        0,
    )
    .unwrap();
    assert_eq!(result, ProfileLink::LastBreakGlass);
    assert_eq!(
        bench.session_user(&bench.password("root").await).as_deref(),
        Some("root")
    );
}

#[tokio::test]
async fn group_rights_follow_the_groups_of_each_sign_in() {
    let bench = Bench::with_groups().await;
    for form in [
        "action=group-create&provider=test&group=%2Fpxe%2Foperateurs&scope=devices.read",
        "action=group-create&provider=test&group=%2Fpxe%2Fadmins&admin=1",
    ] {
        assert_eq!(bench.manage_accounts(form).status(), StatusCode::SEE_OTHER);
    }
    let signed_in = bench
        .sign_in_with_groups("alice-sub", json!(["/pxe/operateurs", "/autre"]))
        .await;
    assert_eq!(bench.session_user(&signed_in).as_deref(), Some("alice"));
    assert_eq!(bench.rights("alice"), (false, DEVICES_READ));

    // Groups compare as exact strings.
    bench
        .sign_in_with_groups("alice-sub", json!(["/PXE/operateurs"]))
        .await;
    assert_eq!(bench.rights("alice"), (false, 0));

    bench
        .sign_in_with_groups("alice-sub", json!(["/pxe/admins"]))
        .await;
    assert_eq!(bench.rights("alice"), (true, 0));

    // A provider that stops sending the claim takes every right that came from groups away.
    let signed_in = bench.sign_in_with_groups("alice-sub", Value::Null).await;
    assert_eq!(bench.session_user(&signed_in).as_deref(), Some("alice"));
    assert_eq!(bench.rights("alice"), (false, 0));
    assert_eq!(bench.rights("root"), (true, 0));
}

#[tokio::test]
async fn changing_the_rights_of_a_group_applies_at_once() {
    let bench = Bench::with_groups().await;
    bench.manage_accounts(
        "action=group-create&provider=test&group=%2Fpxe%2Foperateurs&scope=devices.read",
    );
    bench
        .sign_in_with_groups("alice-sub", json!(["/pxe/operateurs"]))
        .await;
    assert_eq!(bench.rights("alice"), (false, DEVICES_READ));
    let page = bench.accounts_page();
    assert!(page.contains("droits par groupes"));
    assert!(page.contains("Groupes reçus de Fournisseur de test : <code>/pxe/operateurs</code>"));

    let updated =
        bench.manage_accounts("action=group-update&id=1&scope=devices.read&scope=devices.power");
    assert_eq!(updated.status(), StatusCode::SEE_OTHER);
    assert_eq!(bench.rights("alice"), (false, DEVICES_READ | POWER));

    // The account form cannot change the rights of an account managed by groups.
    let form = bench.manage_accounts("action=update&id=2&enabled=1&admin=1");
    assert_eq!(form.status(), StatusCode::SEE_OTHER);
    assert_eq!(bench.rights("alice"), (false, DEVICES_READ | POWER));

    let deleted = bench.manage_accounts("action=group-update&id=1&delete=1");
    assert_eq!(deleted.status(), StatusCode::SEE_OTHER);
    assert_eq!(bench.rights("alice"), (false, 0));
    assert_eq!(bench.rights("root"), (true, 0));
    assert_eq!(bench.rights("dave"), (false, 0));
}

#[tokio::test]
async fn linking_from_the_profile_hands_the_rights_to_the_groups() {
    let bench = Bench::with_groups().await;
    bench.manage_accounts("action=update&id=3&enabled=1&scope=presets.read");
    bench.manage_accounts(
        "action=group-create&provider=test&group=%2Fpxe%2Foperateurs&scope=devices.read",
    );
    let token = cookie(&bench.password("dave").await, SESSION_COOKIE).unwrap();
    let started = bench.started(bench.link(&token, PASSWORD).await);
    let mut claims = bench.provider().claims("dave-sub", &started.nonce);
    claims["groups"] = json!(["/pxe/operateurs"]);
    bench.provider().issue(&claims);
    let linked = bench.callback(Some(&started.cookie), &started.state).await;
    assert!(html(linked).contains("identity=linked"));
    assert_eq!(bench.rights("dave"), (false, DEVICES_READ));

    // From now on only a sign-in through the provider, which reads the groups again, lets dave
    // in: a password or Basic credentials would keep rights the groups may have taken away.
    let refused = bench.password("dave").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(cookie(&refused, SESSION_COOKIE), None);
    assert_eq!(bench.basic("dave").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(bench.basic("root").await.status(), StatusCode::FORBIDDEN);
    assert!(bench.session_user(&bench.password("root").await).is_some());
}

#[tokio::test]
async fn groups_kept_while_the_setting_was_off_never_come_back() {
    let mut bench = Bench::with_groups().await;
    bench.manage_accounts("action=group-create&provider=test&group=%2Fpxe%2Fadmins&admin=1");
    bench
        .sign_in_with_groups("alice-sub", json!(["/pxe/admins"]))
        .await;
    assert_eq!(bench.rights("alice"), (true, 0));

    // The setting is taken off: alice is back in the account form, and loses her role there.
    bench.groups = false;
    bench.manage_accounts("action=update&id=2&enabled=1");
    assert_eq!(bench.rights("alice"), (false, 0));

    // The setting returns: the groups of her old sign-in no longer count.
    bench.groups = true;
    bench.manage_accounts("action=group-update&id=1&admin=1");
    assert_eq!(bench.rights("alice"), (false, 0));
    bench
        .sign_in_with_groups("alice-sub", json!(["/pxe/admins"]))
        .await;
    assert_eq!(bench.rights("alice"), (true, 0));

    // Unlinked, the account is back in the account form, with no right left from its groups.
    let identity: i64 = bench
        .database
        .open()
        .query_row(
            "SELECT id FROM user_identities WHERE user_id=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    bench.manage_accounts(&format!("action=update&id=2&enabled=1&unlink={identity}"));
    assert_eq!(bench.rights("alice"), (false, 0));
}

#[tokio::test]
async fn proxy_administrators_cannot_change_group_rights() {
    let bench = Bench::with_groups().await;
    bench.manage_accounts(
        "action=group-create&provider=test&group=%2Fpxe%2Foperateurs&scope=devices.read",
    );
    let db = bench.database.open();
    db.execute(
        "INSERT INTO users(username,password_hash,is_admin,external) VALUES('sso:boss','!',1,1)",
        [],
    )
    .unwrap();
    let boss = access::account(&db, "boss", true).unwrap().unwrap();
    let refused = access::users(
        &db,
        &bench.database.0,
        &boss,
        Some(b"action=group-update&id=1&admin=1"),
        &sign_in(&bench.issuer, true, true),
    )
    .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let admin: bool = db
        .query_row("SELECT is_admin FROM group_rights WHERE id=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(!admin);
}

#[tokio::test]
async fn unreadable_groups_refuse_the_sign_in() {
    let bench = Bench::with_groups().await;
    let refused = bench
        .sign_in_with_groups("alice-sub", json!("/pxe/admins"))
        .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(cookie(&refused, SESSION_COOKIE), None);
}

#[tokio::test]
async fn without_the_groups_setting_rights_stay_in_the_account_form() {
    let bench = Bench::new().await;
    bench.manage_accounts("action=update&id=2&enabled=1&scope=devices.read");
    bench
        .sign_in_with_groups("alice-sub", json!(["/pxe/admins"]))
        .await;
    assert_eq!(bench.rights("alice"), (false, DEVICES_READ));
    let refused =
        bench.manage_accounts("action=group-create&provider=test&group=%2Fpxe%2Fadmins&admin=1");
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!bench.accounts_page().contains("Groupes des fournisseurs"));
}
