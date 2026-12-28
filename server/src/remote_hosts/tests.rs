// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::web::testing::{database, master_key};
use base64::{engine::general_purpose::STANDARD, Engine};

fn refusal<T>(outcome: Outcome<T>) -> String {
    match outcome {
        Err(Failure::Refused(message)) => message,
        Err(Failure::Internal(error)) => panic!("{error}"),
        Ok(_) => panic!("accepted"),
    }
}

fn host_key(byte: u8) -> String {
    let mut blob = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
    blob.extend([byte; 32]);
    format!("ssh-ed25519 {}", STANDARD.encode(blob))
}

fn wanted(name: &str) -> NewHost {
    NewHost {
        name: name.into(),
        address: "192.0.2.10".into(),
        port: 22,
        account: None,
        playbook: "site".into(),
        variables: None,
        group: None,
        identity: None,
    }
}

fn setup() -> Connection {
    master_key();
    let db = database();
    db.execute_batch("INSERT INTO settings(key,value) VALUES('ansible_enabled','on')").unwrap();
    db
}

fn added(db: &Connection) -> Host {
    add(db, &wanted("vps-1"), "local:admin").unwrap();
    find(db, "VPS-1").unwrap()
}

fn events(db: &Connection) -> Vec<String> {
    db.prepare("SELECT actor||' '||operation FROM access_events WHERE operation LIKE 'remote.%' ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn every_field_is_checked_before_anything_is_stored() {
    let db = setup();
    db.execute_batch(
        "INSERT INTO machines(mac,hostname) VALUES('02:00:00:00:00:01','Installed');
         INSERT INTO settings(key,value) VALUES('ansible_inventory_groups','[\"web\"]')",
    )
    .unwrap();
    let cases: &[fn(&mut NewHost)] = &[
        |host| host.name = "".into(),
        |host| host.name = "all".into(),
        |host| host.name = "web".into(),
        |host| host.name = "-x".into(),
        |host| host.name = "a,b".into(),
        |host| host.name = "café".into(),
        |host| host.name = "a\nb".into(),
        |host| host.name = "installed".into(),
        |host| host.address = "127.0.0.1".into(),
        |host| host.address = "::1".into(),
        |host| host.address = "::ffff:127.0.0.1".into(),
        |host| host.address = "0.0.0.0".into(),
        |host| host.address = "224.0.0.1".into(),
        |host| host.address = "fe80::1%eth0".into(),
        |host| host.address = "127.1".into(),
        |host| host.address = "localhost".into(),
        |host| host.address = "-oProxyCommand=id".into(),
        |host| host.address = "a b".into(),
        |host| host.address = "user@example.test".into(),
        |host| host.port = 0,
        |host| host.account = Some("root".into()),
        |host| host.account = Some("a;b".into()),
        |host| host.account = Some("".into()),
        |host| host.playbook = "../x".into(),
        |host| host.group = Some("all".into()),
        |host| host.group = Some("a:b".into()),
        |host| host.group = Some("VPS-1".into()),
        |host| host.variables = Some("[1]".into()),
        |host| host.variables = Some("{\"ansible_host\":\"192.0.2.66\"}".into()),
        |host| host.identity = Some(Identity::Fingerprint("SHA256:x".into())),
    ];
    for change in cases {
        let transaction = db.unchecked_transaction().unwrap();
        let mut host = wanted("vps-1");
        change(&mut host);
        refusal(add(&transaction, &host, "local:admin"));
    }
    assert!(list(&db).unwrap().is_empty());
    assert!(key::public(&db).unwrap().is_empty());
}

#[test]
fn addresses_are_stored_in_one_form() {
    for (given, kept) in [
        ("2001:DB8:0::1", "2001:db8::1"),
        ("::ffff:192.0.2.1", "192.0.2.1"),
        ("Vps.Example.TEST.", "vps.example.test"),
    ] {
        assert_eq!(normal_address(given).as_deref(), Some(kept));
    }
}

#[test]
fn the_key_is_created_once_and_never_listed() {
    let db = setup();
    let host = added(&db);
    let first = key::public(&db).unwrap();
    add(&db, &wanted("vps-2"), "local:admin").unwrap();
    assert_eq!(key::public(&db).unwrap(), first);
    let sealed = setting(&db, key::PRIVATE).unwrap();
    assert!(!sealed.contains("OPENSSH"));
    assert!(instance_secrets::open(&sealed).unwrap().starts_with(b"-----BEGIN OPENSSH PRIVATE KEY-----"));
    assert_eq!(host.account, "ansible");
    assert_eq!(host.describe()["state"], "unverified");
}

#[test]
fn a_declaration_uses_its_code_once_and_never_carries_it() {
    let db = setup();
    let host = added(&db);
    let code = issue_code(&db, &host, "local:admin").unwrap();
    let (key, other) = (host_key(1), host_key(2));
    let good = proof(&code, &key);
    assert!(!good.contains(&code));
    assert_eq!(declare(&db, host.id, &other, &good).unwrap(), Declared::Refused);
    assert_eq!(declare(&db, host.id + 1, &key, &good).unwrap(), Declared::Refused);
    assert_eq!(declare(&db, host.id, &key, &code).unwrap(), Declared::Refused);
    assert_eq!(declare(&db, host.id, &key, &good).unwrap(), Declared::Accepted);
    assert_eq!(declare(&db, host.id, &key, &good).unwrap(), Declared::Refused);
    let host = find(&db, "vps-1").unwrap();
    assert_eq!(host.identity_source.as_deref(), Some("declared"));
    assert_eq!(host.fingerprint, key::fingerprint(&key));
    assert!(host.busy(&db).unwrap(), "the verification is queued");
}

#[test]
fn an_expired_or_replaced_code_is_worthless() {
    let db = setup();
    let host = added(&db);
    let key = host_key(1);
    let first = issue_code(&db, &host, "local:admin").unwrap();
    let second = issue_code(&db, &host, "local:admin").unwrap();
    assert_eq!(declare(&db, host.id, &key, &proof(&first, &key)).unwrap(), Declared::Refused);
    db.execute("UPDATE remote_hosts SET code_expires_at=?1", [now()]).unwrap();
    assert_eq!(declare(&db, host.id, &key, &proof(&second, &key)).unwrap(), Declared::Refused);
}

#[test]
fn a_different_fingerprint_blocks_until_an_administrator_accepts_it() {
    let db = setup();
    let host = added(&db);
    let kept = key::fingerprint(&host_key(1)).unwrap();
    trust(&db, &host, &Identity::Fingerprint(kept.clone()), "local:admin").unwrap();
    let changed = host_key(2);
    let code = issue_code(&db, &host, "local:admin").unwrap();
    assert_eq!(declare(&db, host.id, &changed, &proof(&code, &changed)).unwrap(), Declared::Different);
    let blocked = find(&db, "vps-1").unwrap();
    assert_eq!((blocked.state.as_str(), blocked.fingerprint.as_ref()), ("blocked", Some(&kept)));
    refusal(verify(&db, &blocked, "local:admin"));
    refusal(provision(&db, &blocked, "local:admin"));

    // La bonne clé, déclarée de nouveau, ne lève pas le blocage.
    let code = issue_code(&db, &host, "local:admin").unwrap();
    assert_eq!(declare(&db, host.id, &host_key(1), &proof(&code, &host_key(1))).unwrap(), Declared::Different);
    assert_eq!(find(&db, "vps-1").unwrap().state, "blocked");

    let line = Identity::Line(format!("pxe-identity {} {changed}", host.id));
    trust(&db, &blocked, &line, "local:admin").unwrap();
    let trusted = find(&db, "vps-1").unwrap();
    assert_eq!((trusted.state.as_str(), trusted.presented.as_ref()), ("unverified", None));
    assert_eq!(trusted.fingerprint, key::fingerprint(&changed));
    verify(&db, &trusted, "local:admin").unwrap();
}

#[test]
fn a_line_from_another_server_is_refused() {
    let db = setup();
    let host = added(&db);
    for line in [
        format!("pxe-identity {} {}", host.id + 1, host_key(1)),
        format!("pxe-identity {}", host.id),
        host_key(1),
    ] {
        refusal(trust(&db, &host, &Identity::Line(line), "local:admin"));
    }
}

#[test]
fn first_contact_is_explicit_and_recorded_with_its_author() {
    let db = setup();
    let host = added(&db);
    assert!(refusal(verify(&db, &host, "local:admin")).contains("identité"));
    trust(&db, &host, &Identity::FirstContact, "local:admin").unwrap();
    let host = find(&db, "vps-1").unwrap();
    assert_eq!(host.identity_by.as_deref(), Some("local:admin"));
    verify(&db, &host, "local:admin").unwrap();
    assert_eq!(
        events(&db),
        ["local:admin remote.add", "local:admin remote.trust", "local:admin remote.verify"]
    );
}

#[test]
fn a_run_needs_a_verified_server_and_a_retry_is_a_new_job() {
    let db = setup();
    let host = added(&db);
    refusal(provision(&db, &host, "local:admin"));
    db.execute("UPDATE remote_hosts SET state='ready'", []).unwrap();
    let host = find(&db, "vps-1").unwrap();
    let first = provision(&db, &host, "local:admin").unwrap();
    refusal(provision(&db, &host, "local:admin"));
    refusal(remove(&db, &host, "local:admin"));
    refusal(trust(&db, &host, &Identity::FirstContact, "local:admin"));
    db.execute("UPDATE init_jobs SET status='failed' WHERE id=?1", [first]).unwrap();
    let second = provision(&db, &host, "local:admin").unwrap();
    assert_ne!(first, second);
    assert_eq!(history(&db, &host).unwrap().len(), 2);
    db.execute("UPDATE init_jobs SET status='success' WHERE id=?1", [second]).unwrap();
    db.execute("UPDATE settings SET value='off' WHERE key='ansible_enabled'", []).unwrap();
    refusal(provision(&db, &host, "local:admin"));
    remove(&db, &host, "local:admin").unwrap();
    add(&db, &wanted("vps-1"), "local:admin").unwrap();
    assert_ne!(find(&db, "vps-1").unwrap().id, host.id, "an id never names another server");
}

fn command(db: &mut Connection, words: &[&str]) -> Outcome<String> {
    let words: Vec<_> = words.iter().map(Into::into).collect();
    cli::execute(db, &words, "local:admin", "https://192.0.2.1")
}

#[test]
fn a_server_is_driven_from_the_command_line() {
    let mut db = setup();
    command(&mut db, &["add", "vps-1", "--address", "192.0.2.10", "--playbook", "site"]).unwrap();
    refusal(command(&mut db, &["trust", "vps-1"]));
    refusal(command(&mut db, &["run", "vps-1", "--force"]));
    refusal(command(&mut db, &["add", "vps-2", "--address", "192.0.2.11", "--playbook", "site",
        "--accept-first-contact", "--fingerprint", "SHA256:x"]));
    let script = command(&mut db, &["prepare", "vps-1", "--from", "192.0.2.1"]).unwrap();
    for expected in ["console='https://192.0.2.1'", "account='ansible'", "entry='from=\"192.0.2.1\" ssh-ed25519 "] {
        assert!(script.contains(expected), "{expected}");
    }
    assert!(!script.contains("@ACCOUNT@") && !script.contains("PRIVATE"));
    command(&mut db, &["trust", "vps-1", "--accept-first-contact"]).unwrap();
    let job = command(&mut db, &["verify", "vps-1"]).unwrap();
    assert!(job.contains("\"job\""));
    db.execute("UPDATE init_jobs SET status='failed',log='a' || char(27) || '[2Jb'", []).unwrap();
    assert_eq!(command(&mut db, &["log", "vps-1"]).unwrap(), "a[2Jb\n");
    let removed = command(&mut db, &["remove", "vps-1"]).unwrap();
    assert!(removed.contains("sudoers.d"));
    assert_eq!(command(&mut db, &["list"]).unwrap(), "[]\n");
}

#[test]
fn renewing_the_key_asks_to_prepare_every_server_again() {
    let mut db = setup();
    refusal(command(&mut db, &["renew-key"]));
    for (name, address) in [("vps-1", "192.0.2.10"), ("vps-2", "192.0.2.11")] {
        command(&mut db, &["add", name, "--address", address, "--playbook", "site"]).unwrap();
        command(&mut db, &["trust", name, "--fingerprint", &key::fingerprint(&host_key(1)).unwrap()]).unwrap();
    }
    db.execute("UPDATE remote_hosts SET state=CASE name WHEN 'vps-1' THEN 'ready' ELSE 'blocked' END", []).unwrap();
    let old = command(&mut db, &["public-key"]).unwrap();
    let sealed = setting(&db, key::PRIVATE).unwrap();

    command(&mut db, &["run", "vps-1"]).unwrap();
    assert!(refusal(command(&mut db, &["renew-key"])).contains("vps-1"));
    assert_eq!(command(&mut db, &["public-key"]).unwrap(), old);
    db.execute("UPDATE init_jobs SET status='success'", []).unwrap();

    let shown = command(&mut db, &["renew-key"]).unwrap();
    let second_key = command(&mut db, &["public-key"]).unwrap();
    assert_ne!(second_key, old);
    assert_ne!(setting(&db, key::PRIVATE).unwrap(), sealed);
    assert!(!shown.contains("PRIVATE"), "{shown}");
    assert!(shown.contains("remote prepare vps-1") && shown.contains("remote prepare vps-2"), "{shown}");
    refusal(command(&mut db, &["run", "vps-1"]));
    let (first, second) = (find(&db, "vps-1").unwrap(), find(&db, "vps-2").unwrap());
    assert_eq!((first.state.as_str(), second.state.as_str()), ("unverified", "blocked"));
    assert_eq!(first.fingerprint, key::fingerprint(&host_key(1)), "the server keeps its identity");
    command(&mut db, &["renew-key"]).unwrap();
    let third_key = command(&mut db, &["public-key"]).unwrap();
    let prepared = command(&mut db, &["prepare", "vps-1"]).unwrap();
    assert!(prepared.contains(&format!("entry='{}'", third_key.trim_end())), "{prepared}");
    let removed = command(&mut db, &["remove", "vps-1"]).unwrap();
    for issued in [&old, &second_key, &third_key] {
        let blob = issued.split(' ').nth(1).unwrap();
        assert!(prepared.contains(blob) && removed.contains(blob), "{issued}");
    }
    assert_eq!(events(&db).iter().filter(|event| *event == "local:admin remote.renew_key").count(), 2);
}

#[test]
fn the_shell_computes_the_same_proof() {
    let key = host_key(3);
    let script = "inner=$(printf '%s' \"$1:$2\" | shasum -a 256); printf '%s' \"$1:${inner%% *}\" | shasum -a 256";
    let output = std::process::Command::new("sh")
        .args(["-c", script, "sh", "c0de", &key])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap().split(' ').next(), Some(proof("c0de", &key).as_str()));
}

