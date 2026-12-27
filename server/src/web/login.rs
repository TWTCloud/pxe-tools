// SPDX-License-Identifier: LGPL-3.0-only

//! The answers read by the sign-in screen of the React console, before any session. A password is
//! checked by the same code as the form of `/login`.

use super::{
    admin::{outside_local_mode, SignInRefusal},
    console,
    console_api::{error, method_not_allowed, not_found, received_on, MAX_BODY},
    jobs::json_reply,
    oidc::{Outcome, LOGIN_PREFIX},
    sessions,
    setup::redirect,
    Reply, Site,
};
use hyper::{
    body::Incoming,
    header::{HeaderValue, RETRY_AFTER, SET_COOKIE, X_CONTENT_TYPE_OPTIONS},
    http::request::Parts,
    StatusCode,
};
use serde_json::{json, Value};
use std::net::IpAddr;

pub(super) const API: &str = "/login/api/";

pub(super) async fn serve(
    site: &Site,
    route: &str,
    parts: &Parts,
    peer: IpAddr,
    body: Incoming,
    setup_reachable: bool,
    trial: Option<u16>,
) -> Reply {
    let mut reply = answer(site, route, parts, peer, body, setup_reachable, trial)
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
    setup_reachable: bool,
    trial: Option<u16>,
) -> Result<Reply, Reply> {
    let data = received_on(site, parts, peer, trial, body, MAX_BODY).await?;
    match (route, data) {
        ("options", None) => Ok(success(options(site))),
        ("session", Some(data)) => {
            if setup_reachable
                && site
                    .setup
                    .landing(&site.database, StatusCode::SEE_OTHER)
                    .await
                    .is_some()
            {
                return Err(error(
                    StatusCode::CONFLICT,
                    "closed",
                    "Le premier démarrage n’est pas terminé.",
                    None,
                ));
            }
            sign_in(site, parts, peer, &data).await
        }
        ("options" | "session", _) => Err(method_not_allowed()),
        _ => Err(not_found()),
    }
}

fn options(site: &Site) -> Value {
    let sign_in = &site.admin.sign_in;
    let mode = match outside_local_mode().map(|refusal| refusal.status()) {
        None => "local",
        Some(StatusCode::UNAUTHORIZED) => "proxy",
        Some(_) => "unavailable",
    };
    json!({
        "mode": mode,
        "providers": sign_in.providers().iter().map(|provider| json!({
            "label": provider.label,
            "address": format!("{LOGIN_PREFIX}{}", provider.name),
        })).collect::<Vec<_>>(),
        "break_glass_only": !sign_in.local_enabled(),
        "settings_valid": sign_in.settings_valid(),
    })
}

async fn sign_in(site: &Site, parts: &Parts, peer: IpAddr, data: &Value) -> Result<Reply, Reply> {
    if outside_local_mode().is_some() {
        return Err(unavailable());
    }
    let username = data["username"].as_str().unwrap_or_default().trim();
    let password = data["password"].as_str().unwrap_or_default();
    for (value, field) in [(username, "username"), (password, "password")] {
        if value.is_empty() || (field == "username" && value.len() > 256) {
            return Err(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "missing",
                "Saisissez votre identifiant et votre mot de passe.",
                Some(field),
            ));
        }
    }
    let next = home(sessions::local_next(
        data["next"].as_str().unwrap_or_default(),
    ));
    let (token, next) = site
        .admin
        .authenticate(
            &parts.headers,
            peer,
            &site.database,
            username,
            password,
            next,
        )
        .await
        .map_err(refused)?;
    let mut reply = success(json!({ "next": next }));
    sessions::set_cookie(&mut reply, &token);
    Ok(reply)
}

