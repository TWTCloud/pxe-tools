// SPDX-License-Identifier: AGPL-3.0-only

pub(super) mod accounts;
pub(super) mod activity;
pub(super) mod alpine;
pub(super) mod ansible;
pub(super) mod applications;
pub(super) mod device_actions;
pub(super) mod devices;
pub(super) mod home;
pub(super) mod install;
pub(super) mod server_jobs;
pub(super) mod presets;
pub(super) mod settings;
pub(super) mod storage;
pub(super) mod systems;

use super::{
    access::Account,
    admin::Action,
    admin_origin, admin_origin_on,
    devices::systems::Library,
    has_media_type,
    jobs::json_reply,
    oidc::SignIn,
    profile, ui, updates, windows_editions, ErrorBox, Reply, Site,
};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::{
    body::Incoming,
    header::{HeaderValue, HOST, X_CONTENT_TYPE_OPTIONS},
    http::request::Parts,
    Method, StatusCode,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{net::IpAddr, sync::Arc, time::Duration};
use tokio::time::timeout;

pub(super) const PREFIX: &str = "/admin/api/";
pub(super) const MAX_BODY: usize = 64 * 1024;

pub(super) async fn serve(
    site: &Arc<Site>,
    route: &str,
    parts: &Parts,
    peer: IpAddr,
    body: Incoming,
) -> Reply {
    let mut reply = answer(site, route, parts, peer, body)
        .await
        .unwrap_or_else(|refusal| refusal);
    reply
        .headers_mut()
        .insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    reply
}

async fn answer(
    site: &Arc<Site>,
    route: &str,
    parts: &Parts,
    peer: IpAddr,
    body: Incoming,
) -> Result<Reply, Reply> {
    let limit = presets::body_limit(route).unwrap_or(MAX_BODY);
    let data = received(site, parts, peer, body, limit).await?;
    let readable = data.is_none();
    let action = match route {
        "me" if readable => Action::Me,
        "me" => return Err(method_not_allowed()),
        "home" if readable => Action::ApiHome(
            site.pxe_ip,
            site.boot_networks.clone(),
            site.assets.http_root().to_owned(),
        ),
        "home" => return Err(method_not_allowed()),
        _ => {
            let direct = !(site.admin.trusted_proxy(peer)
                && parts.headers.contains_key("x-forwarded-host"));
            find(site, route, &parts.method, data, direct).await?
        }
    };
    Ok(authorized(site, parts, peer, action).await)
}

/// What a write sends, once its origin is known to be the console; nothing for a read.
pub(super) async fn received(
    site: &Site,
    parts: &Parts,
    peer: IpAddr,
    body: Incoming,
    limit: usize,
) -> Result<Option<Value>, Reply> {
    received_on(site, parts, peer, None, body, limit).await
}

/// `trial`: the port being tried, whose pages have their own origin.
pub(super) async fn received_on(
    site: &Site,
    parts: &Parts,
    peer: IpAddr,
    trial: Option<u16>,
    body: Incoming,
    limit: usize,
) -> Result<Option<Value>, Reply> {
    if matches!(parts.method, Method::GET | Method::HEAD) {
        return Ok(None);
    }
    let same_origin = match trial {
        None => admin_origin(&parts.headers, peer, site),
        Some(port) => admin_origin_on(&parts.headers, HOST.as_str(), site, Some(port)),
    };
    if !same_origin {
        return Err(error(
            StatusCode::FORBIDDEN,
            "invalid_origin",
            "Cette demande ne vient pas de la console.",
            None,
        ));
    }
    read_json(parts, body, limit).await.map(Some)
}

/// Le domaine qui reconnaît l’adresse ; les appareils répondent aux adresses inconnues.
async fn find(
    site: &Arc<Site>,
    route: &str,
    method: &Method,
    data: Option<Value>,
    direct: bool,
) -> Result<Action, Reply> {
    if let Some(action) = accounts::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiAccounts(action));
    }
    if let Some(action) = ansible::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiAnsible(action));
    }
    if let Some(action) = device_actions::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiDeviceActions(action));
    }
    if let Some(action) = applications::Route::find(route, method, data.as_ref()).map_err(|status| {
        if status == StatusCode::NOT_FOUND { not_found() } else { method_not_allowed() }
    })? {
        return Ok(Action::ApiApplications(action));
    }
    if let Some(action) = install::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiInstall(
            action,
            library(site).await,
            site.winpe_client,
        ));
    }
    if let Some(action) = activity::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiActivity(action, site.catalog.clone()));
    }
    if let Some(action) = server_jobs::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiJobs(action));
    }
    // Avant `systems/{id}`, qui prendrait « service » pour un identifiant.
    if let Some(action) = alpine::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiAlpine(action, site.assets.http_root().to_owned()));
    }
    if let Some(action) = systems::Route::find(route, method, data.as_ref())? {
        // La préparation Proxmox grave dans le média l’adresse et le certificat de ce serveur.
        let profile = site.pxe_ip.map(|address| {
            format!("{address}:{}:{}", site.console_port.access(0).0, site.tls.pin())
        });
        return Ok(Action::ApiSystems(action, profile, site.assets.http_root().to_owned()));
    }
    if let Some(action) = storage::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiStorage(action));
    }
    if let Some(action) = settings::Route::find(route, method, data.as_ref())? {
        let context = settings::Context { site: site.clone(), direct };
        return Ok(Action::ApiSettings(action, context));
    }
    if let Some(action) = presets::Route::find(route, method, data.as_ref())? {
        return Ok(Action::ApiPresets(action, site.assets.http_root().to_owned()));
    }
    Ok(Action::ApiDevices(devices::Route::find(route, method, data)?))
}

