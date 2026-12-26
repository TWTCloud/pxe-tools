// SPDX-License-Identifier: LGPL-3.0-only

//! The answers read by the setup screens of the React console. Each one applies the checks of the
//! form it replaces; which screens can be opened is still decided by the pages of the wizard.

use super::{
    read_stage, setup_cookie, valid_password, valid_username, Refusal, SetupCodeHelp, Stage, Wizard,
};
use crate::web::{
    admin::Action,
    console_api::{authorized, error, method_not_allowed, received, MAX_BODY},
    jobs::json_reply,
    onboarding::ApiRoute,
    sessions, startup_updates, Reply, Site, UPDATE,
};
use hyper::{
    body::Incoming,
    header::{HeaderMap, HeaderValue, LOCATION, RETRY_AFTER, SET_COOKIE, X_CONTENT_TYPE_OPTIONS},
    http::request::Parts,
    StatusCode,
};
use serde_json::{json, Value};
use std::{net::IpAddr, path::Path};

pub(in crate::web) const PREFIX: &str = "/init/api/";

pub(in crate::web) async fn serve(
    site: &Site,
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
    site: &Site,
    route: &str,
    parts: &Parts,
    peer: IpAddr,
    body: Incoming,
) -> Result<Reply, Reply> {
    let data = received(site, parts, peer, body, MAX_BODY).await?;
    if !matches!(route, "access" | "code" | "account" | "update") {
        let action = Action::ApiSetup(ApiRoute::find(route, data.as_ref())?);
        return Ok(authorized(site, parts, peer, action).await);
    }
    match (route, data) {
        ("access", None) => {
            still_open(&site.database).await?;
            startup_updates::prepare();
            Ok(site.setup.access(&site.database, &parts.headers).await)
        }
        ("update", data) => {
            still_open(&site.database).await?;
            site.setup.require_code(&parts.headers)?;
            if let Some(data) = data {
                site.setup.act_on_update(&site.database, &data).await?;
            }
            Ok(success(startup_updates::view(&site.database).await))
        }
        ("code", Some(data)) => site.setup.accept_code(&site.database, &data).await,
        ("account", Some(data)) => {
            site.setup
                .accept_account(&site.database, &parts.headers, &data, &site.admin.sessions)
                .await
        }
        _ => Err(method_not_allowed()),
    }
}

impl Wizard {
    async fn access(&self, config: &Path, headers: &HeaderMap) -> Reply {
        let update = startup_updates::view(config).await;
        success(json!({
            // The restart changed the code: the page says why it is asked again.
            "updated_to": (update["state"] == "installed").then(|| update["installed"].clone()),
            "container": matches!(self.code_help, SetupCodeHelp::Container),
            "granted": self.authorized(headers),
        }))
    }

    async fn accept_code(&self, config: &Path, data: &Value) -> Result<Reply, Reply> {
        still_open(config).await?;
        let supplied = data["code"].as_str().unwrap_or_default();
        if !self.attempt(supplied).map_err(refused_attempt)? {
            return Err(error(
                StatusCode::FORBIDDEN,
                "invalid_code",
                "Ce n’est pas le code de configuration actuel.",
                Some("code"),
            ));
        }
        let token = self.grant(config).await.map_err(translated)?;
        let update = startup_updates::view(config).await;
        let next = match update["state"].as_str() {
            Some("none" | "current" | "installed") => "/init/admin",
            _ => UPDATE,
        };
        next_step(setup_cookie(&token, next))
    }

    fn require_code(&self, headers: &HeaderMap) -> Result<(), Reply> {
        if self.authorized(headers) {
            return Ok(());
        }
        Err(error(
            StatusCode::FORBIDDEN,
            "code_required",
            "Redonnez le code de configuration pour continuer.",
            None,
        ))
    }

    /// With a version: installs it, if it is still the one on offer. Without: looks again.
    async fn act_on_update(&self, config: &Path, data: &Value) -> Result<(), Reply> {
        let Some(version) = data["install"].as_str() else {
            return if startup_updates::check_again(config).await {
                Ok(())
            } else {
                Err(unavailable())
            };
        };
        let queued = self.queue_offer(config, version).await;
        if queued.status() == StatusCode::SEE_OTHER {
            return Ok(());
        }
        Err(if startup_updates::approved_apt_offer(version).is_none() {
            error(
                StatusCode::CONFLICT,
                "changed",
                "La version proposée a changé. Rien n’a été installé.",
                None,
            )
        } else {
            translated(queued)
        })
    }