/// Hands the end of a provider's round trip to the sign-in screen. The session opens from there: the
/// browser withholds a `SameSite=Strict` cookie from a page reached by redirection from the provider.
pub(super) fn outcome(reply: Reply, provider: &str) -> Reply {
    let Some(outcome) = reply.extensions().get::<Outcome>() else {
        return reply;
    };
    let mut query = form_urlencoded::Serializer::new(String::new());
    let location = match outcome {
        Outcome::Failed(cause) => {
            query
                .append_pair("failed", cause)
                .append_pair("provider", provider);
            format!("/login?{}", query.finish())
        }
        // In the fragment, the code stays out of the logs of the proxies on the way.
        Outcome::Unknown(code) => format!("/login?access=unknown#code={code}"),
        Outcome::Opened(next) => {
            query.append_pair("opened", home(next));
            format!("/login?{}", query.finish())
        }
    };
    let mut handed = redirect(StatusCode::SEE_OTHER, location);
    for cookie in reply.headers().get_all(SET_COOKIE) {
        handed.headers_mut().append(SET_COOKIE, cookie.clone());
    }
    handed
}

/// The default page after a sign-in is the React console.
fn home(next: &str) -> &str {
    match next {
        "/admin/" => console::HOME,
        next => next,
    }
}

fn refused(refusal: SignInRefusal) -> Reply {
    match refusal {
        // 401 is kept for a session to open again: the console leaves the page when it reads it.
        SignInRefusal::Credentials | SignInRefusal::Changed => error(
            StatusCode::FORBIDDEN,
            "invalid_credentials",
            "Identifiant ou mot de passe incorrect.",
            Some("password"),
        ),
        SignInRefusal::Directory => error(
            StatusCode::FORBIDDEN,
            "directory_account",
            "Ce compte passe par l’annuaire.",
            None,
        ),
        SignInRefusal::Limited => {
            let mut reply = error(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "Trop d’essais depuis cette adresse. Patientez une minute.",
                None,
            );
            reply.headers_mut().insert(RETRY_AFTER, 60.into());
            reply
        }
        SignInRefusal::Busy | SignInRefusal::Unavailable => unavailable(),
    }
}

fn unavailable() -> Reply {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "La connexion est indisponible. Réessayez dans un instant.",
        None,
    )
}

