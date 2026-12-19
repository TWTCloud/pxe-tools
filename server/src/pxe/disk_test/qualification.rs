// SPDX-License-Identifier: LGPL-3.0-only

use crate::{disk_identity::serial, pxe::is_php_array};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

#[derive(PartialEq, Eq)]
pub(super) enum Qualification {
    Accepted,
    Rejected,
    Incomplete,
}

pub(super) fn check(
    db: &Connection,
    test: i64,
    id: &str,
    mode: &str,
) -> rusqlite::Result<Qualification> {
    let (before, after) = snapshots(db, test, id)?;
    let Some((before, after)) = summaries(id, &before, &after) else {
        return Ok(Qualification::Incomplete);
    };
    Ok(if rejection(mode, &before, &after).next().is_some() {
        Qualification::Rejected
    } else {
        Qualification::Accepted
    })
}

fn snapshots(db: &Connection, test: i64, id: &str) -> rusqlite::Result<(Value, Value)> {
    let mut query = db.prepare_cached(
        "SELECT smart_json FROM disk_smart_snapshots WHERE test_id=?1 AND serial=?2 AND phase=?3
         ORDER BY created_at DESC,id DESC LIMIT 1",
    )?;
    let mut snapshot = |phase| -> rusqlite::Result<Value> {
        let raw: Option<String> = query
            .query_row(params![test, id, phase], |row| row.get(0))
            .optional()?;
        Ok(raw
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    };
    Ok((snapshot("before")?, snapshot("after")?))
}

fn summaries(id: &str, before: &Value, after: &Value) -> Option<(Summary, Summary)> {
    if serial(&before["serial_number"]).as_deref() != Some(id)
        || serial(&after["serial_number"]).as_deref() != Some(id)
        || !is_php_array(&after["nvme_smart_health_information_log"])
            && after["rotation_rate"].as_u64().is_none()
    {
        return None;
    }
    Some((Summary::read(before)?, Summary::read(after)?))
}

fn rejection(mode: &str, before: &Summary, after: &Summary) -> impl Iterator<Item = &'static str> {
    let recent_unreadable_sector = after.hours > 0.0
        && after
            .last_unreadable_sector
            .is_some_and(|reported| after.hours - reported <= 1_000.0);
    let low_spare = after
        .spare
        .zip(after.spare_threshold)
        .is_some_and(|(spare, threshold)| spare <= threshold);
    [
        (!after.passed, "SMART global en échec"),
        (
            !mode.starts_with("smart_") && after.last_selftest_passed == Some(false),
            "Dernier autodiagnostic SMART en échec",
        ),
        (
            after.reallocated > before.reallocated,
            "Secteurs réalloués en hausse pendant le test",
        ),
        (after.reallocated > 100.0, "Plus de 100 secteurs réalloués"),
        (after.pending > 0.0, "Secteurs en attente"),
        (
            after.uncorrectable > 0.0,
            "Secteurs non corrigeables hors ligne",
        ),
        (
            after.reported_uncorrectable > before.reported_uncorrectable,
            "Erreurs non corrigées en hausse",
        ),
        (
            after.ata_error_count > before.ata_error_count,
            "Journal d’erreurs ATA en hausse",
        ),
        (recent_unreadable_sector, "Erreur de secteur UNC/WP récente"),
        (after.critical_warning > 0.0, "Avertissement critique NVMe"),
        (
            after.media_errors > before.media_errors,
            "Erreurs de média NVMe en hausse",
        ),
        (low_spare, "Réserve NVMe sous le seuil"),
    ]
    .into_iter()
    .filter_map(|(found, reason)| found.then_some(reason))
}

pub(crate) struct Grade {
    pub rank: Option<usize>,
    pub reasons: Vec<&'static str>,
}

impl Grade {
    pub fn incomplete(reason: &'static str) -> Self {
        Self {
            rank: None,
            reasons: vec![reason],
        }
    }
}