    async fn accept_account(
        &self,
        config: &Path,
        headers: &HeaderMap,
        data: &Value,
        sessions: &sessions::Sessions,
    ) -> Result<Reply, Reply> {
        still_open(config).await?;
        self.require_code(headers)?;
        let username = data["username"].as_str().unwrap_or_default().trim();
        let password = data["password"].as_str().unwrap_or_default();
        if !valid_username(username) {
            return Err(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_username",
                "Choisissez un identifiant sans deux-points, de 256 caractères au plus.",
                Some("username"),
            ));
        }
        if !valid_password(password) {
            return Err(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_password",
                "Choisissez un mot de passe d’au moins 12 caractères et de 72 octets au plus.",
                Some("password"),
            ));
        }
        let browser = Some((sessions.clone(), sessions::token(headers)));
        next_step(
            self.open_account(
                config,
                username.to_owned(),
                password.to_owned(),
                browser,
                "/init/usage",
            )
            .await,
        )
    }
}

/// Another tab may have finished the setup, or an administrator started a reset.
async fn still_open(config: &Path) -> Result<(), Reply> {
    match read_stage(config).await {
        Some(Stage::Database | Stage::Admin | Stage::ResetFailed) => Ok(()),
        Some(Stage::Resetting | Stage::Closed) => Err(error(
            StatusCode::CONFLICT,
            "closed",
            "Cette étape de la configuration est terminée.",
            None,
        )),
        None => Err(unavailable()),
    }
}

/// The page the form would have led to, with the cookies it sets.
fn next_step(redirect: Reply) -> Result<Reply, Reply> {
    if redirect.status() != StatusCode::SEE_OTHER {
        return Err(translated(redirect));
    }
    let headers = redirect.headers();
    let mut reply = success(json!({
        "next": headers.get(LOCATION).and_then(|next| next.to_str().ok()),
    }));
    for cookie in headers.get_all(SET_COOKIE) {
        reply.headers_mut().append(SET_COOKIE, cookie.clone());
    }
    Ok(reply)
}

fn success(value: Value) -> Reply {
    json_reply(StatusCode::OK, value).expect("valid setup answer")
}

fn refused_attempt(refusal: Refusal) -> Reply {
    let Refusal::Wait(seconds) = refusal else {
        return unavailable();
    };
    let mut reply = error(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Trop de codes refusés. Patientez avant de réessayer.",
        None,
    );
    reply.headers_mut().insert(RETRY_AFTER, seconds.into());
    reply
}

/// The checks shared with the forms refuse in plain text.
fn translated(refusal: Reply) -> Reply {
    match refusal.status() {
        StatusCode::CONFLICT => error(
            StatusCode::CONFLICT,
            "busy",
            "Une configuration ou une mise à jour est déjà en cours.",
            None,
        ),
        _ => unavailable(),
    }
}