fn success(value: Value) -> Reply {
    json_reply(StatusCode::OK, value).expect("valid sign-in answer")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::{
        console::tests::{assert_header, Bench, APP, ENTRANCE, NAVIGATION},
        oidc,
        testing::{send_request, RoutingFixture, RoutingReply},
    };
    use std::net::Ipv4Addr;

    async fn sign_in(bench: &Bench, origin: &str, body: Value) -> RoutingReply {
        let body = body.to_string();
        let request = format!(
            "POST /login/api/session HTTP/1.1\r\nHost: example.test:8443\r\nConnection: close\r\nOrigin: {origin}\r\nX-PXE-Console-Request: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let local = Ipv4Addr::LOCALHOST;
        send_request(&bench.site, true, (local, local), &request).await
    }

    const ORIGIN: &str = "https://example.test:8443";

    fn body(reply: &RoutingReply) -> Value {
        serde_json::from_str(&reply.body).unwrap()
    }

    #[tokio::test]
    async fn a_password_opens_the_console() {
        let bench = Bench::new(Some(&APP));
        let early = sign_in(
            &bench,
            ORIGIN,
            json!({"username": "atelier", "password": "x"}),
        )
        .await;
        assert_eq!(
            body(&early)["error"],
            "closed",
            "nobody can sign in before the setup"
        );

        let database = RoutingFixture::finish_setup(&bench.site.database);
        database
            .open()
            .execute(
                "INSERT INTO users(username,password_hash) VALUES('atelier',?1)",
                [bcrypt::hash("douze-lettres", 4).unwrap()],
            )
            .unwrap();
        let page = bench.get("/login?next=%2Fapp%2F", NAVIGATION).await;
        assert_eq!((page.status, page.body.as_str()), (200, ENTRANCE));
        let options = bench.get("/login/api/options", "").await;
        assert_header(&options, "cache-control: no-store");
        assert_eq!(
            body(&options),
            json!({"mode": "local", "providers": [], "break_glass_only": false, "settings_valid": true})
        );

        let account = |password: &str, next: &str| json!({"username": " atelier ", "password": password, "next": next});
        for (next, opened) in [
            ("", "/app/"),
            ("/admin/", "/app/"),
            ("https://ailleurs.test/", "/app/"),
            ("//ailleurs.test/", "/app/"),
            ("/app/#/appareils/atelier-03", "/app/#/appareils/atelier-03"),
        ] {
            let accepted = sign_in(&bench, ORIGIN, account("douze-lettres", next)).await;
            assert_eq!(accepted.status, 200, "{}", accepted.body);
            assert_eq!(body(&accepted)["next"], opened);
            assert!(
                accepted.headers.contains("set-cookie: __host-pxe-session="),
                "{}",
                accepted.headers
            );
        }

        let refused = sign_in(
            &bench,
            "https://ailleurs.test",
            account("douze-lettres", ""),
        )
        .await;
        assert_eq!(body(&refused)["error"], "invalid_origin");
        let missing = sign_in(&bench, ORIGIN, account("", "")).await;
        assert_eq!(
            (missing.status, &body(&missing)["field"]),
            (422, &json!("password"))
        );
    }

    #[tokio::test]
    async fn refused_passwords_run_into_the_common_limit() {
        let bench = Bench::new(Some(&APP));
        let _database = RoutingFixture::finish_setup(&bench.site.database);
        // The form counts in the same place.
        for _ in 0..19 {
            assert!(bench
                .site
                .admin
                .reserve_attempt(IpAddr::V4(Ipv4Addr::LOCALHOST))
                .is_some());
        }
        let account = json!({"username": "inconnu", "password": "douze-lettres"});
        let refused = sign_in(&bench, ORIGIN, account.clone()).await;
        assert_eq!(
            (refused.status, &body(&refused)["error"]),
            (403, &json!("invalid_credentials"))
        );
        assert!(!refused.headers.contains("set-cookie"));
        let limited = sign_in(&bench, ORIGIN, account).await;
        assert_eq!(limited.status, 429);
        assert_header(&limited, "retry-after: 60");
    }

    #[tokio::test]
    async fn a_failed_round_trip_is_shown_by_the_sign_in_screen() {
        for (app, status) in [(Some(&APP), 303), (None, 404)] {
            let bench = Bench::new(app);
            let _database = RoutingFixture::finish_setup(&bench.site.database);
            let reply = bench.get("/login/oidc/exemple", NAVIGATION).await;
            assert_eq!(reply.status, status);
            if app.is_some() {
                assert_header(&reply, "location: /login?failed=absent&provider=exemple");
            } else {
                assert!(reply
                    .body
                    .contains("Ce fournisseur d’identité n’est pas configuré."));
            }
        }
    }

    #[test]
    fn the_end_of_a_round_trip_keeps_its_cookies() {
        let location = |reply: &Reply| reply.headers()["location"].to_str().unwrap().to_owned();
        let handed = outcome(oidc::unknown("7KQ2-M9XD-4HTR"), "exemple");
        assert_eq!(
            location(&handed),
            "/login?access=unknown#code=7KQ2-M9XD-4HTR"
        );
        assert!(
            handed.headers().contains_key(SET_COOKIE),
            "the round trip is forgotten"
        );

        let mut opened = success(json!({}));
        opened
            .extensions_mut()
            .insert(Outcome::Opened("/admin/".into()));
        sessions::set_cookie(&mut opened, "jeton");
        let handed = outcome(opened, "exemple");
        assert_eq!(location(&handed), "/login?opened=%2Fapp%2F");
        assert!(handed.headers().contains_key(SET_COOKIE));
    }

    #[tokio::test]
    async fn without_the_console_the_form_is_unchanged() {
        let bench = Bench::new(None);
        let _database = RoutingFixture::finish_setup(&bench.site.database);
        let page = bench.get("/login", NAVIGATION).await;
        assert!(page
            .body
            .contains(r#"<form class="form-stack" method="post" action="/login">"#));
        assert_eq!(bench.get("/login/api/options", "").await.status, 404);
    }
}
