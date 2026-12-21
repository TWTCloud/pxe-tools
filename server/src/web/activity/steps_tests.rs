// SPDX-License-Identifier: LGPL-3.0-only

use super::super::task;
use crate::{
    monitoring::Catalog,
    web::testing::{database, html},
};

fn page(kind: &str, status: &str, signals: &[(&str, &str, &str)], extra: &str) -> String {
    let db = database();
    db.execute_batch(&format!(
        "INSERT INTO machines(id,mac,hostname,status) VALUES(7,'02:00:00:00:00:07','srv-demo','installing');
         INSERT INTO actions(id,machine_id,type,status,token,ended_at)
         VALUES(3,7,'{kind}','{status}','jeton','2026-12-17 14:40:00');"
    ))
    .unwrap();
    for (code, level, time) in signals {
        db.execute(
            "INSERT INTO machine_events(machine_id,action_id,level,message,checkpoint,created_at)
             VALUES(7,3,?1,'signal',?2,'2026-12-17 '||?3)",
            [level, code, time],
        )
        .unwrap();
    }
    db.execute_batch(extra).unwrap();
    let catalog: Catalog = serde_json::from_str(include_str!("../../checkpoints.json")).unwrap();
    html(task(&db, 3, &catalog, true, &|_| true).unwrap())
}

const PARTITIONING: &[(&str, &str, &str)] = &[
    ("dhcp_request_install", "info", "14:02:05"),
    ("grub_config_served_install", "info", "14:02:40"),
    ("preseed_loaded_install", "info", "14:03:10"),
    ("partitioning_started", "info", "14:04:00"),
];

// The step that carries the label, up to the end of its list item.
fn step<'a>(page: &'a str, label: &str) -> &'a str {
    let page = &page[page.find("<h2>Étapes</h2>").expect("steps")..];
    let label = page.find(label).expect("step label");
    let start = page[..label].rfind("<li").expect("list item");
    &page[start..start + page[start..].find("</li>").unwrap()]
}

#[test]
fn a_running_installation_shows_what_is_done_and_what_is_in_progress() {
    let page = page("install_only", "running", PARTITIONING, "");

    let done = step(&page, "Lancement de l");
    assert!(done.contains(r#"data-stage="done""#) && done.contains("14:03 UTC"));
    let current = step(&page, "Installation du syst");
    assert!(current.contains(r#"data-stage="current" aria-current="step""#));
    assert!(current.contains("En cours depuis") && current.contains("14:04 UTC"));
    let next = step(&page, "Finalisation de l");
    assert!(next.contains("À venir") && !next.contains("data-stage"));
    assert_eq!(page.matches("aria-current").count(), 1);
    assert!(page.contains("Dernier signal de l’appareil"));
}

#[test]
fn the_step_after_a_finished_one_is_the_current_one() {
    let page = page("install_only", "running", &PARTITIONING[..2], "");
    assert!(step(&page, "Lancement de l").contains(r#"aria-current="step""#));
}

#[test]
fn a_long_step_gives_the_time_it_started() {
    let mut signals = PARTITIONING.to_vec();
    signals.push(("late_command_started", "info", "14:19:00"));
    let page = page("install_only", "running", &signals, "");
    assert!(step(&page, "Installation du syst").contains("Commencée à"));
    assert!(step(&page, "Lancement de l").contains("Terminée à"));
}

#[test]
fn a_waiting_operation_says_to_start_the_device() {
    let page = page("install_only", "pending", &[], "");
    assert!(page.contains("démarrage de l’appareil sur le réseau (PXE)"));
    assert!(step(&page, "marrage de la machine").contains(r#"aria-current="step""#));
}

#[test]
fn the_header_names_the_operation_and_links_to_the_device() {
    let page = page("install_only", "running", &[], "");
    assert!(page.contains(r#"<a href="/admin/inventaire/7">srv-demo</a>"#));
    assert!(page.contains("<strong>Installation</strong>") && !page.contains("install_only"));
}

#[test]
fn a_failure_marks_its_step_and_offers_to_schedule_again() {
    let page = page("install_only", "failed", PARTITIONING, "");
    let failed = step(&page, "Installation du syst");
    assert!(failed.contains(r#"data-stage="failed" aria-current="step""#));
    assert!(step(&page, "Finalisation de l").contains("Non atteinte"));
    assert!(page.contains(r#"href="/admin/inventaire/7/deploy">Reprogrammer"#));

    let wipe = self::page("wipe_only", "failed", &[], "");
    assert!(wipe.contains(r#"href="/admin/inventaire/7/wipe-disks">Reprogrammer"#));
    let test = self::page("disktest", "failed", &[], "");
    assert!(test.contains(r#"href="/admin/inventaire/7/disktest">Reprogrammer"#));
}

#[test]
fn a_signal_reported_as_an_error_is_the_failed_step() {
    let mut signals = PARTITIONING.to_vec();
    signals[2].1 = "error";
    let page = page("install_only", "running", &signals[..3], "");
    assert!(step(&page, "Lancement de l").contains(r#"data-stage="failed""#));
}

#[test]
fn an_ansible_failure_is_told_apart_from_the_installation() {
    let page = page(
        "install_only",
        "failed",
        &[("os_first_boot", "info", "14:30:00")],
        "INSERT INTO installations(machine_id,action_id,install_status,ansible_status) VALUES(7,3,'success','failed');",
    );
    assert!(page.contains("Le système est installé, mais sa configuration Ansible a échoué"));
    assert!(page.contains(r#"href="/admin/inventaire/7#ansible""#));
    assert!(!page.contains("Reprogrammer"));
    assert!(step(&page, "Configuration de la machine").contains(r#"data-stage="failed""#));
}

#[test]
fn a_finished_installation_lists_only_the_steps_it_went_through() {
    let mut signals = PARTITIONING.to_vec();
    signals.remove(1);
    signals.push(("os_first_boot", "info", "14:30:00"));
    let page = page("install_only", "success", &signals, "");
    assert!(page.contains("Opération terminée"));
    assert!(step(&page, "Démarrage du syst").contains(r#"data-stage="done""#));
    assert!(step(&page, "Préparation de l").contains("Non signalée"));
    assert!(!page.contains("Configuration de la machine") && !page.contains("aria-current"));
}

#[test]
fn a_first_boot_the_server_assumed_is_not_shown_as_observed() {
    let mut signals = PARTITIONING.to_vec();
    signals.push(("install_reboot_done", "info", "14:20:00"));
    signals.push(("os_first_boot_assumed", "info", "14:30:00"));
    let page = page("install_only", "running", &signals, "");
    let boot = step(&page, "Démarrage du syst");
    assert!(boot.contains(r#"data-stage="done""#));
    assert!(boot.contains("Non confirmée, supposée à") && boot.contains("14:30 UTC"));
    assert!(step(&page, "Configuration de la machine").contains(r#"aria-current="step""#));

    signals.push(("os_first_boot", "info", "14:35:00"));
    let page = self::page("install_only", "running", &signals, "");
    let boot = step(&page, "Démarrage du syst");
    assert!(boot.contains("Terminée à") && boot.contains("14:35 UTC"));
}

#[test]
fn a_cancelled_operation_has_no_current_step() {
    let page = page("install_only", "cancelled", &PARTITIONING[..1], "");
    assert!(page.contains("Suivi clôturé") && !page.contains("aria-current"));
    assert!(step(&page, "Préparation de l").contains("Non atteinte"));
}
