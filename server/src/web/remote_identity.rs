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