/// Les images et les éditions que proposent aussi les pages d’installation.
async fn library(site: &Site) -> Library {
    Library {
        root: site.assets.http_root().to_owned(),
        repositories: site.rhel_repositories.clone(),
        editions: windows_editions(site).await,
        windows_client: site.winpe_client.is_some(),
    }
}

async fn read_json(parts: &Parts, body: Incoming, limit: usize) -> Result<Value, Reply> {
    if !has_media_type(&parts.headers, "application/json") {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "La demande doit être envoyée en JSON.",
            None,
        ));
    }
    let (status, code, message) =
        match timeout(Duration::from_secs(5), Limited::new(body, limit).collect()).await {
            Ok(Ok(data)) => match serde_json::from_slice(&data.to_bytes()) {
                Ok(value) => return Ok(value),
                Err(_) => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_json",
                    "Le contenu envoyé est illisible.",
                ),
            },
            Ok(Err(failure)) if failure.is::<LengthLimitError>() => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "body_too_large",
                "Le contenu envoyé est trop volumineux.",
            ),
            _ => (
                StatusCode::BAD_REQUEST,
                "incomplete_body",
                "Le contenu envoyé est incomplet. Réessayez.",
            ),
        };
    Err(error(status, code, message, None))
}

/// Runs an action behind the session and the rights of the console pages, whose refusals are
/// pages or plain text.
pub(super) async fn authorized(site: &Site, parts: &Parts, peer: IpAddr, action: Action) -> Reply {
    let reply = site.admin.serve(parts, peer, &site.database, action).await;
    let (code, message) = match reply.status() {
        _ if has_media_type(reply.headers(), "application/json") => return reply,
        StatusCode::UNAUTHORIZED => ("login_required", "Connectez-vous pour continuer."),
        StatusCode::FORBIDDEN => (
            "forbidden",
            "Votre compte ne dispose pas du droit nécessaire.",
        ),
        StatusCode::TOO_MANY_REQUESTS => (
            "rate_limited",
            "Trop de tentatives. Réessayez dans une minute.",
        ),
        StatusCode::SERVICE_UNAVAILABLE => (
            "unavailable",
            "Le serveur est occupé ou indisponible. Réessayez dans un instant.",
        ),
        _ => return reply,
    };
    let mut refusal = error(reply.status(), code, message, None);
    for name in ["x-pxe-login-required", "x-pxe-session-ended", "retry-after"] {
        if let Some(value) = reply.headers().get(name) {
            refusal.headers_mut().insert(name, value.clone());
        }
    }
    refusal
}

pub(super) fn error(status: StatusCode, code: &str, message: &str, field: Option<&str>) -> Reply {
    let mut body = json!({ "error": code, "message": message });
    if let Some(field) = field {
        body["field"] = field.into();
    }
    json_reply(status, body).expect("valid API error")
}

pub(super) fn not_found() -> Reply {
    error(
        StatusCode::NOT_FOUND,
        "not_found",
        "Cet élément n’existe pas ou n’existe plus.",
        None,
    )
}