/// La commande collée, avec des doublures pour ce qui demande root ou un vrai serveur SSH.
#[test]
fn the_pasted_command_installs_the_key_and_declares_the_host_key() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let db = setup();
    let host = added(&db);
    let root = std::env::temp_dir().join(format!("pxe-prepare-{}", random_token().unwrap()));
    fs::create_dir_all(root.join("home/.ssh")).unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    let keys = root.join("home/.ssh/authorized_keys");
    fs::write(&keys, "ssh-ed25519 AAAAother someone\n").unwrap();
    fs::write(root.join("host.pub"), format!("{} root@vps\n", host_key(1))).unwrap();
    let path = root.display();
    for (name, body) in [
        ("id", "case \"$*\" in '-u') echo 0;; '-u ansible') echo 1001;; esac".to_owned()),
        ("su", format!("cd {path}/home; HOME={path}/home exec sh -c \"$4\"")),
        ("sudo", "echo 0".into()),
        ("visudo", format!("cp \"$2\" {path}/checked")),
        ("install", format!("cp \"$7\" {path}/sudoers; echo \"$8\" > {path}/sudoers_path")),
        ("sshd", format!("echo hostkey {path}/host")),
        ("sha256sum", "exec shasum -a 256".into()),
        ("restorecon", String::new()),
        ("getent", format!("echo ansible:x:1001:1001::{path}/home:/bin/sh")),
        ("curl", format!("for word; do case $word in @*) cp \"${{word#@}}\" {path}/body;; esac; done; printf 200")),
    ] {
        let file = root.join("bin").join(name);
        fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let run = |script: &str| {
        let output = Command::new("sh")
            .args(["-c", script])
            .env("PATH", format!("{path}/bin:/usr/bin:/bin"))
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{shown}{}", String::from_utf8_lossy(&output.stderr));
        shown
    };
    let prepare = || prepare::command(&db, &host, "https://192.0.2.1", None, "local:admin");
    run(&prepare().unwrap_or_else(|_| panic!("command")));
    let shown = run(&prepare().unwrap_or_else(|_| panic!("command")));
    assert!(shown.contains(&key::fingerprint(&host_key(1)).unwrap()), "{shown}");

    let public = key::public(&db).unwrap();
    assert_eq!(
        fs::read_to_string(&keys).unwrap(),
        format!("ssh-ed25519 AAAAother someone\n{public}\n"),
        "a second run replaces the key instead of adding it"
    );
    assert_eq!(fs::read_to_string(root.join("sudoers")).unwrap(), "ansible ALL=(ALL:ALL) NOPASSWD: ALL\n");
    assert_eq!(fs::read_to_string(root.join("sudoers_path")).unwrap(), "/etc/sudoers.d/pxe-tools-ansible\n");
    let body: Value = serde_json::from_slice(&fs::read(root.join("body")).unwrap()).unwrap();
    assert_eq!(body["key"], host_key(1));
    let declared = declare(&db, body["host"].as_i64().unwrap(), body["key"].as_str().unwrap(), body["proof"].as_str().unwrap());
    assert_eq!(declared.unwrap(), Declared::Accepted);

    // Sans la console, la ligne affichée suffit.
    fs::remove_file(root.join("bin/curl")).unwrap();
    fs::write(root.join("bin/curl"), "#!/bin/sh\nexit 7\n").unwrap();
    fs::set_permissions(root.join("bin/curl"), fs::Permissions::from_mode(0o700)).unwrap();
    db.execute("DELETE FROM init_jobs", []).unwrap();
    let shown = run(&prepare().unwrap_or_else(|_| panic!("command")));
    let line = shown.lines().find(|line| line.starts_with("pxe-identity ")).unwrap();
    trust(&db, &host, &Identity::Line(line.into()), "local:admin").unwrap();

    // Une clé remplacée laisse sa place à la nouvelle, sans toucher à celles des autres.
    renew_key(&db, "local:admin").unwrap_or_else(|_| panic!("renewal"));
    run(&prepare().unwrap_or_else(|_| panic!("command")));
    let renewed = key::public(&db).unwrap();
    assert_ne!(renewed, public);
    assert_eq!(fs::read_to_string(&keys).unwrap(), format!("ssh-ed25519 AAAAother someone\n{renewed}\n"));
    fs::remove_dir_all(&root).unwrap();
}
