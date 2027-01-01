// SPDX-License-Identifier: AGPL-3.0-only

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
        // The fields stay in the form, closed until the model or the override opens root.
        assert_eq!(page.contains("data-root-password>"), offered);
        assert_eq!(page.contains("data-root-password hidden disabled>"), !offered);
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

const DEMO_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDemo demo@example";

fn guided(file: &DatabaseFile, extra: &[(&str, &str)]) -> (StatusCode, String) {
    let extra = form_urlencoded::Serializer::new(String::new()).extend_pairs(extra).finish();
    let reply = schedule(&file.0, 7, format!("{GUIDED_FORM}&{extra}").as_bytes(), "operator", false).unwrap();
    (reply.status(), html(reply))
}

fn planned(file: &DatabaseFile) -> Value {
    let config: String = file
        .open()
        .query_row("SELECT install_config_json FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap();
    serde_json::from_str(&config).unwrap()
}

fn saved_domain(file: &DatabaseFile) -> Option<String> {
    file.open()
        .query_row("SELECT domain FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap()
}

fn input<'a>(page: &'a str, name: &str) -> &'a str {
    page.split('<')
        .find(|tag| tag.contains(&format!(r#"name="{name}""#)))
        .expect("form field")
}

#[test]
fn an_installation_replaces_the_model_only_where_a_field_is_filled() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);
    let keys = format!("{DEMO_KEY}\r\n");

    let (status, page) = guided(&file, &[
        ("domain", "Atelier.Example"),
        ("admin_user_login", "exploitant"),
        ("admin_user_fullname", ""),
        ("admin_user_groups", "sudo,adm"),
        ("admin_user_pubkeys", keys.as_str()),
        ("opt_ntp", "false"),
        ("opt_pkgsel_include", "htop, vim"),
        ("opt_locale", ""),
    ]);

    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    let plan = planned(&file);
    assert_eq!(plan["domain"], "atelier.example");
    assert_eq!(plan["admin_user_login"], "exploitant");
    assert_eq!(plan["admin_user_groups"], "sudo,adm");
    assert_eq!(plan["admin_user_pubkeys"], DEMO_KEY);
    assert_eq!(plan["admin_user_pwhash"], "$6$demo");
    assert_eq!(plan["advanced"]["timezone"]["ntp"], false);
    assert_eq!(plan["advanced"]["timezone"]["zone"], "Europe/Paris");
    assert_eq!(plan["advanced"]["packages"]["pkgsel_include"], json!(["htop", "vim"]));
    assert_eq!(plan["advanced"]["localization"]["locale"], "fr_FR.UTF-8");
    assert_eq!(saved_domain(&file).as_deref(), Some("atelier.example"));
    let account: String = file
        .open()
        .query_row("SELECT admin_user_login FROM presets WHERE id=1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(account, "technique");
}

#[test]
fn the_domain_field_decides_over_the_device_and_the_model() {
    debian_media();
    let seed = "UPDATE presets SET domain='modele.example' WHERE id=1;
        UPDATE machines SET domain='appareil.example' WHERE id=7;";
    for (fields, planned_domain, kept) in [
        // A request without the field keeps the device's domain, as before.
        (&[][..], "appareil.example", Some("appareil.example")),
        (&[("domain", "")][..], "modele.example", None),
        (&[("domain", "labo.example")][..], "labo.example", Some("labo.example")),
    ] {
        let file = DatabaseFile::new(&format!("{INSTALLABLE}{seed}"));

        let (status, page) = guided(&file, fields);

        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        assert_eq!(planned(&file)["domain"], planned_domain, "{fields:?}");
        assert_eq!(saved_domain(&file).as_deref(), kept, "{fields:?}");
    }
}

#[test]
fn cancelling_gives_the_device_its_previous_domain_back() {
    debian_media();
    let file = DatabaseFile::new(&format!(
        "{INSTALLABLE} UPDATE machines SET domain='ancien.example' WHERE id=7;"
    ));
    guided(&file, &[("domain", "nouveau.example")]);
    let db = file.open();
    let action: i64 = db
        .query_row("SELECT id FROM actions WHERE machine_id=7", [], |row| row.get(0))
        .unwrap();

    assert!(crate::install::cancel_scheduled(&db, action).unwrap());

    assert_eq!(saved_domain(&file).as_deref(), Some("ancien.example"));
}

#[test]
fn a_typed_account_password_replaces_the_models_and_is_never_echoed() {
    debian_media();
    const ACCOUNT_PASSWORD: &str = "phrase-de-compte-demo";
    let file = DatabaseFile::new(&format!(
        "{INSTALLABLE} UPDATE presets SET admin_user_password_cipher='chiffre-du-modele' WHERE id=1;"
    ));

    let (status, page) = guided(&file, &[
        ("admin_user_password", ACCOUNT_PASSWORD),
        ("admin_user_password_confirm", ACCOUNT_PASSWORD),
    ]);

    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    let plan = planned(&file);
    ShaCrypt::SHA512
        .verify_password(ACCOUNT_PASSWORD.as_bytes(), plan["admin_user_pwhash"].as_str().unwrap())
        .unwrap();
    assert!(plan["admin_user_password_cipher"].is_null());
    assert!(!plan.to_string().contains(ACCOUNT_PASSWORD));

    for (typed, confirmed, field) in [
        ("bref-demo", "bref-demo", "admin_user_password"),
        (ACCOUNT_PASSWORD, "autre-phrase-de-demo", "admin_user_password_confirm"),
    ] {
        let file = DatabaseFile::new(INSTALLABLE);

        let (status, page) = guided(&file, &[
            ("admin_user_password", typed),
            ("admin_user_password_confirm", confirmed),
        ]);

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}");
        assert!(input(&page, field).contains(r#"aria-invalid="true""#), "{field}");
        assert!(!page.contains(typed), "{field}");
    }
}

#[test]
fn an_override_the_model_form_would_refuse_records_nothing() {
    debian_media();
    for (name, value) in [
        ("domain", "atelier_example"),
        ("admin_user_login", "root"),
        ("admin_user_groups", "Sudo"),
        ("admin_user_pubkeys", "pas-une-cle"),
        ("root_login_mode", "parfois"),
        ("opt_ntp", "peut-etre"),
        ("opt_bootdev", "sda; reboot"),
        ("opt_directory", "debian"),
    ] {
        let file = DatabaseFile::new(INSTALLABLE);

        let (status, page) = guided(&file, &[(name, value)]);

        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name}: {page}");
        let actions: i64 = file
            .open()
            .query_row("SELECT COUNT(*) FROM actions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(actions, 0, "{name}");
    }
}

#[test]
fn a_refused_fine_setting_stays_visible_on_the_html_form() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);

    let (status, page) = guided(&file, &[("opt_directory", "debian")]);

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains(r#"<details class="form-stack" open><summary>Compte administrateur et réglages de cette installation"#));
    assert!(page.contains(r#"<details class="form-stack" open><summary>Réglages fins de Debian"#));
    assert!(input(&page, "opt_directory").contains(r#"aria-invalid="true" aria-describedby="form-problem" autofocus"#));
    assert!(page.contains(r#"id="form-problem">Vérifiez le réglage « Répertoire du miroir »."#));
}

#[test]
fn an_installation_can_open_or_close_root_whatever_the_model_says() {
    debian_media();
    let closed = DatabaseFile::new(INSTALLABLE);
    let (status, page) = guided(&closed, &[("root_login_mode", "enabled")]);
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("data-root-password>"));
    assert!(input(&page, "root_password").contains(r#"aria-invalid="true""#));

    let (status, page) = guided(&closed, &[
        ("root_login_mode", "enabled"),
        ("root_password", ROOT_PASSWORD),
        ("root_password_confirm", ROOT_PASSWORD),
    ]);
    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    let hash = planned_root_hash(&closed).expect("root hash in the plan");
    ShaCrypt::SHA512.verify_password(ROOT_PASSWORD.as_bytes(), hash.as_str()).unwrap();

    let open = DatabaseFile::new(&format!("{INSTALLABLE}{ROOT_MODEL}"));
    let (status, page) = guided(&open, &[("root_login_mode", "disabled")]);
    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    assert_eq!(planned_root_hash(&open), None);
}

#[test]
fn the_guided_form_keeps_the_overrides_folded_and_empty() {
    debian_media();
    let file = DatabaseFile::new(&format!(
        "{INSTALLABLE} UPDATE machines SET domain='appareil.example' WHERE id=7;"
    ));
    let db = file.open();
    let device = Device::get(&db, 7).unwrap().unwrap();

    let page = html(install_form(&db, 7, &device, false).unwrap());

    assert!(input(&page, "domain").contains(r#"value="appareil.example""#));
    assert!(page.contains(r#"<details class="form-stack"><summary>Compte administrateur et réglages de cette installation</summary>"#));
    assert!(input(&page, "admin_user_login").contains(r#"value="""#));
    assert!(input(&page, "admin_user_password").contains(r#"type="password""#));
    assert!(page.contains(r#"<select id="override-opt_ntp" name="opt_ntp"><option value="" selected>Utiliser le modèle</option>"#));
}

// The first installation is over: the device is ready for the next one.
fn installed(file: &DatabaseFile) {
    file.open()
        .execute_batch(
            "UPDATE actions SET status='success'; DELETE FROM init_jobs;
             UPDATE machines SET status='installed',next_action=NULL;",
        )
        .unwrap();
}

fn again(file: &DatabaseFile, extra: &str) -> (StatusCode, String) {
    let form = format!("{}{extra}", GUIDED_FORM.replace("preset=1", "preset=0"));
    let reply = schedule(&file.0, 7, form.as_bytes(), "operator", false).unwrap();
    (reply.status(), html(reply))
}

#[test]
fn the_last_configuration_is_reinstalled_whatever_the_model_became() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);
    guided(&file, &[("admin_user_login", "exploitant"), ("opt_ntp", "false")]);
    installed(&file);
    file.open()
        .execute_batch("UPDATE presets SET admin_user_login='remplace' WHERE id=1;")
        .unwrap();

    let (status, page) = again(&file, "");

    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    let plan = planned(&file);
    assert_eq!(plan["admin_user_login"], "exploitant");
    assert_eq!(plan["advanced"]["timezone"]["ntp"], false);
    let preset: i64 = file
        .open()
        .query_row("SELECT preset_id FROM machines WHERE id=7", [], |row| row.get(0))
        .unwrap();
    assert_eq!(preset, 1);
}

#[test]
fn the_form_offers_the_last_configuration_first_and_prefilled() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);
    guided(&file, &[]);
    installed(&file);
    let db = file.open();
    let device = Device::get(&db, 7).unwrap().unwrap();

    let page = html(install_form(&db, 7, &device, false).unwrap());

    assert!(page.contains(r#"<option value="0" selected data-saved data-system="debian""#));
    assert!(page.contains("Dernière configuration de cet appareil · Debian 13"));
    assert!(page.contains(r#"<option value="1" selected data-system="debian" data-version="13.7.0""#));
    assert!(page.contains(r#"<option value="/dev/sda:DEMO-01" selected>"#));
}

#[test]
fn the_last_configuration_asks_for_the_root_password_again() {
    debian_media();
    let file = DatabaseFile::new(&format!(
        "{INSTALLABLE} UPDATE presets SET root_login_mode='enabled' WHERE id=1;"
    ));
    let password = "phrase-root-de-demo";
    guided(&file, &[("root_password", password), ("root_password_confirm", password)]);
    installed(&file);

    let (status, page) = again(&file, "");

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{page}");
    let actions: i64 = file
        .open()
        .query_row("SELECT COUNT(*) FROM actions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(actions, 1);
}

#[test]
fn a_device_never_installed_offers_models_only() {
    debian_media();
    let file = DatabaseFile::new(INSTALLABLE);
    let db = file.open();
    let device = Device::get(&db, 7).unwrap().unwrap();

    let page = html(install_form(&db, 7, &device, false).unwrap());
    let (status, _) = again(&file, "");

    assert!(!page.contains("data-saved data-system"));
    assert_eq!(status, StatusCode::CONFLICT);
}