fn unavailable() -> Reply {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "Le serveur est occupé ou indisponible. Réessayez dans un instant.",
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::{
        console::tests::{assert_header, Bench, APP, ENTRANCE, NAVIGATION},
        testing::{send_request, DatabaseFile, RoutingFixture, RoutingReply},
    };
    use std::{net::Ipv4Addr, sync::Arc};

    const CODE: &str = "31826574";

    fn bench() -> Bench {
        let mut bench = Bench::new(Some(&APP));
        Arc::get_mut(&mut bench.site).unwrap().setup.code = Some(CODE.into());
        bench
    }

    async fn give(bench: &Bench, code: &str) -> RoutingReply {
        post(bench, "code", "", json!({ "code": code })).await
    }

    async fn post(bench: &Bench, route: &str, headers: &str, body: Value) -> RoutingReply {
        send(bench, "https://example.test:8443", route, headers, body).await
    }

    async fn send(
        bench: &Bench,
        origin: &str,
        route: &str,
        headers: &str,
        body: Value,
    ) -> RoutingReply {
        let body = body.to_string();
        let request = format!(
            "POST /init/api/{route} HTTP/1.1\r\nHost: example.test:8443\r\nConnection: close\r\nOrigin: {origin}\r\nX-PXE-Console-Request: 1\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let local = Ipv4Addr::LOCALHOST;
        send_request(&bench.site, true, (local, local), &request).await
    }

    /// The proof given to the browser. The bench gives headers in lower case.
    fn granted(accepted: &RoutingReply) -> String {
        let cookie = accepted
            .headers
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap();
        let (cookie, attributes) = cookie.split_once("; ").unwrap();
        assert_eq!(
            attributes,
            "path=/; secure; httponly; samesite=strict; max-age=900"
        );
        let token = cookie.split_once('=').unwrap().1;
        format!("Cookie: {}={token}\r\n", super::super::SETUP_COOKIE)
    }

    fn body(reply: &RoutingReply) -> Value {
        serde_json::from_str(&reply.body).unwrap()
    }

    #[tokio::test]
    async fn the_code_opens_the_next_step_to_this_browser_only() {
        let bench = bench();
        for path in ["/init", "/init/welcome", "/init/code"] {
            let page = bench.get(path, NAVIGATION).await;
            assert_eq!((page.status, page.body.as_str()), (200, ENTRANCE), "{path}");
        }
        let accepted = give(&bench, "3182-6574").await;
        assert_eq!(accepted.status, 200, "{}", accepted.body);
        assert_eq!(body(&accepted)["next"], "/init/admin");
        let cookie = granted(&accepted);

        for (headers, granted) in [("", false), (cookie.as_str(), true)] {
            let access = bench.get("/init/api/access", headers).await;
            assert_header(&access, "cache-control: no-store");
            assert_header(&access, "x-content-type-options: nosniff");
            assert_eq!(
                body(&access),
                json!({ "container": false, "granted": granted, "updated_to": null })
            );
        }
        let closed = bench.get("/init/admin", NAVIGATION).await;
        assert_header(&closed, "location: /init/code");
        let open = bench
            .get("/init/admin", &format!("{NAVIGATION}{cookie}"))
            .await;
        assert_eq!(open.status, 200);
    }

    #[tokio::test]
    async fn five_wrong_codes_impose_a_pause_shared_with_the_form() {
        let bench = bench();
        for _ in 0..super::super::MAX_CODE_FAILURES {
            let refused = give(&bench, "00000000").await;
            assert_eq!(refused.status, 403);
            assert_eq!(body(&refused)["error"], "invalid_code");
            assert!(!refused.headers.contains("set-cookie"));
        }
        let paused = give(&bench, CODE).await;
        assert_eq!(paused.status, 429);
        assert_header(&paused, "retry-after: 30");
        assert!(!paused.headers.contains("set-cookie"));
        assert!(bench.site.setup.check_code(CODE).is_err());
    }

    #[tokio::test]
    async fn the_account_needs_the_code_and_the_common_rules() {
        let bench = bench();
        let account =
            |username: &str, password: &str| json!({ "username": username, "password": password });
        let refused = post(&bench, "account", "", account("atelier", "douze-lettres")).await;
        assert_eq!(refused.status, 403);
        assert_eq!(body(&refused)["error"], "code_required");

        let cookie = granted(&give(&bench, CODE).await);
        for (username, password, field) in [
            (" ", "douze-lettres", "username"),
            ("ate:lier", "douze-lettres", "username"),
            ("atelier", "onze-lettre", "password"),
            ("atelier", &"é".repeat(37), "password"),
        ] {
            let refused = post(&bench, "account", &cookie, account(username, password)).await;
            assert_eq!(refused.status, 422);
            assert_eq!(body(&refused)["field"], field);
        }
        assert!(!bench.site.database.exists(), "a refusal creates nothing");
        // The refusals did not consume the proof.
        assert_eq!(
            body(&bench.get("/init/api/access", &cookie).await)["granted"],
            true
        );
    }

    #[tokio::test]
    async fn the_update_is_reserved_to_the_browser_that_gave_the_code() {
        let bench = bench();
        let closed = bench.get("/init/update", NAVIGATION).await;
        assert_header(&closed, "location: /init/code");
        let refused = bench.get("/init/api/update", "").await;
        assert_eq!(body(&refused)["error"], "code_required");
        let refused = post(&bench, "update", "", json!({ "install": "1.1" })).await;
        assert_eq!(body(&refused)["error"], "code_required");

        let cookie = granted(&give(&bench, CODE).await);
        let page = bench
            .get("/init/update", &format!("{NAVIGATION}{cookie}"))
            .await;
        assert_eq!((page.status, page.body.as_str()), (200, ENTRANCE));
        assert_eq!(
            body(&bench.get("/init/api/update", &cookie).await),
            json!({ "state": "none" })
        );
        // Only the version found by the server can be installed.
        let refused = post(&bench, "update", &cookie, json!({ "install": "9.9" })).await;
        assert_eq!(refused.status, 409);
        assert_eq!(body(&refused)["error"], "changed");
        assert!(!bench.site.database.exists(), "nothing was queued");
    }

    #[tokio::test]
    async fn another_site_cannot_try_codes() {
        let bench = bench();
        let refused = send(
            &bench,
            "https://ailleurs.test",
            "code",
            "",
            json!({ "code": CODE }),
        )
        .await;
        assert_eq!(refused.status, 403);
        assert_eq!(body(&refused)["error"], "invalid_origin");
        assert!(!refused.headers.contains("set-cookie"));
    }

    #[tokio::test]
    async fn the_code_is_useless_once_the_setup_is_finished() {
        let bench = bench();
        let _database = RoutingFixture::finish_setup(&bench.site.database);
        let refused = give(&bench, CODE).await;
        assert_eq!(refused.status, 409);
        assert_eq!(body(&refused)["error"], "closed");
        assert_eq!(bench.get("/init/api/access", "").await.status, 409);
        assert!(!refused.headers.contains("set-cookie"));
    }

    #[tokio::test]
    async fn a_reset_is_followed_at_one_address() {
        let mut bench = bench();
        let file = DatabaseFile::new(
            "INSERT INTO settings(key,value) VALUES('db_init_done','1');
             INSERT INTO init_jobs(job_type,status) VALUES('system:factory_reset_wipe','running');",
        );
        let config = json!({ "driver": "sqlite", "path": file.0 }).to_string();
        std::fs::write(&bench.site.database, config).unwrap();

        let page = bench.get("/init", NAVIGATION).await;
        assert_eq!((page.status, page.body.as_str()), (200, ENTRANCE));
        let elsewhere = bench.get("/init/code", NAVIGATION).await;
        assert_eq!(elsewhere.status, 302);
        assert!(elsewhere.headers.contains("location: /init"));
        let state = bench.get("/init/reset-status", "").await;
        assert_eq!(
            body(&state),
            json!({ "state": "pending", "network_active": false })
        );

        file.open()
            .execute("UPDATE init_jobs SET status='failed'", [])
            .unwrap();
        for path in ["/init", "/init/code"] {
            let page = bench.get(path, NAVIGATION).await;
            assert_eq!((page.status, page.body.as_str()), (200, ENTRANCE), "{path}");
        }
        let state = bench.get("/init/reset-status", "").await;
        assert_eq!(
            body(&state),
            json!({ "state": "failed", "network_active": false })
        );

        Arc::get_mut(&mut bench.site).unwrap().console_app = None;
        let page = bench.get("/init", NAVIGATION).await;
        assert!(page.body.contains("Réinitialisation interrompue"));
        file.open()
            .execute("UPDATE init_jobs SET status='running'", [])
            .unwrap();
        let page = bench.get("/init/code", NAVIGATION).await;
        assert!(page.body.contains("data-reset-progress"));
    }

    #[tokio::test]
    async fn nothing_changes_without_the_console_switch() {
        let mut bench = bench();
        Arc::get_mut(&mut bench.site).unwrap().console_app = None;
        assert_eq!(bench.get("/init/api/access", "").await.status, 404);
        assert_eq!(give(&bench, CODE).await.status, 404);
        let page = bench.get("/init/code", NAVIGATION).await;
        assert_eq!(page.status, 200);
        assert!(page.body.contains(r#"action="/init/code""#));
    }
}
