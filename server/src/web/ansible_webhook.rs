// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    ansible_settings::workdir,
    bytes,
    device_ansible::{redeploy_eligibility, RedeployEligibility},
    plain, ErrorBox, Reply,
};
use crate::{configured_database, connect, instance_secrets, pxe, setting};
use hyper::{Response, StatusCode};
use ring::hmac;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) const ROUTE: &str = "/api/ansible-repo/webhook";
pub(super) const BODY_LIMIT: usize = 5 * 1024 * 1024;

pub(super) fn receive(
    config: &Path,
    signature: &str,
    event: &str,
    body: &[u8],
) -> Result<Reply, ErrorBox> {
    let Some(path) = configured_database(config) else {
        return Ok(plain(StatusCode::SERVICE_UNAVAILABLE, "webhook disabled\n"));
    };
    let db = connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !enabled(&db)? {
        return Ok(plain(StatusCode::SERVICE_UNAVAILABLE, "webhook disabled\n"));
    }
    if body.is_empty() {
        return Ok(plain(StatusCode::BAD_REQUEST, "empty body\n"));
    }
    let Some(signature) = signature.strip_prefix("sha256=") else {
        return Ok(plain(
            StatusCode::UNAUTHORIZED,
            "missing signature header\n",
        ));
    };
    let encrypted = setting(&db, "ansible_repo_webhook_secret")?;
    if encrypted.is_empty() {
        return Ok(plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "webhook secret not configured\n",
        ));
    }
    let Ok(secret) = instance_secrets::open(&encrypted) else {
        return Ok(plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "webhook secret unreadable\n",
        ));
    };
    if secret.is_empty() {
        return Ok(plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "webhook secret empty after decrypt\n",
        ));
    }
    if !signature_bytes(signature).is_some_and(|tag| {
        hmac::verify(&hmac::Key::new(hmac::HMAC_SHA256, &secret), body, &tag).is_ok()
    }) {
        return Ok(plain(StatusCode::UNAUTHORIZED, "invalid signature\n"));
    }
    match event {
        "ping" => return json_reply(StatusCode::OK, json!({"pong":true})),
        "push" => {}
        _ => return json_reply(StatusCode::OK, json!({"ignored":true,"event":event})),
    }
    let Some(payload) = serde_json::from_slice::<Value>(body)
        .ok()
        .filter(pxe::is_php_array)
    else {
        return Ok(plain(StatusCode::BAD_REQUEST, "invalid json\n"));
    };
    let reference = payload["ref"].as_str();
    let deleted = payload.get("deleted").map_or(Some(false), Value::as_bool);
    let tracks_branch = |db: &Connection| -> rusqlite::Result<bool> {
        Ok(matches_branch(
            &setting(db, "ansible_repo_branch")?,
            reference,
            deleted,
        ))
    };
    if !tracks_branch(&db)? {
        return json_reply(StatusCode::OK, json!({"ignored":true,"ref":reference}));
    }
    let changed: BTreeSet<_> = pxe::array_values(&payload["commits"])
        .flat_map(|commit| {
            ["added", "modified", "removed"]
                .into_iter()
                .flat_map(move |kind| pxe::array_values(&commit[kind]))
        })
        .filter_map(Value::as_str)
        .filter(|name| !name.is_empty())
        .collect();
    let directory = workdir(&setting(&db, "ansible_playbooks_dir")?);
    let Scope {
        everyone,
        hosts: mut impacted,
        unresolved,
    } = scope(&directory, &changed);
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !enabled(&tx)?
        || !tracks_branch(&tx)?
        || setting(&tx, "ansible_repo_webhook_secret")? != encrypted
        || workdir(&setting(&tx, "ansible_playbooks_dir")?) != directory
    {
        return Ok(plain(
            StatusCode::CONFLICT,
            "webhook configuration changed\n",
        ));
    }
    let sha = payload["head_commit"]["id"]
        .as_str()
        .and_then(|hash| hash.get(..7))
        .filter(|hash| hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or("?");
    let mut origin = format!("commit {sha}");
    if let Some(first) = unresolved.first() {
        eprintln!(
            "[webhook] Commit {sha} : portée indéterminée pour {} fichier(s), dont {first:?}. \
             Inventaire ou playbook illisible par le service web ; \
             tous les appareils en redéploiement automatique sont concernés.",
            unresolved.len()
        );
        origin.push_str(
            " (portée indéterminée, étendue à tous les appareils en redéploiement automatique)",
        );
    }
    let mut triggered = Vec::new();
    let mut skipped = Vec::new();
    if everyone || !impacted.is_empty() {
        let mut machines = tx.prepare(
            "SELECT id,hostname,status,rescue_mode=1,install_config_json
             FROM machines WHERE auto_deploy=1 AND hostname IS NOT NULL ORDER BY id",
        )?;
        let mut rows = machines.query([])?;
        while let Some(row) = rows.next()? {
            let hostname: String = row.get(1)?;
            if everyone && !hostname.trim().is_empty() {
                impacted.insert(hostname.clone());
            } else if !impacted.contains(hostname.as_str()) {
                continue;
            }
            let id: i64 = row.get(0)?;
            let status: String = row.get(2)?;
            let rescue: bool = row.get(3)?;
            let snapshot: Value = row
                .get::<_, Option<String>>(4)?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            let reason = enqueue(&tx, id, &status, rescue, &snapshot, &origin)?;
            match reason {
                None => triggered.push(hostname),
                Some(reason) => {
                    pxe::log_event(&tx, id, "warning",
                        &format!("Webhook GitHub : redéploiement non déclenché ({reason}) — {origin}"),
                        None, None)?;
                    skipped.push(json!({"hostname":hostname,"reason":reason}));
                }
            }
        }
    }
    tx.commit()?;
    let mut report = json!({
        "commit":sha, "files":changed.len(), "impacted":impacted.len(),
        "triggered":triggered, "skipped":skipped,
    });
    if !unresolved.is_empty() {
        report["unresolved"] = json!(unresolved);
    }
    json_reply(StatusCode::ACCEPTED, report)
}

