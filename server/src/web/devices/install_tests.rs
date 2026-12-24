// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use crate::web::testing::{database, debian_media, html, DatabaseFile, INSTALLABLE};
use sha_crypt::{PasswordVerifier, ShaCrypt};

const GUIDED_FORM: &str =
    "hostname=srv-demo&disk=%2Fdev%2Fsda%3ADEMO-01&image=1&preset=1&confirm=yes";

// The device's next instruction and whether the worker was asked to reboot or wake it.
fn instruction(file: &DatabaseFile) -> (Option<String>, bool) {
    file.open()
        .query_row(
            "SELECT next_action,EXISTS(SELECT 1 FROM init_jobs j JOIN actions a
                 ON j.job_type='action:reboot:'||a.id WHERE a.machine_id=7)
             FROM machines WHERE id=7",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn a_scheduled_installation_starts_now_only_when_asked() {
    debian_media();
    for (choice, expected) in [("&start_now=yes", (Some("reboot".to_owned()), true)), ("", (None, false))] {
        let file = DatabaseFile::new(INSTALLABLE);

        let reply = schedule(&file.0, 7, format!("{GUIDED_FORM}{choice}").as_bytes(), "operator", false).unwrap();

        assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{}", html(reply));
        assert_eq!(instruction(&file), expected, "{choice}");
    }
}

#[test]
fn the_start_request_is_gone_once_the_system_is_being_installed() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);
    schedule(&file.0, 7, format!("{GUIDED_FORM}&start_now=yes").as_bytes(), "operator", false).unwrap();
    let mut db = file.open();

    // A device woken or rebooted by the worker never polls discovery to take the instruction.
    let (status, reply) = crate::install::start(&mut db, true, "02:00:00:00:00:07").unwrap();

    assert_eq!(status, 200, "{reply}");
    assert_eq!(instruction(&file).0, None);

    // Windows only reports the end of its installation; another instruction is left alone.
    for (instructed, expected) in [("reboot", None), ("poweroff", Some("poweroff".to_owned()))] {
        db.execute("UPDATE machines SET next_action=?1 WHERE id=7", [instructed]).unwrap();

        crate::pxe::set_machine_status(&db, 7, "configured", "installed").unwrap();

        assert_eq!(instruction(&file).0, expected, "{instructed}");
    }
}

#[test]
fn a_batch_starts_now_only_when_asked() {
    debian_media();
    // With a disk to wipe first, the plan is recorded as a reinstallation.
    let wiped = "UPDATE presets SET pre_wipe_mode='partial' WHERE id=1;";
    for (seed, erase) in [("", ""), (wiped, "&erase=EFFACER")] {
        for (choice, expected) in [("&wake_now=1", (Some("reboot".to_owned()), true)), ("", (None, false))] {
            let file = DatabaseFile::new(&format!("{INSTALLABLE}{seed}"));
            let db = file.open();
            let send = |route: bulk::Route, form: &str| {
                html(route.serve(&db, &file.0, Some(form.as_bytes()), "operator", 1, "").unwrap())
            };
            let selection = format!("preset_id=1&machine_ids[]=7{choice}");
            let report: Value = serde_json::from_str(&send(bulk::Route::Preview, &selection)).unwrap();
            let fingerprint = report["targets"][0]["fingerprint"].as_str().expect("ready device");

            let confirmed = format!("{selection}&fingerprints[7]={fingerprint}{erase}");
            send(bulk::Route::Install, &confirmed);

            assert_eq!(instruction(&file), expected, "{seed} {choice}");
        }
    }
}

