// SPDX-License-Identifier: LGPL-3.0-only

//! The React console, served under `/app/` next to the pages it will replace, and its entrance:
//! the screens shown before a session exists, at the addresses of the pages they replace.

use super::{admin::Action, bytes, ui, Reply, Site};
use hyper::{header, http::request::Parts, Response, StatusCode};
use std::{env, net::IpAddr};

pub(super) const ASSETS: &str = "/app/assets/";
pub(super) const HOME: &str = "/app/";

/// The result of `npm run build`: a page, and files whose names change with their content.
pub(super) struct App {
    page: &'static [u8],
    entrance: &'static [u8],
    assets: &'static [(&'static str, &'static str, &'static [u8])],
}

static BUILT: Option<App> = include!(concat!(env!("OUT_DIR"), "/console.rs"));

pub(super) fn from_environment() -> Option<&'static App> {
    if env::var("PXE_TOOLS_CONSOLE_APP").as_deref() != Ok("1") {
        return None;
    }
    if BUILT.is_none() {
        eprintln!("PXE_TOOLS_CONSOLE_APP=1 is ignored: this build does not contain the interface.");
    }
    BUILT.as_ref()
}

pub(super) fn is_page(path: &str) -> bool {
    matches!(path, "/app" | "/app/")
}

impl App {
    pub(super) async fn page(&self, site: &Site, parts: &Parts, peer: IpAddr) -> Reply {
        // `Me` requires a signed-in account and no particular right, as this page does.
        let account = site
            .admin
            .serve(parts, peer, &site.database, Action::Me)
            .await;
        if account.status() != StatusCode::OK {
            return account;
        }
        ui::app(self.page)
    }

    /// The caller has already decided that this visitor can open the replaced page. The file is the
    /// same for everyone and holds no data.
    pub(super) fn entrance(&self) -> Reply {
        ui::app(self.entrance)
    }

    // Served without a session: the code is public, and the console admits only two requests at
    // a time, fewer than a browser sends to load the page.
    pub(super) fn asset(&self, name: &str) -> Option<Reply> {
        let (_, kind, data) = self.assets.iter().find(|(file, ..)| *file == name)?;
        Some(
            Response::builder()
                .header(header::CONTENT_TYPE, *kind)
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .body(bytes(*data))
                .expect("valid console file"),
        )
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        admin::Console,
        oidc::SignIn,
        sessions::Sessions,
        testing::{send_request, DatabaseFile, RoutingFixture, RoutingReply},
    };
    use super::*;
    use one_auth::AuthSettings;
    use std::{fs, net::Ipv4Addr, os::unix::fs::PermissionsExt, sync::Arc};

    const PAGE: &str = "<!doctype html><title>Interface fictive</title>";
    pub(in crate::web) const ENTRANCE: &str = "<!doctype html><title>Entrée fictive</title>";
    const SCRIPT: &str = "/app/assets/index-Ab3_d-9Z.js";
    pub(in crate::web) static APP: App = App {
        page: PAGE.as_bytes(),
        entrance: ENTRANCE.as_bytes(),
        assets: &[
            (
                "index-Ab3_d-9Z.js",
                "text/javascript; charset=utf-8",
                b"demarrer()",
            ),
            ("marque-C5AiJg0A.svg", "image/svg+xml", b"<svg/>"),
        ],
    };
    pub(in crate::web) const NAVIGATION: &str = "Sec-Fetch-Mode: navigate\r\n";

    pub(in crate::web) struct Bench {
        pub(in crate::web) site: Arc<Site>,
        _fixture: RoutingFixture,
    }

    impl Bench {
        pub(in crate::web) fn new(app: Option<&'static App>) -> Self {
            let fixture = RoutingFixture::new();
            let sessions = fixture.0.join("sessions");
            fs::create_dir(&sessions).unwrap();
            fs::set_permissions(&sessions, fs::Permissions::from_mode(0o700)).unwrap();
            let sign_in = SignIn::new(AuthSettings::from_vars(|_| None));
            let mut site =
                fixture.site_with(None, Console::for_tests(Sessions::at(sessions), sign_in));
            Arc::get_mut(&mut site).unwrap().console_app = app;
            Self {
                site,
                _fixture: fixture,
            }
        }

        /// Finishes the setup with an account that has no right, and gives its session.
        fn sign_in(&self) -> (DatabaseFile, String) {
            let database = RoutingFixture::finish_setup(&self.site.database);
            database
                .open()
                .execute(
                    "INSERT INTO users(username,password_hash) VALUES('atelier','empreinte')",
                    [],
                )
                .unwrap();
            let sessions = &self.site.admin.sessions;
            let token = sessions
                .issue("atelier".into(), "empreinte", 0, 60, None)
                .unwrap();
            (
                database,
                format!("{NAVIGATION}Cookie: __Host-pxe-session={token}\r\n"),
            )
        }

