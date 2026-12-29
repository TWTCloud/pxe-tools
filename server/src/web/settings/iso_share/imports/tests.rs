// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::web::testing::{html, DatabaseFile};

#[test]
fn validate_source_fields_and_reserve_one_import_per_digest() {
    let file = DatabaseFile::new("");
    let sha256 = "FE".repeat(32);
    let form = |name, url, sha| {
        form_urlencoded::Serializer::new(String::new())
            .append_pair("name", name)
            .append_pair("url", url)
            .append_pair("sha256", sha)
            .finish()
    };
    for (name, url, sha, field) in [
        (
            "../image.iso",
            "https://mirror.example/image.iso",
            sha256.as_str(),
            "name",
        ),
        (
            "image.iso",
            "http://mirror.example/image.iso",
            sha256.as_str(),
            "url",
        ),
        (
            "image.iso",
            "https://user:pass@mirror.example/image.iso",
            sha256.as_str(),
            "url",
        ),
        (
            "image.iso",
            "https://mirror.example:8443/image.iso",
            sha256.as_str(),
            "url",
        ),
        (
            "image.iso",
            "https://mirror.example/image.iso#file",
            sha256.as_str(),
            "url",
        ),
        (
            "image.iso",
            "https://mirror.example/image.iso",
            "bad",
            "sha256",
        ),
    ] {
        let reply = import(&file.0, form(name, url, sha).as_bytes(), None).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            serde_json::from_str::<Value>(&html(reply)).unwrap()["field"],
            field
        );
    }

    let body = form(
        "image.iso",
        "https://mirror.example/image.iso?temporary=private",
        &sha256,
    );
    assert_eq!(
        import(&file.0, body.as_bytes(), Some("Native uniquement"))
            .unwrap()
            .status(),
        409
    );
    assert_eq!(
        import(&file.0, body.as_bytes(), None).unwrap().status(),
        202
    );
    assert_eq!(
        import(&file.0, body.as_bytes(), None).unwrap().status(),
        409
    );
    let state = state(&file.open(), Path::new("/nonexistent")).unwrap();
    assert_eq!(state["images"][0]["filename"], "iso-1-image.iso");
    assert_eq!(state["images"][0]["sha256"], sha256.to_ascii_lowercase());
    assert_eq!(state["images"][0]["status"], "pending");
    assert_eq!(state["published"], json!([]));
    assert!(!state.to_string().contains("temporary"));
}

#[test]
fn removal_checks_the_import_state_and_is_idempotent() {
    let file = DatabaseFile::new("");
    let sha256 = "03".repeat(32);
    let body = format!("name=test.iso&url=https%3A%2F%2Fmirror.example%2Ftest.iso&sha256={sha256}");
    import(&file.0, body.as_bytes(), None).unwrap();
    let db = file.open();
    db.execute("UPDATE init_jobs SET status='running' WHERE id=1", [])
        .unwrap();
    assert_eq!(delete(&file.0, b"id=1").unwrap().status(), 409);
    assert_eq!(delete(&file.0, b"id=16").unwrap().status(), 404);

    db.execute("UPDATE init_jobs SET status='pending' WHERE id=1", [])
        .unwrap();
    let remove =
        || serde_json::from_str::<Value>(&html(delete(&file.0, b"id=1").unwrap())).unwrap();
    assert_eq!(remove(), remove());
    let state = state(&db, Path::new("/nonexistent")).unwrap();
    assert_eq!(state["images"][0]["status"], "skipped");
    assert_eq!(state["images"][0]["removal"]["status"], "pending");
}
