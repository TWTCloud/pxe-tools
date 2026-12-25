// SPDX-License-Identifier: LGPL-3.0-only

use crate::pxe::{array_values, is_php_array};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Le seul disque d’une machine, sans numéro de série ni WWID : sa taille en octets tient lieu
/// d’identité. Les scripts le refusent si la machine présente alors un autre disque.
pub const SOLE_DISK: &str = "single";

pub fn serial(value: &Value) -> Option<String> {
    let value = crate::php_trim(value.as_str()?).to_ascii_uppercase();
    (!matches!(
        value.as_str(),
        "" | "0" | "UNKNOWN" | "N/A" | "NA" | "NONE" | "NULL" | "NOT AVAILABLE" | "DEFAULT"
    ))
    .then_some(value)
}

pub fn valid_wwid(value: &str) -> bool {
    value.strip_prefix("NAA.").is_some_and(|suffix| {
        suffix.len() == 32
            && suffix.bytes().all(|b| b.is_ascii_hexdigit())
            && suffix != "00000000000000000000000000000000"
    })
}

/// Une identité enregistrée, telle que les scripts de la machine l’attendent.
pub fn encoded(proof: &Value) -> Option<String> {
    let value = serial(&proof["value"])?;
    match proof["kind"].as_str()? {
        "serial" => Some(STANDARD.encode(value)),
        "wwid" if proof["source"] == "sysfs-wwid" && valid_wwid(&value) => {
            Some(format!("wwid={}", STANDARD.encode(value)))
        }
        SOLE_DISK if value.bytes().all(|byte| byte.is_ascii_digit()) => {
            Some(format!("{SOLE_DISK}={}", STANDARD.encode(value)))
        }
        _ => None,
    }
}

// Un numéro relevé mais écarté (lecteur de cartes USB) n’est pas une absence de numéro : le script
// le relirait et refuserait le disque.
fn sole_disk(disk: &Value) -> Option<(&'static str, String, String)> {
    let size = nonnegative(&disk["size_bytes"]).filter(|size| *size > 0)?;
    serial(&disk["serial"])
        .is_none()
        .then(|| (SOLE_DISK, size.to_string(), "sole-disk".to_owned()))
}

fn identity(disk: &Value) -> Option<(&'static str, String, String)> {
    let identity = &disk["identity"];
    let kind = identity
        .get("kind")
        .filter(|v| !v.is_null())
        .map(crate::php_string);
    match kind.as_deref().unwrap_or("serial") {
        "serial" => {
            let observed = &disk["serial"];
            let value = serial(
                identity
                    .get("value")
                    .filter(|v| !v.is_null())
                    .unwrap_or(observed),
            )?;
            let default_source = if crate::php_truthy(observed) {
                "legacy"
            } else {
                "unknown"
            };
            let source = identity
                .get("source")
                .filter(|v| !v.is_null())
                .map(crate::php_string)
                .unwrap_or_else(|| default_source.to_owned());
            Some(("serial", value, source))
        }
        "wwid"
            if identity["source"] == "sysfs-wwid"
                && crate::php_trim(&crate::php_string(&disk["vendor"])) == "Msft"
                && crate::php_trim(&crate::php_string(&disk["model"])) == "Virtual Disk" =>
        {
            let value = serial(&identity["value"])?;
            valid_wwid(&value).then_some(("wwid", value, "sysfs-wwid".to_owned()))
        }
        _ => None,
    }
}

pub fn normalize_inventory(disks: &Value) -> Vec<Value> {
    let alone = array_values(disks).count() == 1;
    let disks: Vec<_> = array_values(disks)
        .filter(|disk| is_php_array(disk))
        .map(|disk| {
            let identity = identity(disk).or_else(|| sole_disk(disk).filter(|_| alone));
            (disk, identity)
        })
        .collect();
    let mut counts = HashMap::new();
    for (_, identity) in &disks {
        if let Some((_, value, _)) = identity {
            *counts.entry(value.clone()).or_insert(0) += 1;
        }
    }
    disks
        .into_iter()
        .map(|(disk, identity)| {
            let (kind, value, source, status) = match identity {
                Some((kind, value, source)) => {
                    let status = if counts[&value] > 1 {
                        "ambiguous"
                    } else {
                        "valid"
                    };
                    (kind, value, source, status)
                }
                None => ("serial", String::new(), "none".to_owned(), "missing"),
            };
            let mut data = match disk {
                Value::Object(map) => map.clone(),
                Value::Array(items) => items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| (index.to_string(), item.clone()))
                    .collect(),
                _ => unreachable!(),
            };
            data.remove("_normalized_identity");
            data.insert(
                "identity".to_owned(),
                json!({"kind":kind, "value":value, "source":source, "status":status}),
            );
            data.extend(storage_metadata(disk));
            Value::Object(data)
        })
        .collect()
}

