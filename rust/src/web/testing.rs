// SPDX-License-Identifier: LGPL-3.0-only

use super::Reply;
use futures_util::FutureExt;
use http_body_util::BodyExt;
use rusqlite::Connection;

pub(super) fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
        .unwrap();
    db
}

pub(super) fn html(reply: Reply) -> String {
    let body = reply
        .into_body()
        .collect()
        .now_or_never()
        .expect("complete body")
        .unwrap()
        .to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}
