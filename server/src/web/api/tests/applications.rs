// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{applications as engine, instance_secrets};

const WRITE: &[Permission] = &[Permission::ApplicationsWrite];
const READ: &[Permission] = &[Permission::ApplicationsRead];
const ACCESS: &[Permission] = &[Permission::ApplicationsAccess];

fn call(
    bench: &Bench,
    token: &str,
    method: Method,
    path: &str,
    key: Option<&str>,
    body: Value,
) -> (StatusCode, header::HeaderMap, Value) {
    let (route, [id, run]) = Route::find(&format!("{PREFIX}{path}"), &method).unwrap();
    let call = Call {
        route,
        id,
        run,
        page: 1,
        token: token.to_owned(),
        key: key.map(str::to_owned),
        body: Bytes::from(body.to_string()),
    };
    let db = bench.database.open();
    let reply = match authorize(&db, &call).unwrap() {
        Ok(bearer) => answer(&db, &bench.database.0, &bearer, &bench.site.catalog, &call).unwrap(),
        Err(reply) => reply,
    };
    let (parts, body) = reply.into_parts();
    let body = body.collect().now_or_never().unwrap().unwrap().to_bytes();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&body).unwrap(),
    )
}

fn install() -> Value {
    json!({
        "device_id": 7, "application": "nextcloud", "facade": {"mode": "behind"},
        "settings": {"hostname": "files.example.test", "admin_login": "gestion", "admin_name": "Compte exemple",
                     "admin_email": "gestion@example.test", "smtp_password": "valeur-fictive"}
    })
}

fn bench() -> Bench {
    crate::web::testing::master_key();
    let bench = Bench::new();
    bench.run(
        "INSERT INTO settings(key,value) VALUES ('ansible_enabled','on')
         ON CONFLICT(key) DO UPDATE SET value=excluded.value;
         INSERT INTO remote_hosts(id,name,address,account,playbook,state,fingerprint,created_by)
         VALUES(9,'debian','192.0.2.9','technique','base','ready','fixture','test');",
    );
    bench
}

#[test]
fn les_trois_droits_sont_independants_et_les_anciens_jetons_restent_limites() {
    let bench = bench();
    let old = bench.token(OWNER, &[FORMER, NEWER].concat());
    let read = bench.token(OWNER, READ);
    let write = bench.token(OWNER, WRITE);
    let access = bench.token(OWNER, ACCESS);
    for (method, path, scope, tokens) in [
        (
            Method::GET,
            "applications",
            "applications.read",
            [&write, &access],
        ),
        (
            Method::GET,
            "application-installs/1",
            "applications.read",
            [&write, &access],
        ),
        (
            Method::POST,
            "application-installs",
            "applications.write",
            [&read, &access],
        ),
        (
            Method::POST,
            "application-installs/1/update",
            "applications.write",
            [&read, &access],
        ),
        (
            Method::POST,
            "application-installs/1/backup",
            "applications.write",
            [&read, &access],
        ),
        (
            Method::POST,
            "application-installs/1/initial-access",
            "applications.access",
            [&read, &write],
        ),
        (
            Method::POST,
            "application-installs/1/reset-access",
            "applications.access",
            [&read, &write],
        ),
    ] {
        assert!(super::access::scopes().any(|(key, _, api)| key == scope && api));
        for token in [&old, tokens[0], tokens[1]] {
            let (status, _, reply) = call(&bench, token, method.clone(), path, None, json!({}));
            assert_eq!(status, 403, "{path}");
            assert_eq!(reply, json!({"error":"insufficient_scope","scope":scope}));
        }
    }
    for action in ["remove", "restore"] {
        assert!(matches!(
            Route::find(
                &format!("{PREFIX}application-installs/1/{action}"),
                &Method::POST
            ),
            Err(StatusCode::NOT_FOUND)
        ));
    }
}