#[test]
fn starting_now_during_a_diagnostic_reboots_once_the_test_succeeds() {
    debian_media();
    for (choice, deferred, post_action) in [("&start_now=yes", false, "poweroff"), ("", true, "wait")] {
        let file = DatabaseFile::new(&format!(
            "{INSTALLABLE}
             UPDATE machines SET status='testing';
             INSERT INTO actions(id,machine_id,type,status,token) VALUES(4,7,'disktest','running','jeton');
             INSERT INTO disk_tests(id,machine_id,action_id,job_status,in_session,post_action,jobs_json)
               VALUES(5,7,4,'running',1,'poweroff',
                      '[{{\"disk\":\"/dev/sda\",\"mode\":\"smart_short\",\"identity\":{{\"kind\":\"serial\",\"value\":\"DEMO-01\"}}}}]');"
        ));
        let form = format!("{GUIDED_FORM}&after_diagnostic=yes{choice}");

        let reply = schedule(&file.0, 7, form.as_bytes(), "operator", false).unwrap();

        assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{}", html(reply));
        // The test is still running: its success is what triggers the reboot.
        assert_eq!(instruction(&file), (None, false), "{choice}");
        let db = file.open();
        let config: String = db
            .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&config).unwrap()["wake_now"], deferred, "{choice}");
        let after: String = db
            .query_row("SELECT post_action FROM disk_tests WHERE id=5", [], |row| row.get(0))
            .unwrap();
        assert_eq!(after, post_action, "{choice}");
    }
}