fn enabled(db: &Connection) -> rusqlite::Result<bool> {
    Ok(setting(db, "ansible_repo_webhook_enabled")? == "on"
        && setting(db, "ansible_enabled")? == "on")
}

fn enqueue(
    db: &Connection,
    id: i64,
    status: &str,
    rescue: bool,
    snapshot: &Value,
    origin: &str,
) -> rusqlite::Result<Option<&'static str>> {
    match redeploy_eligibility(db, id, status, rescue, snapshot)? {
        RedeployEligibility::Ready => {}
        RedeployEligibility::MissingRole => return Ok(Some("ansible_role_missing")),
        RedeployEligibility::Pending(_) => return Ok(Some("already_pending")),
        RedeployEligibility::Busy => return Ok(Some("machine_busy")),
    }
    let name = format!("machine:ansible_redeploy:{id}");
    let message = format!("Webhook GitHub : {origin}");
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
        params![name, message],
    )?;
    pxe::log_event(
        db,
        id,
        "action",
        &format!("Redéploiement Ansible planifié : {message}"),
        None,
        None,
    )?;
    Ok(None)
}

fn signature_bytes(signature: &str) -> Option<[u8; 32]> {
    if signature.len() != 64
        || !signature
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    let mut decoded = [0_u8; 32];
    for (i, byte) in decoded.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&signature[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(decoded)
}

#[derive(Default)]
struct Scope<'a> {
    /// The change concerns every device that opted into automatic redeployment.
    everyone: bool,
    hosts: BTreeSet<String>,
    /// Changes widened to everyone because the clone could not tell which hosts they concern.
    unresolved: Vec<&'a str>,
}