fn storage_metadata(disk: &Value) -> Map<String, Value> {
    let partitions: Vec<_> = array_values(&disk["partitions"])
        .filter(|partition| is_php_array(partition))
        .map(|partition| {
            let mut values = filesystem(partition);
            values.extend([
                ("name".into(), json!(metadata_text(&partition["name"]))),
                ("path".into(), json!(metadata_text(&partition["path"]))),
                (
                    "number".into(),
                    json!(nonnegative(&partition["number"]).filter(|n| *n > 0)),
                ),
                (
                    "size_bytes".into(),
                    json!(nonnegative(&partition["size_bytes"])),
                ),
            ]);
            values
        })
        .collect();
    let name = disk["name"].as_str().unwrap_or_default();
    let name = name.strip_prefix("/dev/").unwrap_or(name);
    let native_mmc = numbered(name, "mmcblk");
    let mmc = if native_mmc && is_php_array(&disk["mmc"]) {
        Some(mmc_metadata(name, &disk["mmc"]))
    } else {
        None
    };
    let collection = is_php_array(&disk["metadata_collection"]).then(|| {
        let raw = &disk["metadata_collection"];
        let fs_status = match raw["filesystem_status"].as_str() {
            Some("available")
                if is_php_array(&disk["partitions"]) && is_php_array(&disk["filesystem"]) =>
            {
                "available"
            }
            Some("error") => "error",
            _ => "unavailable",
        };
        let mmc_status = match (native_mmc, mmc.is_some(), raw["mmc_status"].as_str()) {
            (false, _, _) => "not_applicable",
            (true, true, Some("available")) => "available",
            _ => "unavailable",
        };
        json!({"filesystem_status": fs_status, "mmc_status": mmc_status})
    });
    Map::from_iter([
        ("mmc".into(), json!(mmc)),
        ("partitions".into(), json!(partitions)),
        (
            "filesystem".into(),
            Value::Object(filesystem(&disk["filesystem"])),
        ),
        ("metadata_collection".into(), json!(collection)),
    ])
}

fn mmc_metadata(base: &str, raw: &Value) -> Map<String, Value> {
    let mut info: Map<_, _> = [
        "type",
        "name",
        "cid",
        "csd",
        "manfid",
        "oemid",
        "date",
        "fwrev",
        "life_time",
        "pre_eol_info",
    ]
    .into_iter()
    .map(|key| {
        let text = metadata_text(&raw[key]).filter(|s| {
            !matches!(key, "cid" | "csd")
                || (s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        });
        (key.to_owned(), json!(text))
    })
    .collect();
    let expected_parent = format!("/dev/{base}");
    let regions: Vec<_> = array_values(&raw["hardware_regions"])
        .filter_map(|region| {
            let name = metadata_text(&region["name"])?;
            let path = metadata_text(&region["path"])?;
            let parent = metadata_text(&region["parent_path"]);
            if path != format!("/dev/{name}")
                || region.get("parent_path").is_some_and(|v| !v.is_null())
                    && parent != Some(&expected_parent)
            {
                return None;
            }
            let associated = name.strip_prefix(base).is_some_and(|suffix| {
                matches!(suffix, "boot0" | "boot1" | "rpmb") || numbered(suffix, "gp")
            });
            let independent = numbered(name, "rpmb")
                || name
                    .strip_suffix("rpmb")
                    .is_some_and(|name| numbered(name, "mmcblk"));
            if !(associated || independent && parent == Some(&expected_parent)) {
                return None;
            }
            Some(json!({
                "name": name, "path": path, "parent_path": parent,
                "size_bytes": nonnegative(&region["size_bytes"]),
                "force_ro": nonnegative(&region["force_ro"]).filter(|n| *n <= 1),
                "protected": true
            }))
        })
        .collect();
    info.insert("hardware_regions".into(), json!(regions));
    info
}

fn numbered(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

fn metadata_text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !crate::php_trim(s).is_empty())
}