#[test]
fn starting_now_is_checked_by_default_and_a_refusal_keeps_the_choice() {
    assert!(install_page("srv-demo")
        .contains(r#"<input type="checkbox" name="start_now" value="yes" checked>"#));

    debian_media();
    for (choice, checked) in [("", false), ("&start_now=yes", true)] {
        let file = DatabaseFile::new(INSTALLABLE);
        let form = format!("{GUIDED_FORM}{choice}").replace("&confirm=yes", "");

        let page = html(schedule(&file.0, 7, form.as_bytes(), "operator", false).unwrap());

        assert_eq!(
            page.contains(r#"<input type="checkbox" name="start_now" value="yes" checked>"#),
            checked,
            "{choice}"
        );
    }
}

#[test]
fn each_model_offers_its_own_hostname() {
    debian_media();
    let file = DatabaseFile::new(&format!(
        "{INSTALLABLE}
         INSERT INTO presets(id,name,distro,codename,network_mode,partition_mode,root_login_mode,admin_user_login,admin_user_pwhash)
           VALUES(2,'Sans nom','debian','trixie','dhcp','default','disabled','technique','$6$demo');"
    ));
    let db = file.open();
    let device = Device::get(&db, 7).unwrap().unwrap();

    let page = html(install_form(&db, 7, &device, false).unwrap());

    let option = |name: &str| {
        page.split("<option")
            .find(|tag| tag.contains(&format!(">{name}</option>")))
            .unwrap()
    };
    assert!(option("Debian 13").contains(r#"data-hostname="srv-web""#));
    assert!(!option("Sans nom").contains("data-hostname"));
}

// A model that opens root: the password is typed for this installation, never taken from the device.
const ROOT_MODEL: &str = "UPDATE presets SET root_login_mode='enabled' WHERE id=1;
    UPDATE machines SET root_password_hash='$6$heritee$empreinteheritee' WHERE id=7;";
const ROOT_PASSWORD: &str = "phrase-root-de-demo";

fn planned_root_hash(file: &DatabaseFile) -> Option<String> {
    let config: Option<String> = file
        .open()
        .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap();
    let config: Value = serde_json::from_str(&config?).unwrap();
    config["root_password_hash"].as_str().map(str::to_owned)
}

#[test]
fn the_typed_root_password_is_stored_hashed_only() {
    debian_media();
    let file = DatabaseFile::new(&format!("{INSTALLABLE}{ROOT_MODEL}"));
    let form = format!("{GUIDED_FORM}&root_password={ROOT_PASSWORD}&root_password_confirm={ROOT_PASSWORD}");

    let reply = schedule(&file.0, 7, form.as_bytes(), "operator", false).unwrap();

    assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{}", html(reply));
    let hash = planned_root_hash(&file).expect("root hash in the plan");
    ShaCrypt::SHA512.verify_password(ROOT_PASSWORD.as_bytes(), hash.as_str()).unwrap();
    let config: String = file
        .open()
        .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap();
    assert!(!config.contains(ROOT_PASSWORD));
}

#[test]
fn a_model_that_opens_root_requires_a_confirmed_password_and_never_echoes_it() {
    debian_media();
    for (fields, field) in [
        ("", "root_password"),
        ("&root_password=trop-court&root_password_confirm=trop-court", "root_password"),
        ("&root_password=phrase-root-de-demo&root_password_confirm=phrase-root-differente", "root_password_confirm"),
    ] {
        let file = DatabaseFile::new(&format!("{INSTALLABLE}{ROOT_MODEL}"));

        let reply = schedule(&file.0, 7, format!("{GUIDED_FORM}{fields}").as_bytes(), "operator", false).unwrap();

        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY, "{fields}");
        let page = html(reply);
        let input = page
            .split("<input")
            .find(|tag| tag.contains(&format!(r#"name="{field}""#)))
            .expect("password field");
        assert!(input.contains(r#"aria-invalid="true""#), "{fields}: {input}");
        assert!(!page.contains("phrase-root") && !page.contains("trop-court"), "{fields}");
        assert_eq!(planned_root_hash(&file), None, "{fields}");
    }
}

#[test]
fn a_model_without_root_ignores_a_typed_password() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);
    let form = format!("{GUIDED_FORM}&root_password={ROOT_PASSWORD}&root_password_confirm={ROOT_PASSWORD}");

    let reply = schedule(&file.0, 7, form.as_bytes(), "operator", false).unwrap();

    assert_eq!(reply.status(), StatusCode::SEE_OTHER, "{}", html(reply));
    assert_eq!(planned_root_hash(&file), None);
}

#[test]
fn the_guided_form_offers_root_models_with_empty_password_fields() {
    debian_media();
    for (seed, offered) in [(ROOT_MODEL, true), ("", false)] {
        let file = DatabaseFile::new(&format!("{INSTALLABLE}{seed}"));
        let db = file.open();
        let device = Device::get(&db, 7).unwrap().unwrap();

        let page = html(install_form(&db, 7, &device, false).unwrap());

        assert!(page.contains(">Debian 13</option>"), "{offered}");
        assert_eq!(page.contains(r#" data-root="yes""#), offered);
        assert_eq!(page.contains(r#"name="root_password" type="password""#), offered);
        assert!(!page.contains("empreinteheritee"));
    }
}

fn device(hostname: &str) -> Device {
    Device {
        mac: "02:00:00:00:00:01".into(),
        hostname: hostname.into(),
        domain: None,
        status: "discovered".into(),
        arch: Some("amd64".into()),
        rescue: false,
        inventory: json!({"disks": [{"name": "/dev/sda", "serial": "DEMO-1"}]}),
    }
}

fn install_page(hostname: &str) -> String {
    html(install_form(&database(), 7, &device(hostname), false).unwrap())
}

#[test]
fn install_consent_announces_the_data_loss_and_names_the_device() {
    let page = install_page("<srv>&demo");

    assert!(page.contains(
        "Toutes les données <span data-erase-target>du disque cible</span> sur <strong>&lt;srv&gt;&amp;demo</strong> seront effacées au prochain démarrage PXE"
    ));
    assert!(!page.contains("repartitionnement"));
}

// The page script replaces the target with the selected disk and asks for the consent again.
#[test]
fn install_consent_is_tied_to_the_disk_selection() {
    let page = install_page("srv-demo");

    assert_eq!(page.matches(r#"<select id="install-disk" name="disk" data-erase-disk"#).count(), 1);
    assert_eq!(page.matches("<span data-erase-target>").count(), 1);
}

#[test]
fn install_consent_falls_back_to_the_mac_address() {
    assert!(install_page("").contains("<strong>02:00:00:00:00:01</strong> seront effacées"));
}

#[test]
fn install_form_flags_the_danger_and_offers_a_way_out() {
    let page = install_page("srv-demo");

    assert!(page.contains(r#"<button class="button--danger""#));
    assert!(page.contains(r#"<a class="button button--quiet" href="/admin/inventaire/7">Annuler</a>"#));
    assert!(page.contains(r#"<label for="install-disk">Disque cible</label>"#));
}