pub(crate) fn grade(
    db: &Connection,
    test: i64,
    serial: &str,
    mode: &str,
    result: &Value,
) -> rusqlite::Result<Grade> {
    if !super::completed(mode, result) {
        return Ok(Grade::incomplete(
            "Preuve de fin du test absente ou incomplète",
        ));
    }
    let (raw_before, raw_after) = snapshots(db, test, serial)?;
    let Some((before, after)) = summaries(serial, &raw_before, &raw_after) else {
        return Ok(Grade::incomplete(
            "Relevés SMART avant et après absents, illisibles ou d’identité différente",
        ));
    };
    let smart_only = mode.starts_with("smart_");
    let solid_state = raw_after["rotation_rate"] == 0
        && !has_entries(&raw_after["nvme_smart_health_information_log"]);
    let mut reasons: Vec<_> = rejection(mode, &before, &after).collect();
    if result["verdict"] == "failed" {
        reasons.push(if smart_only {
            "Autodiagnostic en échec"
        } else {
            "Erreurs ou blocs défectueux au test de surface"
        });
    }
    if !reasons.is_empty() {
        return Ok(Grade {
            rank: Some(3),
            reasons,
        });
    }
    let mut rank = 0;
    let mut worsen = |condition, severity, reason| {
        if condition {
            rank = rank.max(severity);
            reasons.push(reason);
        }
    };
    worsen(
        after.reallocated > 8.0,
        2,
        "Plus de huit secteurs réalloués, stables pendant le test",
    );
    worsen(
        (0.0..=8.0).contains(&after.reallocated) && after.reallocated > 0.0,
        1,
        "Secteurs réalloués, stables pendant le test",
    );
    worsen(
        after.reported_uncorrectable > 0.0,
        2,
        "Erreurs non corrigées signalées, stables pendant le test",
    );
    worsen(
        after.spin_retry >= 10.0,
        2,
        "Dix tentatives ou plus de démarrage du plateau",
    );
    worsen(
        after.spin_retry > 0.0 && after.spin_retry < 10.0,
        1,
        "Tentatives de démarrage du plateau",
    );
    worsen(
        after.crc > before.crc,
        2,
        "Erreurs CRC d’interface en hausse",
    );
    worsen(
        after.crc > 0.0 && after.crc <= before.crc,
        0,
        "Erreurs CRC cumulées, stables pendant le test",
    );
    worsen(
        after.command_timeout > 0.0,
        1,
        "Délais de commande dépassés",
    );
    worsen(
        after.last_unreadable_sector.is_some(),
        2,
        "Erreur de secteur UNC/WP ancienne dans le journal ATA",
    );
    if after.last_unreadable_sector.is_none() && after.ata_error_count > 0.0 {
        let old = after.hours > 0.0
            && after
                .last_ata_error
                .is_some_and(|stamp| after.hours - stamp > 1000.0);
        worsen(old, 0, "Entrées anciennes dans le journal ATA");
        worsen(!old, 1, "Entrées ATA récentes ou d’âge inconnu");
    }
    worsen(
        after.media_errors > 0.0,
        2,
        "Erreurs de média NVMe, stables pendant le test",
    );
    worsen(after.nvme_usage >= 80.0, 2, "Usure NVMe d’au moins 80 %");
    worsen(
        (30.0..80.0).contains(&after.nvme_usage),
        1,
        "Usure NVMe d’au moins 30 %",
    );
    worsen(
        solid_state && after.ssd_life.is_some_and(|life| life < 30.0),
        2,
        "Moins de 30 % de durée de vie SSD restante",
    );
    worsen(
        solid_state
            && after
                .ssd_life
                .is_some_and(|life| (30.0..70.0).contains(&life)),
        1,
        "Moins de 70 % de durée de vie SSD restante",
    );
    worsen(
        after.hours > 43_800.0,
        1,
        "Plus de cinq ans de fonctionnement",
    );
    worsen(
        has_entries(&result["evidence"]["stalls"]),
        1,
        "Ralentissements ou blocages au test de surface",
    );
    if rank == 0 && smart_only {
        rank = 1;
        reasons.push("Autodiagnostic seul, sans lecture ni écriture complète par l’hôte");
    }
    if reasons.is_empty() {
        reasons.push("Aucun défaut relevé lors de ce test");
    }
    Ok(Grade {
        rank: Some(rank),
        reasons,
    })
}

struct Summary {
    passed: bool,
    hours: f64,
    reallocated: f64,
    pending: f64,
    uncorrectable: f64,
    reported_uncorrectable: f64,
    ata_error_count: f64,
    last_ata_error: Option<f64>,
    last_unreadable_sector: Option<f64>,
    last_selftest_passed: Option<bool>,
    critical_warning: f64,
    spare: Option<f64>,
    spare_threshold: Option<f64>,
    media_errors: f64,
    nvme_usage: f64,
    spin_retry: f64,
    crc: f64,
    command_timeout: f64,
    ssd_life: Option<f64>,
}

