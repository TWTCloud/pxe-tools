// SPDX-License-Identifier: LGPL-3.0-only

use super::Reply;
use futures_util::FutureExt;
use http_body_util::BodyExt;
use rusqlite::Connection;
use std::path::PathBuf;

const SCHEMA: &str = include_str!("../../../app/db/schema.sqlite.sql");

pub(super) fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db
}

// For the handlers that open the database themselves.
pub(super) struct DatabaseFile(pub(super) PathBuf);

impl DatabaseFile {
    pub(super) fn new(seed: &str) -> Self {
        let name = crate::random_hex::<16>().unwrap();
        let file = Self(
            std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("pxe-tools-test-{name}.sqlite")),
        );
        file.open()
            .execute_batch(&format!("{SCHEMA}{seed}"))
            .unwrap();
        file
    }

    pub(super) fn open(&self) -> Connection {
        Connection::open(&self.0).unwrap()
    }
}

impl Drop for DatabaseFile {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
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
