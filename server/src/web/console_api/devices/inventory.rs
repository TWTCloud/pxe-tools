// SPDX-License-Identifier: LGPL-3.0-only

use crate::{disk_identity, pxe::array_values};
use serde_json::{json, Number, Value};

/// La part du relevé que la console montre. Le reste ne sort que par `inventory.json`.
pub(super) fn sheet(report: &Value, received_at: Option<String>) -> Value {
    let hardware = &report["inventory"];
    let memory = number(&hardware["memory_kb"])
        .and_then(|kb| kb.as_u64())
        .and_then(|kb| kb.checked_mul(1024));
    json!({
        "received_at": received_at,
        "vendor": text(&hardware["vendor"]),
        "product": text(&hardware["product"]),
        "serial": text(&hardware["serial"]),
        "board_vendor": text(&hardware["board_vendor"]),
        "board_name": text(&hardware["board_name"]),
        "firmware": {
            "boot_mode": text(&hardware["boot_mode"]),
            "bios_vendor": text(&hardware["bios_vendor"]),
            "bios_version": text(&hardware["bios_version"]),
            "secure_boot": flag(&hardware["secure_boot"]),
            "tpm_present": flag(&hardware["tpm_present"]),
            "tpm_version": text(&hardware["tpm_version"]),
            "kernel": text(&hardware["kernel"]),
        },
        "cpu": {
            "model": text(&hardware["cpu_model"]),
            "arch": text(&hardware["cpu_arch"]),
            "cores": number(&hardware["cpu_cores"]),
            "sockets": number(&hardware["cpu_sockets"]),
            "current_mhz": number(&hardware["cpu_current_mhz"]),
            "max_mhz": number(&hardware["cpu_max_mhz"]),
            "virtualization": text(&hardware["cpu_virt"]),
        },
        "memory_bytes": memory,
        "memory_modules": rows(&report["memory_modules"], |module| json!({
            "locator": text(&module["locator"]),
            "size_mb": number(&module["size_mb"]),
            "type": text(&module["type"]),
            "speed_mts": number(&module["speed_mts"]),
            "configured_speed_mts": number(&module["configured_speed_mts"]),
            "form_factor": text(&module["form_factor"]),
            "manufacturer": text(&module["manufacturer"]),
            "part_number": text(&module["part_number"]),
            "serial": text(&module["serial"]),
        })),
        "interfaces": rows(&report["interfaces"], |link| json!({
            "name": text(&link["name"]),
            "type": text(&link["type"]),
            "mac": text(&link["mac"]),
            "ipv4": texts(&link["ipv4"]),
            "ipv6": texts(&link["ipv6"]),
            "driver": text(&link["driver"]),
            "pci_vendor_id": text(&link["pci_vendor_id"]),
            "pci_device_id": text(&link["pci_device_id"]),
            "speed_mbps": number(&link["speed_mbps"]),
            "link": text(&link["link"]),
            "mtu": number(&link["mtu"]),
        })),
        "gpus": rows(&report["gpus"], |gpu| json!({
            "slot": text(&gpu["slot"]),
            "vendor": text(&gpu["vendor"]),
            "model": text(&gpu["model"]),
        })),
        "display_connectors": rows(&report["display_probe"]["connectors"], |output| json!({
            "connector": text(&output["connector"]),
            "status": text(&output["status"]),
            "first_mode": text(&output["first_mode"]),
            "modes_count": number(&output["modes_count"]),
            "edid_bytes": number(&output["edid_bytes"]),
        })),
        "usb_devices": rows(&report["usb_devices"], |device| json!({
            "class": text(&device["class"]),
            "vid": text(&device["vid"]),
            "pid": text(&device["pid"]),
            "vendor_name": text(&device["vendor_name"]),
            "product_name": text(&device["product_name"]),
            "serial": text(&device["serial"]),
            "speed_mbps": number(&device["speed_mbps"]),
        })),
        "disks": disk_identity::normalize_inventory(&report["disks"])
            .iter()
            .map(disk)
            .collect::<Vec<_>>(),
    })
}