#[test]
fn le_catalogue_vient_des_manifestes_et_le_suivi_ne_rend_aucun_reglage() {
    let bench = bench();
    let reader = bench.token(OWNER, READ);
    let writer = bench.token(OWNER, WRITE);
    let (status, _, listing) = call(
        &bench,
        &reader,
        Method::GET,
        "applications",
        None,
        Value::Null,
    );
    assert_eq!(status, 200);
    let manifests = engine::catalogue(
        &bench.database.open(),
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../modules/applications"
        )),
    )
    .unwrap();
    let items = listing["items"].as_array().unwrap();
    assert_eq!(items.len(), manifests.len());
    for (item, manifest) in items.iter().zip(manifests) {
        for field in ["id", "name", "description", "version", "recommended", "field_groups", "fields"] {
            assert_eq!(item[field], manifest[field]);
        }
    }
    let body = json!({"remote_host_id": 9, "application": "nextcloud", "facade": install()["facade"], "settings": install()["settings"]});
    let (status, _, added) = call(
        &bench,
        &writer,
        Method::POST,
        "application-installs",
        Some("distant"),
        body,
    );
    assert_eq!(status, 201, "{added}");
    let id = added["id"].as_i64().unwrap();
    bench.run("UPDATE application_installs SET status='failed',step='base',step_status='echec',reason='Échec de test.';");
    let (status, _, result) = call(
        &bench,
        &reader,
        Method::GET,
        &format!("application-installs/{id}"),
        None,
        Value::Null,
    );
    assert_eq!(status, 200);
    assert_eq!(result["remote_host_id"], 9);
    assert_eq!(result["reason"], "Échec de test.");
    assert_eq!(result["step"], "base");
    assert!(result.get("settings").is_none());
    assert!(!result.to_string().contains("valeur-fictive"));
    for (route, response) in [
        ("/applications", listing),
        ("/application-installs/{id}", result),
    ] {
        let doc = description();
        let schema = &doc["paths"][route]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"];
        assert_eq!(mismatch(&doc, schema, &response, route), None);
    }
}

#[test]
fn le_meme_compte_retrouve_l_installation_apres_interruption() {
    let bench = bench();
    let first = bench.token(OWNER, WRITE);
    let next = bench.token(OWNER, WRITE);
    let post = |token, key, body| {
        call(
            &bench,
            token,
            Method::POST,
            "application-installs",
            key,
            body,
        )
    };
    assert_eq!(post(&first, None, install()).0, 400);
    assert_eq!(
        post(&first, Some("commande"), install()).2["error"],
        "device_not_ready"
    );
    bench.run(
        "INSERT INTO actions(id,machine_id,type,status,token) VALUES(8,7,'install_only','success','fixture');
         INSERT INTO installations(machine_id,action_id,install_status,ansible_status)
         VALUES(7,8,'success','no_role');",
    );
    let (status, _, invalid) = post(
        &first,
        Some("commande"),
        with(install(), "settings", json!({"hostname":"example.test"})),
    );
    assert_eq!(status, 422, "{invalid}");
    let (status, _, added) = post(&first, Some("commande"), install());
    assert_eq!(status, 201, "{added}");
    assert_eq!(
        engine::claim(&mut bench.database.open()).unwrap(),
        added["id"].as_i64()
    );
    engine::interrupt(&bench.database.open()).unwrap();
    bench.run("UPDATE api_tokens SET revoked_at=unixepoch() WHERE id=1; UPDATE settings SET value='off' WHERE key='ansible_enabled';");
    let mut reordered = install();
    reordered.sort_all_objects();
    let (status, headers, again) = post(&next, Some("commande"), reordered);
    assert_eq!((status, again), (StatusCode::OK, added));
    assert_eq!(headers["idempotency-replayed"], "true");
    let mut changed = install();
    changed["settings"]["smtp_password"] = json!("autre-valeur-fictive");
    assert_eq!(
        post(&next, Some("commande"), changed).2["error"],
        "idempotency_key_reused"
    );
    assert_eq!(bench.count("SELECT COUNT(*) FROM application_installs WHERE machine_action_id=8 AND status='interrupted'"), 1);
    assert_eq!(bench.count("SELECT COUNT(*) FROM api_application_requests WHERE instr(fingerprint,'valeur-fictive')=0"), 1);
    assert_eq!(
        bench.count("SELECT COUNT(*) FROM access_events WHERE operation='api.application_install'"),
        1
    );
}