fn nonnegative(value: &Value) -> Option<i64> {
    value.as_i64().filter(|n| *n >= 0).or_else(|| {
        let raw = value.as_str()?;
        if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let digits = raw.trim_start_matches('0');
        if digits.is_empty() {
            Some(0)
        } else {
            digits.parse().ok()
        }
    })
}

fn filesystem(value: &Value) -> Map<String, Value> {
    ["fstype", "uuid", "partuuid", "label"]
        .into_iter()
        .map(|name| (name.to_owned(), json!(metadata_text(&value[name]))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WWID: &str = "naa.00112233445566778899aabbccddeeff";

    fn identities(disks: Value) -> Vec<(String, String, String)> {
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        normalize_inventory(&disks)
            .iter()
            .map(|disk| &disk["identity"])
            .map(|proof| {
                (
                    text(&proof["kind"]),
                    text(&proof["value"]),
                    text(&proof["status"]),
                )
            })
            .collect()
    }

    fn found(kind: &str, value: &str, status: &str) -> (String, String, String) {
        (kind.into(), value.into(), status.into())
    }

    #[test]
    fn a_disk_without_identifier_is_accepted_only_when_it_is_alone() {
        let bare = json!({"name":"/dev/vda","size_bytes":64_000_000_000_i64,"serial":"",
                          "identity":{"kind":"serial","value":"","source":"none","status":"missing"}});
        let missing = found("serial", "", "missing");
        assert_eq!(
            identities(json!([bare])),
            [found("single", "64000000000", "valid")]
        );
        assert_eq!(
            identities(json!([bare, bare])),
            [missing.clone(), missing.clone()]
        );
        let named = json!({"name":"/dev/sda","size_bytes":64_000_000_000_i64,"serial":"DEMO-01"});
        assert_eq!(
            identities(json!([bare, named])),
            [missing.clone(), found("serial", "DEMO-01", "valid")]
        );
        // Une entrée illisible est peut-être un autre disque.
        assert_eq!(identities(json!([bare, "illisible"])), [missing.clone()]);
        for (field, value) in [
            ("size_bytes", Value::Null),
            ("size_bytes", json!(0)),
            ("serial", json!("LECTEUR-DEMO")),
        ] {
            let mut disk = bare.clone();
            disk[field] = value;
            assert_eq!(identities(json!([disk])), [missing.clone()], "{field}");
        }
        // Le mot du relevé ne suffit pas : la règle est recalculée ici.
        let mut claimed = bare.clone();
        claimed["identity"] = json!({"kind":"single","value":"1","status":"valid"});
        assert_eq!(
            identities(json!([claimed])),
            [found("single", "64000000000", "valid")]
        );
        assert_eq!(
            identities(json!([claimed, bare])),
            [missing.clone(), missing]
        );
    }

    #[test]
    fn a_wwid_or_a_serial_always_comes_before_the_size() {
        let disk = json!({"name":"sda","vendor":"Msft","model":"Virtual Disk","size_bytes":64_000_000_000_i64,
                          "identity":{"kind":"wwid","value":WWID,"source":"sysfs-wwid"}});
        assert_eq!(
            identities(json!([disk])),
            [found("wwid", &WWID.to_ascii_uppercase(), "valid")]
        );
        assert_eq!(
            identities(json!([{"name":"sda","serial":"demo-01","size_bytes":64_000_000_000_i64}])),
            [found("serial", "DEMO-01", "valid")]
        );
    }

    #[test]
    fn scripts_receive_the_kind_of_each_identity() {
        let sent = |proof: Value| encoded(&proof);
        assert_eq!(
            sent(json!({"kind":"serial","value":"demo"})).unwrap(),
            STANDARD.encode("DEMO")
        );
        assert_eq!(
            sent(json!({"kind":"wwid","value":WWID,"source":"sysfs-wwid"})).unwrap(),
            format!("wwid={}", STANDARD.encode(WWID.to_ascii_uppercase()))
        );
        assert_eq!(
            sent(json!({"kind":"single","value":"64000000000"})).unwrap(),
            format!("single={}", STANDARD.encode("64000000000"))
        );
        for refused in [
            json!({"kind":"wwid","value":WWID}),
            json!({"kind":"wwid","value":"naa.court","source":"sysfs-wwid"}),
            json!({"kind":"single","value":"64 Go"}),
            json!({"kind":"single","value":""}),
            json!({"kind":"chemin","value":"DEMO"}),
            json!({"value":"DEMO"}),
        ] {
            assert_eq!(encoded(&refused), None, "{refused}");
        }
    }
}