impl Summary {
    fn read(data: &Value) -> Option<Self> {
        let mut summary = Self {
            passed: data["smart_status"]["passed"].as_bool()?,
            hours: counter(&section(data, "power_on_time")?["hours"])?.unwrap_or_default(),
            reallocated: 0.0,
            pending: 0.0,
            uncorrectable: 0.0,
            reported_uncorrectable: 0.0,
            ata_error_count: 0.0,
            last_ata_error: None,
            last_unreadable_sector: None,
            last_selftest_passed: None,
            critical_warning: 0.0,
            spare: None,
            spare_threshold: None,
            media_errors: 0.0,
            nvme_usage: 0.0,
            spin_retry: 0.0,
            crc: 0.0,
            command_timeout: 0.0,
            ssd_life: None,
        };
        number(&section(data, "temperature")?["current"])?;
        let attributes = rows(section(data, "ata_smart_attributes")?)?;
        for row in attributes {
            let id = row["id"].as_i64()?;
            if matches!(id, 5 | 10 | 187 | 188 | 194 | 196 | 197 | 198 | 199) {
                let raw = &section(row, "raw")?["value"];
                let count = if id == 194 {
                    number(raw)?
                } else {
                    counter(raw)?
                };
                let count = count.unwrap_or_default();
                match id {
                    5 => summary.reallocated = count,
                    10 => summary.spin_retry = count,
                    187 => summary.reported_uncorrectable = count,
                    188 => summary.command_timeout = count,
                    197 => summary.pending = count,
                    198 => summary.uncorrectable = count,
                    199 => summary.crc = count,
                    _ => {}
                }
            }
        }
        for id in [231, 233, 202, 169, 177] {
            if let Some(attribute) = attributes.iter().find(|row| row["id"] == id) {
                summary.ssd_life = counter(&attribute["value"])?;
                break;
            }
        }
        let errors = section(data, "ata_smart_error_log")?;
        let primary = section(errors, "summary")?;
        let extended = section(errors, "extended")?;
        let counts = if has_entries(primary) {
            primary
        } else {
            extended
        };
        summary.ata_error_count = counter(&counts["count"])?.unwrap_or_default();
        for entry in rows(extended)? {
            let description = optional_string(&entry["error_description"])?.unwrap_or_default();
            let hours = counter(&entry["lifetime_hours"])?;
            if let Some(hours) = hours {
                summary.last_ata_error =
                    Some(summary.last_ata_error.unwrap_or_default().max(hours));
            }
            if let Some((_, kind)) = description.split_once("Error: ") {
                let kind = kind
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next();
                if matches!(kind, Some("UNC" | "WP")) {
                    summary.last_unreadable_sector = Some(
                        summary
                            .last_unreadable_sector
                            .unwrap_or_default()
                            .max(hours.unwrap_or_default()),
                    );
                }
            }
        }
        let tests = section(data, "ata_smart_self_test_log")?;
        let extended = section(tests, "extended")?;
        let log = if has_entries(extended) {
            extended
        } else {
            section(tests, "standard")?
        };
        counter(&log["count"])?;
        let tests = rows(log)?;
        for entry in tests.iter().take(3) {
            optional_string(&section(entry, "type")?["string"])?;
            optional_string(&section(entry, "status")?["string"])?;
            counter(&entry["lifetime_hours"])?;
        }
        if let Some(entry) = tests.first() {
            let passed = &section(entry, "status")?["passed"];
            if !passed.is_null() {
                summary.last_selftest_passed = Some(passed.as_bool()?);
            }
        }
        let health = section(data, "nvme_smart_health_information_log")?;
        if has_entries(health) {
            summary.critical_warning = counter(&health["critical_warning"])?.unwrap_or_default();
            summary.media_errors = counter(&health["media_errors"])?.unwrap_or_default();
            summary.nvme_usage = counter(&health["percentage_used"])?.unwrap_or_default();
            summary.spare = counter(&health["available_spare"])?;
            summary.spare_threshold = counter(&health["available_spare_threshold"])?;
            for field in [
                "percentage_used",
                "num_err_log_entries",
                "unsafe_shutdowns",
                "data_units_written",
            ] {
                counter(&health[field])?;
            }
            if let Some(hours) = health.get("power_on_hours") {
                summary.hours = counter(hours)?.unwrap_or_default();
            }
            number(&health["temperature"])?;
            let tests = rows(section(data, "nvme_self_test_log")?)?;
            for entry in tests.iter().take(3) {
                optional_string(&section(entry, "self_test_code")?["string"])?;
                optional_string(&section(entry, "self_test_result")?["string"])?;
                counter(&entry["power_on_hours"])?;
            }
            if let Some(entry) = tests.first() {
                summary.last_selftest_passed =
                    Some(counter(&section(entry, "self_test_result")?["value"])? == Some(0.0));
            }
        }
        Some(summary)
    }
}

fn section<'a>(data: &'a Value, name: &str) -> Option<&'a Value> {
    let value = &data[name];
    (value.is_null() || is_php_array(value)).then_some(value)
}

fn rows(log: &Value) -> Option<&[Value]> {
    let table = section(log, "table")?;
    if !has_entries(table) {
        return Some(&[]);
    }
    let values = table.as_array()?;
    values.iter().all(is_php_array).then_some(values)
}

fn has_entries(value: &Value) -> bool {
    value.as_array().is_some_and(|items| !items.is_empty())
        || value.as_object().is_some_and(|items| !items.is_empty())
}

fn optional_string(value: &Value) -> Option<Option<&str>> {
    if value.is_null() {
        Some(None)
    } else {
        Some(Some(value.as_str()?))
    }
}

fn number(value: &Value) -> Option<Option<f64>> {
    if value.is_null() {
        Some(None)
    } else {
        Some(Some(value.as_f64()?))
    }
}

fn counter(value: &Value) -> Option<Option<f64>> {
    let count = number(value)?;
    if count.is_some_and(|n| n < 0.0) {
        None
    } else {
        Some(count)
    }
}