        async fn send(
            &self,
            secure: bool,
            method: &str,
            path: &str,
            headers: &str,
        ) -> RoutingReply {
            let port = if secure { 8443 } else { 8080 };
            let request = format!("{method} {path} HTTP/1.1\r\nHost: example.test:{port}\r\nConnection: close\r\n{headers}\r\n");
            let local = Ipv4Addr::LOCALHOST;
            send_request(&self.site, secure, (local, local), &request).await
        }

        pub(in crate::web) async fn get(&self, path: &str, headers: &str) -> RoutingReply {
            self.send(true, "GET", path, headers).await
        }
    }

    pub(in crate::web) fn assert_header(reply: &RoutingReply, header: &str) {
        assert!(
            reply.headers.lines().any(|line| line == header),
            "{header}\n{}",
            reply.headers
        );
    }

    #[tokio::test]
    async fn app_inactive_par_defaut() {
        let bench = Bench::new(None);
        for path in ["/app", "/app/", SCRIPT] {
            let pending = bench.get(path, NAVIGATION).await;
            assert_eq!(pending.status, 302, "{path}");
            assert_header(&pending, "location: /init/welcome");
        }
        let (_database, session) = bench.sign_in();
        for path in ["/app", "/app/", SCRIPT] {
            for (secure, headers) in [(true, ""), (true, session.as_str()), (false, NAVIGATION)] {
                let reply = bench.send(secure, "GET", path, headers).await;
                assert_eq!(
                    (reply.status, reply.body.as_str()),
                    (404, "Page introuvable\n"),
                    "{path}"
                );
            }
        }
    }

    #[tokio::test]
    async fn app_exige_une_session() {
        let bench = Bench::new(Some(&APP));
        let pending = bench.get("/app/", NAVIGATION).await;
        assert_eq!(pending.status, 302);
        assert_header(&pending, "location: /init/welcome");

        let (_database, session) = bench.sign_in();
        assert_eq!(bench.get("/app/", "").await.status, 401);
        let unknown = format!(
            "{NAVIGATION}Cookie: __Host-pxe-session={}\r\n",
            "0".repeat(32)
        );
        for headers in [NAVIGATION, &unknown] {
            let reply = bench.get("/app/", headers).await;
            assert_eq!(reply.status, 302);
            assert_header(&reply, "location: /login?next=%2fapp%2f");
            assert!(!reply.body.contains(PAGE));
        }
        let upgraded = bench.send(false, "GET", "/app/", &session).await;
        assert_eq!(upgraded.status, 302);
        assert_header(&upgraded, "location: https://example.test:8443/app/");

        for path in ["/app", "/app/"] {
            let reply = bench.get(path, &session).await;
            assert_eq!((reply.status, reply.body.as_str()), (200, PAGE), "{path}");
        }
        assert_eq!(bench.get("/app/inconnue", &session).await.status, 404);
    }

    #[tokio::test]
    async fn app_envoie_sa_politique_de_contenu() {
        let bench = Bench::new(Some(&APP));
        let (_database, session) = bench.sign_in();
        let reply = bench.get("/app/", &session).await;
        assert_header(&reply, "content-security-policy: default-src 'none'; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'; script-src 'self'; connect-src 'self'");
        assert_header(&reply, "content-type: text/html; charset=utf-8");
        assert_header(&reply, "x-content-type-options: nosniff");
        assert_header(&reply, "cache-control: no-store");
    }

    #[tokio::test]
    async fn fichiers_de_app_mis_en_cache() {
        let bench = Bench::new(Some(&APP));
        let _signed_in = bench.sign_in();
        for method in ["GET", "HEAD"] {
            let reply = bench.send(true, method, SCRIPT, "").await;
            assert_eq!(reply.status, 200);
            assert_header(&reply, "cache-control: public, max-age=31536000, immutable");
            assert_header(&reply, "content-type: text/javascript; charset=utf-8");
            assert_header(&reply, "x-content-type-options: nosniff");
            assert_header(&reply, "content-length: 10");
            assert_eq!(reply.body, if method == "GET" { "demarrer()" } else { "" });
        }
        for path in [
            "/app/assets/",
            "/app/assets/index-ancien.js",
            "/app/assets/../index.html",
        ] {
            let reply = bench.get(path, "").await;
            assert_eq!(reply.status, 404, "{path}");
            assert!(!reply.headers.contains("immutable"), "{path}");
        }
        assert_eq!(bench.send(false, "GET", SCRIPT, "").await.status, 404);
    }

    #[test]
    fn la_page_construite_ne_demande_que_des_fichiers_embarques() {
        let Some(app) = &BUILT else { return };
        for page in [app.page, app.entrance] {
            let page = std::str::from_utf8(page).unwrap();
            let requested: Vec<_> = page
                .split('"')
                .filter(|value| value.starts_with('/'))
                .collect();
            assert!(!requested.is_empty());
            for path in requested {
                let name = path.strip_prefix(ASSETS).expect(path);
                assert!(app.asset(name).is_some(), "{path}");
            }
        }
    }
}