// The native package keeps the clone private to the Ansible account. A global change therefore
// relies on the devices known to the database, and an unreadable file widens the scope instead of
// emptying it. The worker still checks the approval of the sources for each device.
fn scope<'a>(root: &Path, changed: &BTreeSet<&'a str>) -> Scope<'a> {
    let root = fs::canonicalize(root).ok();
    let read = |name: &str, limit| root.as_ref().and_then(|root| read_local(root, name, limit));
    let inventory = read("inventory.ini", 1024 * 1024);
    let groups = inventory.as_deref().map(inventory_groups);
    let mut scope = Scope::default();
    for path in changed
        .iter()
        .map(|path| path.trim_start_matches('/'))
        .filter(|path| !path.is_empty())
    {
        if let Some(host) = scoped_name(path, "host_vars/") {
            scope.hosts.insert(host.to_owned());
            continue;
        }
        let is_playbook = path
            .strip_prefix("playbooks/")
            .is_some_and(|name| !name.contains('/') && yaml_stem(name).is_some());
        let source = if is_playbook { read(path, 4096) } else { None };
        let group = scoped_name(path, "group_vars/")
            .or_else(|| source.as_deref().and_then(playbook_group))
            .filter(|group| *group != "all");
        match (group, &groups) {
            (Some(group), Some(groups)) => scope.hosts.extend(
                groups
                    .get(group)
                    .into_iter()
                    .flatten()
                    .map(|name| (*name).to_owned()),
            ),
            (group, _) => {
                scope.everyone = true;
                if group.is_some() || (is_playbook && source.is_none()) {
                    scope.unresolved.push(path);
                }
            }
        }
    }
    scope
}

fn inventory_groups(inventory: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut groups = BTreeMap::<&str, Vec<&str>>::new();
    let mut group = None;
    for line in inventory.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|name| name.strip_suffix(']'))
        {
            group = (!name.is_empty() && !name.contains([':', ']'])).then_some(name);
        } else if let Some((group, name)) = group.zip(line.split_whitespace().next()) {
            groups.entry(group).or_default().push(name);
        }
    }
    groups
}

fn yaml_stem(name: &str) -> Option<&str> {
    name.strip_suffix(".yml")
        .or_else(|| name.strip_suffix(".yaml"))
        .filter(|stem| !stem.is_empty())
}

fn scoped_name<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let relative = path.strip_prefix(prefix)?;
    relative
        .split_once('/')
        .map(|(name, _)| name)
        .or_else(|| yaml_stem(relative))
        .filter(|name| !name.is_empty())
}

fn playbook_group(source: &str) -> Option<&str> {
    source.lines().find_map(|line| {
        let raw = line
            .trim_start()
            .strip_prefix('-')?
            .trim_start()
            .strip_prefix("hosts:")?
            .trim_start();
        let end = raw
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .unwrap_or(raw.len());
        (end > 0).then(|| &raw[..end])
    })
}

fn read_local(root: &Path, relative: &str, limit: u64) -> Option<String> {
    let path = fs::canonicalize(root.join(relative)).ok()?;
    if !path.starts_with(root) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut content = String::new();
    file.take(limit).read_to_string(&mut content).ok()?;
    Some(content)
}

fn json_reply(code: StatusCode, payload: Value) -> Result<Reply, ErrorBox> {
    Ok(Response::builder()
        .status(code)
        .header("Content-Type", "application/json")
        .header("Cache-Control", "no-store")
        .body(bytes(payload.to_string()))?)
}

