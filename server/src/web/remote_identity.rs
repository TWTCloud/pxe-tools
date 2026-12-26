// SPDX-License-Identifier: LGPL-3.0-only

//! Reçoit l’empreinte que la commande de préparation d’un serveur distant déclare.

use super::{plain, ErrorBox, Reply};
use crate::{
    configured_database, connect,
    remote_hosts::{self, Declared, Failure},
};
use hyper::StatusCode;
use rusqlite::{OpenFlags, TransactionBehavior};
use serde::Deserialize;
use std::path::Path;

pub(super) const ROUTE: &str = "/api/remote-hosts/identity";
pub(super) const BODY_LIMIT: usize = 8192;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    host: i64,
    key: String,
    proof: String,
}

pub(super) fn receive(config: &Path, body: &[u8]) -> Result<Reply, ErrorBox> {
    let Ok(given) = serde_json::from_slice::<Declaration>(body) else {
        return Ok(plain(StatusCode::BAD_REQUEST, "invalid declaration\n"));
    };
    let path = configured_database(config).ok_or("Base de données introuvable")?;
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let outcome = match remote_hosts::declare(&tx, given.host, &given.key, &given.proof) {
        Ok(outcome) => outcome,
        Err(Failure::Internal(error)) => return Err(error),
        Err(Failure::Refused(message)) => return Err(message.into()),
    };
    tx.commit()?;
    Ok(match outcome {
        Declared::Accepted => plain(StatusCode::OK, "recorded\n"),
        Declared::Different => plain(StatusCode::CONFLICT, "administrator review required\n"),
        Declared::Refused => plain(StatusCode::FORBIDDEN, "declaration refused\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::{
        admin,
        testing::{send_request, RoutingFixture},
    };
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn the_declaration_is_read_over_https_only_and_answers_the_same_to_every_stranger() {
        let fixture = RoutingFixture::new();
        let site = fixture.site_with(None, admin::Console::new());
        let _database = RoutingFixture::finish_setup(&site.database);
        let unknown = r#"{"host":1,"key":"ssh-ed25519 AAAA","proof":"00"}"#;
        let oversized = "x".repeat(BODY_LIMIT + 1);
        for (secure, method, body, status) in [
            (false, "POST", unknown, 404),
            (true, "GET", "", 405),
            (true, "POST", "", 400),
            (true, "POST", "{\"host\":1}", 400),
            (true, "POST", oversized.as_str(), 400),
            (true, "POST", unknown, 403),
        ] {
            let request = format!(
                "{method} {ROUTE} HTTP/1.1\r\nHost: example.test:8443\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let peers = (Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST);
            let reply = send_request(&site, secure, peers, &request).await;
            assert_eq!(reply.status, status, "HTTPS={secure} {method} {}", body.len());
        }
    }
}