fn disk(disk: &Value) -> Value {
    let name = disk["name"].as_str().unwrap_or_default();
    let identity = &disk["identity"];
    let smart = &disk["smart"];
    let mmc = &disk["mmc"];
    json!({
        "path": format!("/dev/{}", name.strip_prefix("/dev/").unwrap_or(name)),
        "vendor": text(&disk["vendor"]),
        "model": text(&disk["model"]),
        "serial": text(&disk["serial"]),
        "firmware": text(&disk["firmware"]),
        "transport": text(&disk["transport"]),
        "rotational": flag(&disk["rota"]),
        "size_bytes": number(&disk["size_bytes"]),
        "identity": {
            "kind": identity["kind"],
            "value": text(&identity["value"]),
            "status": identity["status"],
        },
        "smart": {
            "verdict": smart["verdict"].as_str().filter(|verdict| matches!(*verdict, "passed" | "failed")),
            "power_on_hours": number(&smart["power_on_hours"]),
            "temperature_c": number(&smart["temperature_c"]),
            "reallocated": number(&smart["reallocated"]),
            "pending": number(&smart["pending"]),
            "crc_errors": number(&smart["crc_errors"]),
        },
        "filesystem_status": disk["metadata_collection"]["filesystem_status"],
        "filesystem": {
            "fstype": text(&disk["filesystem"]["fstype"]),
            "uuid": text(&disk["filesystem"]["uuid"]),
            "partuuid": text(&disk["filesystem"]["partuuid"]),
            "label": text(&disk["filesystem"]["label"]),
        },
        "partitions": rows(&disk["partitions"], |partition| json!({
            "path": text(&partition["path"]),
            "number": number(&partition["number"]),
            "size_bytes": number(&partition["size_bytes"]),
            "fstype": text(&partition["fstype"]),
            "uuid": text(&partition["uuid"]),
            "partuuid": text(&partition["partuuid"]),
            "label": text(&partition["label"]),
        })),
        "mmc": mmc.is_object().then(|| json!({
            "type": text(&mmc["type"]),
            "name": text(&mmc["name"]),
            "cid": text(&mmc["cid"]),
            "csd": text(&mmc["csd"]),
            "manfid": text(&mmc["manfid"]),
            "oemid": text(&mmc["oemid"]),
            "date": text(&mmc["date"]),
            "fwrev": text(&mmc["fwrev"]),
            "life_time": text(&mmc["life_time"]),
            "pre_eol_info": text(&mmc["pre_eol_info"]),
            "hardware_regions": rows(&mmc["hardware_regions"], |region| json!({
                "path": text(&region["path"]),
                "parent_path": text(&region["parent_path"]),
                "size_bytes": number(&region["size_bytes"]),
                "read_only": flag(&region["force_ro"]),
            })),
        })),
    })
}

fn rows(list: &Value, row: impl Fn(&Value) -> Value) -> Vec<Value> {
    array_values(list).filter(|item| item.is_object()).map(row).collect()
}

/// L’agent écrit « n/a » ou rien quand le matériel ne répond pas.
pub(super) fn known(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty() && !text.eq_ignore_ascii_case("n/a"))
}

pub(super) fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => known(text).map(str::to_owned),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::String(_) => text(value).into_iter().collect(),
        _ => array_values(value).filter_map(text).collect(),
    }
}

fn number(value: &Value) -> Option<Number> {
    match value {
        Value::Number(number) => Some(number.clone()),
        Value::String(text) => {
            let text = text.trim();
            match text.parse::<i64>() {
                Ok(number) => Some(number.into()),
                Err(_) => Number::from_f64(text.parse().ok()?),
            }
        }
        _ => None,
    }
}

fn flag(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| match number(value)?.as_i64()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    })
}