pub(super) fn method_not_allowed() -> Reply {
    error(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "Cette action n’est pas possible ici.",
        None,
    )
}

/// Les refus des pages finissent par un saut de ligne, sans toujours un point.
fn sentence(message: &str) -> String {
    format!("{}.", message.trim_end().trim_end_matches('.'))
}

pub(super) fn me(
    db: &Connection,
    account: &Account,
    sign_in: &SignIn,
) -> Result<Reply, ErrorBox> {
    let methods = match account.id.filter(|_| !account.is_external()) {
        Some(id) => Some(profile::methods(db, id)?),
        None => None,
    };
    let providers: Vec<_> = methods
        .iter()
        .flat_map(|methods| &methods.issuers)
        .map(|issuer| sign_in.label_for(issuer))
        .collect();
    let mut sections: Vec<_> = ui::visible_sections(account).collect();
    if !account.admin
        && account.allows(super::access::Permission::SettingsRead)
        && ansible::approval_required(db)?
    {
        sections.push(ui::ConsoleSection::Ansible);
    }
    json_reply(
        StatusCode::OK,
        json!({
            "id": account.id,
            "username": account.username,
            "admin": account.admin,
            "permissions": account.permission_keys(),
            "sign_in": {
                "external": account.is_external(),
                "password": methods.as_ref().is_some_and(|methods| methods.password_usable(sign_in)),
                "break_glass": methods.as_ref().is_some_and(|methods| methods.break_glass),
                "providers": providers,
            },
            "sections": sections,
            "version": updates::console_version(db),
            "source": updates::source(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{
        access::Permission,
        admin::Console,
        oidc::SignIn,
        sessions::Sessions,
        testing::{html, send_request, DatabaseFile, RoutingFixture, RoutingReply},
    };
    use hyper::Request;
    use one_auth::AuthSettings;
    use rusqlite::params;
    use std::{
        collections::{BTreeSet, HashMap},
        fs,
        net::Ipv4Addr,
        os::unix::fs::PermissionsExt,
        sync::Arc,
    };

    const ISSUER: &str = "http://127.0.0.1:9/realms/essai";
    const SUBJECT: &str = "sujet-fictif-atelier";
    const HASH: &str = "$2y$12$empreintefictivedupremierhachage";
    const MANAGED_HASH: &str = "$2y$12$empreintefictivedusecondhachage";
    const CLIENT_SECRET: &str = "secret-fictif-du-client-oidc";
    pub(super) const ORIGIN: &str = "Origin: https://example.test:8443\r\n";
    pub(super) const JSON: &str = "Content-Type: application/json\r\n";
    pub(super) const ATELIER: &str = "atelier";

    pub(super) const ROOT: &str = "racine";
    pub(super) const LIST: &str = "/admin/api/devices";
    pub(super) const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";

    pub(super) struct Bench {
        pub(super) fixture: RoutingFixture,
        site: Arc<Site>,
        pub(super) database: DatabaseFile,
    }

    impl Bench {
        /// `atelier` has a password, a linked identity and a few rights; `racine` is the
        /// break-glass administrator.
        pub(super) fn new() -> Self {
            let fixture = RoutingFixture::new();
            let sessions = fixture.0.join("sessions");
            fs::create_dir(&sessions).unwrap();
            fs::set_permissions(&sessions, fs::Permissions::from_mode(0o700)).unwrap();
            let variables = HashMap::from([
                ("AUTH_OIDC_PROVIDERS", "test"),
                ("AUTH_OIDC_TEST_ISSUER", ISSUER),
                ("AUTH_OIDC_TEST_CLIENT_ID", "pxe-tools"),
                ("AUTH_OIDC_TEST_CLIENT_SECRET", CLIENT_SECRET),
                ("AUTH_OIDC_TEST_LABEL", "Fournisseur de test"),
            ]);
            let sign_in = SignIn::new(AuthSettings::from_vars(|name| {
                variables.get(name).map(|value| (*value).to_owned())
            }));
            let site =
                fixture.site_with(None, Console::for_tests(Sessions::at(sessions), sign_in));
            let database = RoutingFixture::finish_setup(&site.database);
            // devices.read, activity.read and images.read.
            let rights = 1 | 1 << 8 | 1 << 14;
            database
                .open()
                .execute_batch(&format!(
                    "INSERT INTO users(id,username,password_hash,managed_password_hash,permissions)
                       VALUES(7,'{ATELIER}','{HASH}','{MANAGED_HASH}',{rights});
                     INSERT INTO users(id,username,password_hash,is_admin) VALUES(8,'racine','{HASH}',1);
                     INSERT INTO user_identities(user_id,issuer,subject) VALUES(7,'{ISSUER}','{SUBJECT}');
                     INSERT INTO settings(key,value) VALUES('apt_console_update','{{\"installed\":{{\"pxe-tools\":\"0.1.0~beta71\"}}}}');"
                ))
                .unwrap();
            Self {
                fixture,
                site,
                database,
            }
        }

        pub(super) fn rights(&self) -> Arc<std::sync::RwLock<()>> {
            self.site.admin.rights.clone()
        }

        pub(super) fn http_root(&self) -> std::path::PathBuf {
            self.site.assets.http_root().to_owned()
        }

        fn session(&self, user: &str, hash: &str) -> String {
            self.site
                .admin
                .sessions
                .issue(user.to_owned(), hash, 0, 60, None)
                .unwrap()
        }

        pub(super) fn cookie(&self, user: &str) -> String {
            let hash = if user == ATELIER { MANAGED_HASH } else { HASH };
            format!("Cookie: __Host-pxe-session={}\r\n", self.session(user, hash))
        }

        pub(super) async fn send(&self, method: &str, path: &str, headers: &str, body: &str) -> RoutingReply {
            let request = request(method, path, headers, body);
            send(self.site.clone(), request).await
        }

        async fn me(&self, user: &str) -> Value {
            let reply = self.send("GET", "/admin/api/me", &self.cookie(user), "").await;
            assert_eq!(reply.status, 200, "{}", reply.body);
            serde_json::from_str(&reply.body).unwrap()
        }
    }

    fn request(method: &str, path: &str, headers: &str, body: &str) -> String {
        let length = body.len();
        format!("{method} {path} HTTP/1.1\r\nHost: example.test:8443\r\nConnection: close\r\nContent-Length: {length}\r\n{headers}\r\n{body}")
    }

    async fn send(site: Arc<Site>, request: String) -> RoutingReply {
        send_request(&site, true, (Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST), &request).await
    }

    pub(super) fn assert_error(reply: &RoutingReply, status: u16, code: &str) {
        assert_eq!(reply.status, status, "{}", reply.body);
        let error: Value = serde_json::from_str(&reply.body).expect("JSON error");
        assert_eq!(error["error"], code);
        assert!(error["message"].as_str().is_some_and(|text| text.ends_with('.')), "{error}");
        assert!(reply.headers.contains("content-type: application/json"), "{}", reply.headers);
        assert!(!reply.headers.contains("location:"), "{}", reply.headers);
        assert!(!reply.headers.contains("access-control-"), "{}", reply.headers);
    }

    #[tokio::test]
    async fn api_refuse_une_origine_etrangere() {
        let bench = Bench::new();
        let session = bench.cookie("racine");
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            for origin in [
                "",
                "Origin: null\r\n",
                "Origin: https://ailleurs.test\r\n",
                "Origin: http://example.test:8443\r\n",
                "Origin: https://example.test\r\n",
            ] {
                let headers = format!("{session}{JSON}{origin}");
                let reply = bench.send(method, "/admin/api/me", &headers, "{}").await;
                assert_error(&reply, 403, "invalid_origin");
            }
            let headers = format!("{session}{JSON}{ORIGIN}");
            let reply = bench.send(method, "/admin/api/me", &headers, "{}").await;
            assert_error(&reply, 405, "method_not_allowed");
        }
    }

    #[tokio::test]
    async fn api_refuse_un_corps_non_json() {
        let bench = Bench::new();
        let headers = format!("{}{ORIGIN}", bench.cookie("racine"));
        for kind in [
            "",
            "Content-Type: application/x-www-form-urlencoded\r\n",
            "Content-Type: text/plain\r\n",
            "Content-Type: application/json-seq\r\n",
        ] {
            let reply = bench.send("POST", "/admin/api/me", &format!("{headers}{kind}"), "{}").await;
            assert_error(&reply, 415, "unsupported_media_type");
        }
        let headers = format!("{headers}Content-Type: application/json; charset=utf-8\r\n");
        for body in ["", "{", "action=supprimer"] {
            let reply = bench.send("POST", "/admin/api/me", &headers, body).await;
            assert_error(&reply, 422, "invalid_json");
        }
        let oversized = format!("\"{}\"", "a".repeat(64 * 1024));
        let reply = bench.send("POST", "/admin/api/me", &headers, &oversized).await;
        assert_error(&reply, 413, "body_too_large");
        let reply = bench.send("POST", "/admin/api/inconnue", &headers, "{}").await;
        assert_error(&reply, 404, "not_found");
    }

    #[test]
    fn une_erreur_nomme_le_champ_en_cause() {
        let reply = error(StatusCode::CONFLICT, "taken", "Ce nom est déjà pris.", Some("name"));
        assert_eq!(reply.status(), 409);
        let body: Value = serde_json::from_str(&html(reply)).unwrap();
        assert_eq!(
            body,
            json!({"error": "taken", "message": "Ce nom est déjà pris.", "field": "name"})
        );
    }

    // `me` only asks for a session: the rights are checked with actions the pages also use.
    #[tokio::test]
    async fn api_applique_les_droits() {
        let bench = Bench::new();
        let peer = Ipv4Addr::LOCALHOST.into();
        let run = |user: &str, action: Action| {
            let cookie = bench.cookie(user);
            let (parts, ()) = Request::get("/admin/api/essai")
                .header("cookie", cookie.trim_start_matches("Cookie: ").trim_end())
                .body(())
                .unwrap()
                .into_parts();
            let site = bench.site.clone();
            async move { authorized(&site, &parts, peer, action).await }
        };
        assert_eq!(run(ATELIER, Action::Devices).await.status(), 200);
        let refused = run(ATELIER, Action::Users(None)).await;
        assert_eq!(refused.status(), 403);
        assert_eq!(refused.headers()["content-type"], "application/json; charset=utf-8");
        let body: Value = serde_json::from_str(&html(refused)).unwrap();
        assert_eq!(
            body,
            json!({"error": "forbidden", "message": "Votre compte ne dispose pas du droit nécessaire."})
        );
        assert_eq!(run("racine", Action::Users(None)).await.status(), 200);

        // Rights are read again on every request.
        bench
            .database
            .open()
            .execute("UPDATE users SET permissions=0 WHERE id=7", [])
            .unwrap();
        assert_eq!(run(ATELIER, Action::Devices).await.status(), 403);
        let me = bench.me(ATELIER).await;
        assert_eq!(me["permissions"], json!([]));
        assert_eq!(me["sections"], json!(["profile"]));
    }

    #[tokio::test]
    async fn api_demande_une_session_sans_rediriger() {
        let bench = Bench::new();
        for headers in [
            "",
            "X-PXE-Console-Request: 1\r\n",
            "Accept: text/html\r\n",
            "Sec-Fetch-Mode: navigate\r\n",
        ] {
            let reply = bench.send("GET", "/admin/api/me", headers, "").await;
            assert_error(&reply, 401, "login_required");
            assert!(reply.headers.contains("x-pxe-login-required: 1"), "{headers}");
            assert!(!reply.headers.contains("www-authenticate"), "{headers}");
        }
        let session = bench.cookie(ATELIER);
        bench
            .database
            .open()
            .execute("UPDATE users SET enabled=0 WHERE id=7", [])
            .unwrap();
        let reply = bench.send("GET", "/admin/api/me", &session, "").await;
        assert_error(&reply, 401, "login_required");
    }

    #[tokio::test]
    async fn api_sert_des_lectures_simultanees() {
        let bench = Bench::new();
        let session = bench.cookie(ATELIER);
        let start = |path: &str, count: usize| -> Vec<_> {
            (0..count)
                .map(|_| tokio::spawn(send(bench.site.clone(), request("GET", path, &session, ""))))
                .collect()
        };
        // An exclusive lock keeps every admitted read in progress until it is released.
        let lock = bench.database.open();
        lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let reads = start("/admin/api/me", 8);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(reads.iter().all(|read| !read.is_finished()));

        let refused = bench.send("GET", "/admin/api/me", &session, "").await;
        assert_error(&refused, 503, "unavailable");

        // The other console routes keep their own limit of two.
        let pages = start("/admin/session", 3);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(pages.iter().filter(|page| page.is_finished()).count(), 1);

        lock.execute_batch("COMMIT").unwrap();
        for read in reads {
            assert_eq!(read.await.unwrap().status, 200);
        }
        let mut statuses = Vec::new();
        for page in pages {
            statuses.push(page.await.unwrap().status);
        }
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 200, 503]);
    }

    #[tokio::test]
    async fn me_decrit_le_compte_et_ses_rubriques() {
        let bench = Bench::new();
        assert_eq!(
            bench.me(ATELIER).await,
            json!({
                "id": 7,
                "username": ATELIER,
                "admin": false,
                "permissions": ["devices.read", "activity.read", "images.read"],
                "sign_in": {"external": false, "password": true, "break_glass": false,
                            "providers": ["Fournisseur de test"]},
                "sections": ["devices", "activity", "images", "profile"],
                "version": "0.1.0 bêta 71",
                "source": "https://github.com/TWTCloud/twt-deploy",
            })
        );
        let root = bench.me("racine").await;
        assert_eq!(root["admin"], true);
        assert_eq!(root["permissions"].as_array().unwrap().len(), 23);
        assert_eq!(root["sign_in"]["break_glass"], true);
        assert!(root["sections"].as_array().unwrap().contains(&json!("accounts")));
    }

    #[tokio::test]
    async fn me_ne_contient_aucun_secret() {
        let bench = Bench::new();
        let session = bench.session(ATELIER, MANAGED_HASH);
        let stored = fs::read_dir(bench.fixture.0.join("sessions"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let stored_name = stored.file_name().into_string().unwrap();
        let record: Value = serde_json::from_slice(&fs::read(stored.path()).unwrap()).unwrap();
        let reply = bench
            .send(
                "GET",
                "/admin/api/me",
                &format!("Cookie: __Host-pxe-session={session}\r\n"),
                "",
            )
            .await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert!(reply.headers.contains("cache-control: no-store"));
        for secret in [
            HASH,
            MANAGED_HASH,
            SUBJECT,
            ISSUER,
            CLIENT_SECRET,
            &session,
            stored_name.trim_start_matches("rust-"),
            record["fingerprint"].as_str().unwrap(),
        ] {
            assert!(!reply.body.contains(secret), "{secret}");
            assert!(!reply.headers.contains(&secret.to_ascii_lowercase()), "{secret}");
        }
    }

    pub(super) fn keys(value: &Value, path: &str, found: &mut BTreeSet<String>) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    let path = format!("{path}.{key}");
                    keys(value, &path, found);
                    found.insert(path);
                }
            }
            Value::Array(items) => items
                .iter()
                .for_each(|item| keys(item, &format!("{path}[]"), found)),
            _ => {}
        }
    }

    pub(super) async fn get(bench: &Bench, user: &str, path: &str) -> Value {
        let reply = bench.send("GET", path, &bench.cookie(user), "").await;
        assert_eq!(reply.status, 200, "{path}: {}", reply.body);
        assert!(reply.headers.contains("cache-control: no-store"), "{}", reply.headers);
        serde_json::from_str(&reply.body).unwrap()
    }

    /// Envoie un formulaire de l’ancienne console.
    pub(super) async fn submit(bench: &Bench, path: &str, form: &str) {
        let headers = format!("{}{FORM}{ORIGIN}", bench.cookie(ROOT));
        let reply = bench.send("POST", path, &headers, form).await;
        assert_eq!(reply.status, 303, "{path}: {}", reply.body);
    }

    pub(super) fn account(bench: &Bench, name: &str, permissions: &[Permission]) {
        let rights: i64 = permissions.iter().map(|permission| 1 << *permission as i64).sum();
        bench
            .database
            .open()
            .execute(
                "INSERT INTO users(username,password_hash,permissions)
                 SELECT ?1,password_hash,?2 FROM users WHERE username='racine'",
                params![name, rights],
            )
            .unwrap();
    }

    pub(super) fn assert_same_keys(actual: &Value, contract: &str) {
        let contract: Value = serde_json::from_str(contract).unwrap();
        let (mut expected, mut found) = (BTreeSet::new(), BTreeSet::new());
        keys(&contract, "", &mut expected);
        keys(actual, "", &mut found);
        assert_eq!(found, expected);
    }

    #[tokio::test]
    async fn me_respecte_le_contrat() {
        let contract: Value =
            serde_json::from_str(include_str!("../../../console/contract/me.json")).unwrap();
        let (mut expected, mut actual) = (BTreeSet::new(), BTreeSet::new());
        keys(&contract, "", &mut expected);
        keys(&Bench::new().me(ATELIER).await, "", &mut actual);
        assert_eq!(actual, expected);
    }
}
