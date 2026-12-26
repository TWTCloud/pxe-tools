// SPDX-License-Identifier: LGPL-3.0-only

//! The answers read by the setup screens of the React console. Each one applies the checks of the
//! form it replaces; which screens can be opened is still decided by the pages of the wizard.

use super::{read_stage, set_setup_cookie, Refusal, SetupCodeHelp, Stage, Wizard};
use crate::web::{
    console_api::{error, method_not_allowed, not_found, received, MAX_BODY},
    jobs::json_reply,
    Reply, Site,
};
use hyper::{
    body::Incoming,
    header::{HeaderMap, HeaderValue, RETRY_AFTER, X_CONTENT_TYPE_OPTIONS},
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
    if !matches!(route, "access" | "code") {
        return Err(not_found());
    }
    match (route, received(site, parts, peer, body, MAX_BODY).await?) {
        ("access", None) => Ok(site.setup.access(&parts.headers)),
        ("code", Some(data)) => site.setup.accept_code(&site.database, &data).await,
        _ => Err(method_not_allowed()),
    }
}

impl Wizard {
    fn access(&self, headers: &HeaderMap) -> Reply {
        success(json!({
            "container": matches!(self.code_help, SetupCodeHelp::Container),
            "granted": self.authorized(headers),
        }))
    }

    async fn accept_code(&self, config: &Path, data: &Value) -> Result<Reply, Reply> {
        match read_stage(config).await {
            Some(Stage::Database | Stage::Admin | Stage::ResetFailed) => {}
            Some(Stage::Resetting | Stage::Closed) => {
                return Err(error(
                    StatusCode::CONFLICT,
                    "closed",
                    "Le code de configuration n’est plus demandé.",
                    None,
                ))
            }
            None => return Err(unavailable()),
        }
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
        let mut reply = success(json!({ "next": "/init/admin" }));
        set_setup_cookie(&mut reply, &token);
        Ok(reply)
    }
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
        testing::{send_request, RoutingFixture, RoutingReply},
    };
    use std::{net::Ipv4Addr, sync::Arc};

    const CODE: &str = "31826574";

    fn bench() -> Bench {
        let mut bench = Bench::new(Some(&APP));
        Arc::get_mut(&mut bench.site).unwrap().setup.code = Some(CODE.into());
        bench
    }

    async fn give(bench: &Bench, code: &str) -> RoutingReply {
        post(bench, "https://example.test:8443", code).await
    }

    async fn post(bench: &Bench, origin: &str, code: &str) -> RoutingReply {
        let body = json!({ "code": code }).to_string();
        let request = format!(
            "POST /init/api/code HTTP/1.1\r\nHost: example.test:8443\r\nConnection: close\r\nOrigin: {origin}\r\nX-PXE-Console-Request: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let local = Ipv4Addr::LOCALHOST;
        send_request(&bench.site, true, (local, local), &request).await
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
        let cookie = accepted
            .headers
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap();
        // The bench gives headers in lower case.
        let (cookie, attributes) = cookie.split_once("; ").unwrap();
        assert_eq!(
            attributes,
            "path=/; secure; httponly; samesite=strict; max-age=900"
        );
        let token = cookie.split_once('=').unwrap().1;
        let cookie = format!("Cookie: {}={token}\r\n", super::super::SETUP_COOKIE);

        for (headers, granted) in [("", false), (cookie.as_str(), true)] {
            let access = bench.get("/init/api/access", headers).await;
            assert_header(&access, "cache-control: no-store");
            assert_header(&access, "x-content-type-options: nosniff");
            assert_eq!(
                body(&access),
                json!({ "container": false, "granted": granted })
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
    async fn another_site_cannot_try_codes() {
        let bench = bench();
        let refused = post(&bench, "https://ailleurs.test", CODE).await;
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
        assert!(!refused.headers.contains("set-cookie"));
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