fn matches_branch(configured: &str, reference: Option<&str>, deleted: Option<bool>) -> bool {
    let branch = configured.trim();
    let branch = if branch.is_empty() { "main" } else { branch };
    deleted == Some(false)
        && super::ansible_settings::valid_branch(branch)
        && reference.and_then(|r| r.strip_prefix("refs/heads/")) == Some(branch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        random_hex,
        web::testing::{html, master_key, DatabaseFile},
    };
    use std::{os::unix::fs::PermissionsExt, path::PathBuf};

    const CONFIGURED: &str = "release/next";

    struct Fixture {
        database: DatabaseFile,
        root: PathBuf,
        secret: String,
    }

    impl Fixture {
        fn new(branch: &str) -> Self {
            master_key();
            let root = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("pxe-tools-webhook-{}", random_hex::<16>().unwrap()));
            fs::create_dir_all(root.join("playbooks")).unwrap();
            fs::write(root.join("inventory.ini"), "[fixture]\nwebhook-ready\n").unwrap();
            fs::write(root.join("playbooks/check.yml"), "- hosts: fixture\n").unwrap();
            let secret = random_hex::<32>().unwrap();
            let database = DatabaseFile::new(
                "INSERT INTO machines(mac,hostname,status,auto_deploy,install_config_json)
                 VALUES('02:00:00:00:09:80','webhook-ready','installed',1,'{\"ansible_role\":\"check\"}');",
            );
            database
                .open()
                .execute(
                    "INSERT INTO settings(key,value) VALUES
                     ('ansible_enabled','on'),('ansible_repo_webhook_enabled','on'),
                     ('ansible_repo_webhook_secret',?1),('ansible_playbooks_dir',?2),
                     ('ansible_repo_branch',?3)",
                    params![
                        instance_secrets::seal(secret.as_bytes()).unwrap(),
                        root.to_str().unwrap(),
                        branch,
                    ],
                )
                .unwrap();
            fs::write(
                root.join("database.json"),
                json!({"driver":"sqlite","path":database.0}).to_string(),
            )
            .unwrap();
            Self {
                database,
                root,
                secret,
            }
        }

        fn deliver_signed_with(&self, secret: &str, payload: &Value) -> (StatusCode, Value) {
            let body = payload.to_string();
            let tag = hmac::sign(
                &hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
                body.as_bytes(),
            );
            let signature: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
            let reply = receive(
                &self.root.join("database.json"),
                &format!("sha256={signature}"),
                "push",
                body.as_bytes(),
            )
            .unwrap();
            let status = reply.status();
            let text = html(reply);
            (
                status,
                serde_json::from_str(&text).unwrap_or(Value::String(text)),
            )
        }

        fn deliver(&self, payload: &Value) -> (StatusCode, Value) {
            self.deliver_signed_with(&self.secret, payload)
        }

        fn queued(&self) -> i64 {
            self.database
                .open()
                .query_row(
                    "SELECT COUNT(*) FROM init_jobs WHERE job_type LIKE 'machine:ansible_redeploy:%'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        }

        fn assert_ignored(&self, payload: &Value) {
            let (status, body) = self.deliver(payload);
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["ignored"], true, "{body}");
            assert_eq!(self.queued(), 0);
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    // The commits always touch a playbook, so only the ref or the deleted flag can explain why
    // no job is queued.
    fn push(reference: &str) -> Value {
        json!({
            "ref": reference,
            "commits": [{"modified": ["playbooks/check.yml"]}],
            "head_commit": {"id": "ab01234aaaaa"},
        })
    }

    #[test]
    fn a_push_to_the_configured_branch_queues_the_redeploy() {
        let fixture = Fixture::new(CONFIGURED);
        let (status, body) = fixture.deliver(&push("refs/heads/release/next"));
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["triggered"], json!(["webhook-ready"]));
        assert_eq!(fixture.queued(), 1);
    }

    fn push_files(files: &[&str]) -> Value {
        let mut payload = push("refs/heads/main");
        payload["commits"] = json!([{"modified": files}]);
        payload
    }

    // The native package keeps the clone in a private tree that the web account cannot read.
    fn deny_reading(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    }

    fn with_peers() -> Fixture {
        let fixture = Fixture::new("");
        fixture
            .database
            .open()
            .execute_batch(
                "INSERT INTO machines(mac,hostname,status,auto_deploy,install_config_json) VALUES
                 ('02:00:00:00:09:81','webhook-peer','installed',1,'{\"ansible_role\":\"check\"}'),
                 ('02:00:00:00:09:82','webhook-optout','installed',0,'{\"ansible_role\":\"check\"}'),
                 ('02:00:00:00:09:83','','installed',1,'{\"ansible_role\":\"check\"}');",
            )
            .unwrap();
        fixture
    }

    #[test]
    fn a_mixed_push_reaches_every_device_when_the_clone_is_private() {
        let fixture = with_peers();
        fs::write(fixture.root.join("playbooks/check.yml"), "- hosts: all\n").unwrap();
        deny_reading(&fixture.root.join("inventory.ini"));
        deny_reading(&fixture.root.join("playbooks/check.yml"));
        let (status, body) = fixture.deliver(&push_files(&[
            "host_vars/webhook-ready.yml",
            "playbooks/check.yml",
        ]));
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["impacted"], 2, "{body}");
        assert_eq!(body["triggered"], json!(["webhook-ready", "webhook-peer"]));
        assert_eq!(fixture.queued(), 2);
    }

    #[test]
    fn a_global_change_does_not_depend_on_the_inventory() {
        let fixture = with_peers();
        let (_, body) = fixture.deliver(&push_files(&["inventory.ini"]));
        assert_eq!(body["triggered"], json!(["webhook-ready", "webhook-peer"]));
        assert_eq!(body.get("unresolved"), None, "{body}");
    }

    #[test]
    fn a_host_change_stays_scoped_when_the_clone_is_private() {
        let fixture = with_peers();
        deny_reading(&fixture.root.join("inventory.ini"));
        let (_, body) = fixture.deliver(&push_files(&["host_vars/webhook-peer.yml"]));
        assert_eq!(body["triggered"], json!(["webhook-peer"]));
        assert_eq!(body.get("unresolved"), None, "{body}");
    }

    #[test]
    fn a_group_change_stays_scoped_when_the_inventory_is_readable() {
        let fixture = with_peers();
        for file in ["group_vars/fixture.yml", "playbooks/check.yml"] {
            let (_, body) = fixture.deliver(&push_files(&[file]));
            assert_eq!(body["impacted"], 1, "{file}: {body}");
            assert_eq!(body.get("unresolved"), None, "{file}: {body}");
        }
        assert_eq!(fixture.queued(), 1);
    }

    #[test]
    fn an_unreadable_inventory_widens_a_group_change_and_leaves_a_trace() {
        for file in ["group_vars/fixture.yml", "playbooks/check.yml"] {
            let fixture = with_peers();
            fs::remove_file(fixture.root.join("inventory.ini")).unwrap();
            let (status, body) = fixture.deliver(&push_files(&[file]));
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            assert_eq!(body["triggered"], json!(["webhook-ready", "webhook-peer"]));
            assert_eq!(body["unresolved"], json!([file]));
            let db = fixture.database.open();
            for traced in [
                "SELECT COUNT(*) FROM init_jobs WHERE message LIKE '%portée indéterminée%'",
                "SELECT COUNT(*) FROM machine_events WHERE message LIKE '%portée indéterminée%'",
            ] {
                let count: i64 = db.query_row(traced, [], |row| row.get(0)).unwrap();
                assert_eq!(count, 2, "{traced}");
            }
        }
    }

    #[test]
    fn a_push_to_another_branch_is_acknowledged_without_a_job() {
        let fixture = Fixture::new(CONFIGURED);
        fixture.assert_ignored(&push("refs/heads/main"));
        fixture.assert_ignored(&push("refs/heads/release/next-hotfix"));
    }

    #[test]
    fn a_tag_push_is_acknowledged_without_a_job() {
        let fixture = Fixture::new(CONFIGURED);
        fixture.assert_ignored(&push("refs/tags/release/next"));
    }

    #[test]
    fn a_branch_deletion_is_acknowledged_without_a_job() {
        let fixture = Fixture::new(CONFIGURED);
        let mut deletion = push("refs/heads/release/next");
        deletion["deleted"] = json!(true);
        fixture.assert_ignored(&deletion);
    }

    #[test]
    fn an_unset_branch_follows_main() {
        let fixture = Fixture::new("");
        fixture.assert_ignored(&push("refs/heads/release/next"));
        let (status, body) = fixture.deliver(&push("refs/heads/main"));
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(fixture.queued(), 1);
    }

    #[test]
    fn an_invalid_signature_is_still_refused() {
        let fixture = Fixture::new(CONFIGURED);
        let other = random_hex::<32>().unwrap();
        let (status, _) = fixture.deliver_signed_with(&other, &push("refs/heads/release/next"));
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(fixture.queued(), 0);
    }

    #[test]
    fn branch_scope_edge_cases() {
        for (branch, reference, deleted, expected) in [
            (" ", Some("refs/heads/main"), Some(false), true),
            ("main", Some("refs/heads/main"), None, false),
            ("main", None, Some(false), false),
            (
                "main.lock",
                Some("refs/heads/main.lock"),
                Some(false),
                false,
            ),
        ] {
            assert_eq!(
                matches_branch(branch, reference, deleted),
                expected,
                "{branch:?} {reference:?} {deleted:?}"
            );
        }
    }
}