#[test]
fn les_operations_sont_suivies_et_les_deux_acces_sont_ouverts_une_fois() {
    let bench = bench();
    let writer = bench.token(OWNER, WRITE);
    let reader = bench.token(OWNER, READ);
    let secret = bench.token(OWNER, ACCESS);
    let other = bench.token(8, ACCESS);
    bench.run(
        "INSERT INTO application_installs(remote_host_id,remote_fingerprint,application,version,address,status,settings_json,facade_json)
         VALUES(9,'fixture','nextcloud','33.0.12','https://files.example.test','success','{}','{}');",
    );
    let post = |token, action, key, body| {
        call(
            &bench,
            token,
            Method::POST,
            &format!("application-installs/1/{action}"),
            key,
            body,
        )
    };
    let db = bench.database.open();
    let private = |password, request: Option<i64>| {
        let cipher = instance_secrets::seal(
            &serde_json::to_vec(&json!({"login":"gestion","password":password})).unwrap(),
        )
        .unwrap();
        db.execute(
            "UPDATE application_installs SET status='success',access_cipher=?1,access_expires_at=unixepoch()+60,access_request_id=?2",
            params![cipher, request],
        ).unwrap();
    };

    private("acces-fictif-initial", None);
    assert_eq!(
        post(
            &writer,
            "update",
            Some("mise-a-jour"),
            json!({"version":"0.0.0"})
        )
        .0,
        422
    );
    assert_eq!(
        post(&writer, "update", Some("mise-a-jour"), json!({})).0,
        202
    );
    assert_eq!(
        post(&writer, "backup", Some("sauvegarde"), json!({})).2["error"],
        "application_not_ready"
    );
    let (status, headers, first) = post(&secret, "initial-access", None, json!({}));
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(
        first,
        json!({"login":"gestion","password":"acces-fictif-initial"})
    );
    assert_eq!(
        post(&secret, "initial-access", None, json!({})).2["error"],
        "access_unavailable"
    );

    bench.run("UPDATE application_installs SET status='success',version=update_version;");
    assert_eq!(
        post(
            &writer,
            "backup",
            Some("sauvegarde"),
            json!({"backup":"/etc/test"})
        )
        .0,
        422
    );
    assert_eq!(
        post(&writer, "backup", Some("sauvegarde"), json!({})).0,
        202
    );
    assert_eq!(
        post(&writer, "backup", Some("sauvegarde"), json!({})).0,
        200
    );
    assert_eq!(
        post(&secret, "reset-access", Some("sauvegarde"), json!({})).2["error"],
        "idempotency_key_reused"
    );
    bench.run("UPDATE application_installs SET status='success';");

    assert_eq!(
        post(&secret, "reset-access", Some("reinitialisation"), json!({})).0,
        202
    );
    assert_eq!(
        post(&secret, "reset-access", Some("reinitialisation"), json!({})).0,
        202
    );
    assert_eq!(
        post(&other, "reset-access", Some("reinitialisation"), json!({})).0,
        409
    );
    let request = bench.count("SELECT operation_id FROM application_installs");
    private("acces-fictif-renouvele", Some(request));
    assert_eq!(
        post(&secret, "initial-access", None, json!({})).2["error"],
        "access_unavailable"
    );
    let (_, _, details) = call(
        &bench,
        &reader,
        Method::GET,
        "application-installs/1",
        None,
        Value::Null,
    );
    assert_eq!(details["initial_access_available"], false);
    assert!(!details.to_string().contains("acces-fictif"));
    let (status, headers, reset) =
        post(&secret, "reset-access", Some("reinitialisation"), json!({}));
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(
        reset,
        json!({"login":"gestion","password":"acces-fictif-renouvele"})
    );
    assert_eq!(
        post(&secret, "reset-access", Some("reinitialisation"), json!({})).2["error"],
        "access_unavailable"
    );

    assert_eq!(bench.count("SELECT COUNT(*) FROM access_events WHERE actor='exploitation' AND target LIKE '%jeton n° %« automate »'"), 5);
    assert_eq!(
        bench.count("SELECT COUNT(*) FROM access_events WHERE target LIKE '%acces-fictif%'"),
        0
    );
    assert_eq!(
        bench.count("SELECT COUNT(*) FROM application_installs WHERE access_cipher IS NULL"),
        1
    );
}
