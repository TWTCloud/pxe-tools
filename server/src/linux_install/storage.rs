// SPDX-License-Identifier: AGPL-3.0-only

use super::{Plan, SOLE_DISK};
use crate::{disk_identity, preseed, preset_import};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};

#[derive(Deserialize, Serialize)]
pub(crate) struct Layout {
    pub recipe: Value,
    pub second: Option<Disk>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Disk {
    pub path: String,
    pub value: String,
    pub kind: String,
}

impl Layout {
    pub(super) fn valid(&self, primary: &str) -> bool {
        let targets = list(&self.recipe["target_disks"]);
        targets.first().and_then(Value::as_str) == Some(primary)
            && match &self.second {
                None => targets.len() == 1,
                Some(disk) => {
                    targets.len() == 2
                        && targets[1] == disk.path
                        && preseed::whole_disk(&disk.path)
                        && disk_identity::serial(&Value::String(disk.value.clone())).as_deref()
                            == Some(disk.value.as_str())
                        && disk.value.len() <= 128
                        && disk
                            .value
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                        && match disk.kind.as_str() {
                            "" => true,
                            "wwid" => disk_identity::valid_wwid(&disk.value),
                            _ => false,
                        }
                }
            }
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn fields(value: &Value, allowed: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.keys().all(|k| allowed.contains(&k.as_str())))
}

const UNSUPPORTED: &str = "Cette recette contient un réglage que l’installateur ne reprend pas, comme le chiffrement ou la conservation de partitions.";

fn recipe(raw: &Value, inventory: &Value) -> Result<Value, String> {
    let volumes = [
        "fs",
        "mount",
        "size_mb",
        "fill",
        "reserved_pct",
        "mount_options",
    ];
    if !fields(
        raw,
        &[
            "target_disks",
            "disks",
            "raid_arrays",
            "vgs",
            "logical_volumes",
        ],
    ) || list(&raw["disks"]).iter().any(|d| {
        !fields(d, &["path", "partitions"])
            || list(&d["partitions"])
                .iter()
                .any(|p| !fields(p, &[&volumes[..], &["id"]].concat()))
    }) || list(&raw["vgs"])
        .iter()
        .any(|g| !fields(g, &["name", "pvs"]))
        || list(&raw["logical_volumes"])
            .iter()
            .any(|v| !fields(v, &[&volumes[..], &["vg", "name"]].concat()))
        || list(&raw["raid_arrays"])
            .iter()
            .any(|r| !fields(r, &["name", "level", "members", "spares", "is_pv"]))
    {
        return Err(UNSUPPORTED.into());
    }
    for key in [
        "target_disks",
        "disks",
        "raid_arrays",
        "vgs",
        "logical_volumes",
    ] {
        if !raw[key].is_null() && !raw[key].is_array() {
            return Err(UNSUPPORTED.into());
        }
    }
    let plan = preset_import::validated_partition(raw, inventory, &Value::Null)
        .map_err(|error| error.to_string())?;
    for key in [
        "target_disks",
        "disks",
        "raid_arrays",
        "vgs",
        "logical_volumes",
    ] {
        if list(&raw[key]).len() != list(&plan[key]).len() {
            return Err(UNSUPPORTED.into());
        }
    }
    if list(&raw["disks"])
        .iter()
        .zip(list(&plan["disks"]))
        .any(|(before, after)| {
            list(&before["partitions"]).len() != list(&after["partitions"]).len()
        })
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(plan)
}

fn drive_lines(drives: &str) -> String {
    format!("ignoredisk --only-use={drives}\nclearpart --all --initlabel --drives={drives}\nbootloader --boot-drive=$disk1\n")
}

// Le moteur de recettes compte en Mo décimaux. Kickstart compte en Mio entiers.
fn size(entry: &Value, fs: &str) -> Result<String, &'static str> {
    if !entry["reserved_pct"].is_null() && entry["reserved_pct"] != 0 {
        return Err("Cet installateur ne règle pas l’espace réservé au système.");
    }
    let mb = i128::from(entry["size_mb"].as_i64().unwrap_or_default());
    let mib = (mb * 1_000_000 / 1_048_576).max(1);
    let minimum = if fs == "xfs" { 300 } else { 1 };
    if entry["fill"] == true {
        Ok(format!("--size={} --grow", mib.max(minimum)))
    } else if mib < minimum {
        Err("Un système de fichiers XFS demande au moins 315 Mo.")
    } else {
        Ok(format!("--size={mib}"))
    }
}

fn filesystem(entry: &Value) -> Result<(&str, String), &'static str> {
    let fs = text(entry, "fs");
    if !matches!(fs, "xfs" | "ext4" | "swap" | "efi") {
        return Err("Choisissez XFS, ext4, swap ou une partition EFI.");
    }
    let options = list(&entry["mount_options"]);
    let mut args = format!("--fstype={fs}");
    if !options.is_empty() {
        let options: Vec<_> = options.iter().filter_map(Value::as_str).collect();
        write!(args, " --fsoptions={}", options.join(",")).unwrap();
    }
    Ok((fs, args))
}

/// Les seuls noms de disques dans la réponse sont les deux variables vérifiées par %pre.
pub(crate) fn translate(plan: &Value, inventory: &Value) -> Result<String, String> {
    let plan = recipe(plan, inventory)?;
    let disks = list(&plan["disks"]);
    let arrays = list(&plan["raid_arrays"]);
    let groups = list(&plan["vgs"]);
    let logical = list(&plan["logical_volumes"]);
    let mirrored = !arrays.is_empty();
    if (!mirrored && disks.len() != 1) || (mirrored && disks.len() != 2) {
        return Err("Choisissez un disque, ou deux disques en RAID 1.".into());
    }
    if arrays
        .iter()
        .any(|a| a["level"] != 1 || !list(&a["spares"]).is_empty())
    {
        return Err(
            "Seul le RAID 1 sur deux disques, sans disque de secours, est disponible.".into(),
        );
    }

    let mut out = drive_lines(if mirrored { "$disk1,$disk2" } else { "$disk1" });
    let mut ids = HashMap::new();
    for (i, target) in list(&plan["target_disks"]).iter().enumerate() {
        let disk = disks.iter().find(|d| d["path"] == *target).unwrap();
        let parts = list(&disk["partitions"]);
        if parts.iter().filter(|p| p["fs"] == "efi").count() != 1
            || parts.iter().any(|p| p["fs"] == "biosgrub")
        {
            return Err(
                "Ajoutez une partition EFI sur chaque disque. Le démarrage doit être en UEFI."
                    .into(),
            );
        }
        for part in parts {
            let id = text(part, "id");
            let fs = text(part, "fs");
            let (mount, format) = match fs {
                "raid-member" | "lvm-pv" => {
                    let prefix = if fs == "raid-member" { "raid" } else { "pv" };
                    let name = format!("{prefix}.{}", ids.len() + 1);
                    ids.insert(id, name.clone());
                    (name, String::new())
                }
                _ => {
                    let (_, format) = filesystem(part)?;
                    let mount = match fs {
                        "efi" if i != 0 => "none",
                        "swap" => "swap",
                        _ => text(part, "mount"),
                    };
                    (mount.to_owned(), format)
                }
            };
            write!(
                out,
                "part {mount} --ondisk=$disk{} {}",
                i + 1,
                size(part, fs)?
            )
            .unwrap();
            if !format.is_empty() {
                write!(out, " {format}").unwrap();
            }
            out.push('\n');
        }
    }

    for array in arrays {
        let name = text(array, "name");
        let (mount, fs) = if array["is_pv"] == true {
            let pv = format!("pv.{}", ids.len() + 1);
            ids.insert(name, pv.clone());
            (pv, "")
        } else {
            (
                if groups.is_empty() { "/" } else { "/boot" }.to_owned(),
                " --fstype=xfs",
            )
        };
        let members = list(&array["members"])
            .iter()
            .map(|m| ids[m.as_str().unwrap()].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        writeln!(out, "raid {mount} --device={name} --level=1{fs} {members}").unwrap();
    }

    for group in groups {
        let name = text(group, "name");
        let pvs = list(&group["pvs"])
            .iter()
            .map(|pv| ids[pv.as_str().unwrap()].as_str())
            .collect::<Vec<_>>()
            .join(" ");
        writeln!(out, "volgroup {name} {pvs}").unwrap();
    }
    for lv in logical {
        let (fs, format) = filesystem(lv)?;
        let mount = if fs == "swap" {
            "swap"
        } else {
            text(lv, "mount")
        };
        writeln!(
            out,
            "logvol {mount} --vgname={} --name={} {} {format}",
            text(lv, "vg"),
            text(lv, "name"),
            size(lv, fs)?
        )
        .unwrap();
    }
    Ok(out)
}

pub(super) fn script(plan: &Plan) -> Option<String> {
    let mut out = String::new();
    if plan.source.ram_stage2_arguments(&plan.arch).is_some() {
        out.push_str("require_ram_stage2=yes\n");
    }
    if plan.source.detached_live_rootfs(&plan.arch) {
        out.push_str("detached_live_rootfs=yes\n");
    }
    if plan.source.alma8_amd64(&plan.arch) {
        out.push_str("hyperv_udev_wwid=yes\n");
        out.push_str("alma8_stage2_python=yes\n");
    }
    out.push_str(&super::ascii(include_str!("../../assets/pxe/kickstart-disks.sh")));
    writeln!(
        out,
        "resolve_disk '{}' '{}' '{}'\ndisk1=$drive",
        plan.identity,
        plan.serial,
        plan.disk.strip_prefix("/dev/")?
    )
    .unwrap();
    let directives = if let Some(layout) = &plan.storage {
        if let Some(disk) = &layout.second {
            if plan.identity == SOLE_DISK {
                return None;
            }
            writeln!(
                out,
                "resolve_disk '{}' '{}' '{}'\ndisk2=$drive\n{}\n[ \"$disk1\" != \"$disk2\" ]",
                disk.kind,
                disk.value,
                disk.path.strip_prefix("/dev/")?,
                super::reason("Deux cibles désignent le même disque")
            )
            .unwrap();
        }
        translate(&layout.recipe, &Value::Null).ok()?
    } else {
        format!("{}autopart --type=lvm --nohome\n", drive_lines("$disk1"))
    };
    write!(
        out,
        "{}\numask 077\ncat > /tmp/twt-deploy-storage.ks <<EOF_STORAGE\n{directives}EOF_STORAGE",
        super::reason("Le partitionnement ne peut pas être transmis à l’installateur")
    )
    .unwrap();
    Some(out)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    fn efi(id: &str) -> Value {
        json!({"id": id, "fs":"efi", "mount":"/boot/efi", "size_mb":512})
    }

    fn one_disk(lvm: bool) -> Value {
        let root = if lvm {
            json!({"id":"root", "fs":"lvm-pv","fill":true})
        } else {
            json!({"id":"root","fs":"xfs","mount":"/","fill":true})
        };
        let mut recipe = json!({
            "target_disks":["/dev/sda"], "disks":[{"path":"/dev/sda","partitions":[
                efi("esp"), {"id":"boot","fs":"ext4","mount":"/boot","size_mb":1000}, root
            ]}]
        });
        if lvm {
            recipe["vgs"] = json!([{"name":"system","pvs":["root"]}]);
            recipe["logical_volumes"] = json!([
                {"vg":"system","name":"root","fs":"xfs","mount":"/","size_mb":30000},
                {"vg":"system","name":"swap","fs":"swap","size_mb":2000},
                {"vg":"system","name":"srv","fs":"xfs","mount":"/srv","fill":true,"mount_options":["noatime","nodev"]}
            ]);
        }
        recipe
    }

    pub(crate) fn mirror(lvm: bool) -> Value {
        let disks: Vec<_> = ["/dev/sda", "/dev/sdb"]
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let mut parts = vec![
                    efi(&format!("esp{i}")),
                    json!({
                        "id":format!("data{i}"),"fs":"raid-member","fill":!lvm,"size_mb":1000
                    }),
                ];
                if lvm {
                    parts.push(json!({"id":format!("pv{i}"),"fs":"raid-member","fill":true}));
                }
                json!({"path":path,"partitions":parts})
            })
            .collect();
        let mut recipe = json!({
            "target_disks":["/dev/sda","/dev/sdb"], "disks": disks,
            "raid_arrays":[{"name":"md0","level":1,"members":["data0","data1"]}]
        });
        if lvm {
            recipe["raid_arrays"].as_array_mut().unwrap().push(json!({
                "name":"md1","level":1,"members":["pv0","pv1"],"is_pv":true
            }));
            recipe["vgs"] = json!([{"name":"system","pvs":["md1"]}]);
            recipe["logical_volumes"] = one_disk(true)["logical_volumes"].clone();
        }
        recipe
    }

    #[test]
    fn exact_kickstart_lvm_and_plain() {
        let base = "ignoredisk --only-use=$disk1\nclearpart --all --initlabel --drives=$disk1\nbootloader --boot-drive=$disk1\n\
            part /boot/efi --ondisk=$disk1 --size=488 --fstype=efi\n\
            part /boot --ondisk=$disk1 --size=953 --fstype=ext4\n";
        assert_eq!(
            translate(&one_disk(true), &Value::Null).unwrap(),
            format!("{base}part pv.1 --ondisk=$disk1 --size=1 --grow\n\
                volgroup system pv.1\n\
                logvol / --vgname=system --name=root --size=28610 --fstype=xfs\n\
                logvol swap --vgname=system --name=swap --size=1907 --fstype=swap\n\
                logvol /srv --vgname=system --name=srv --size=300 --grow --fstype=xfs --fsoptions=noatime,nodev\n")
        );
        assert_eq!(
            translate(&one_disk(false), &Value::Null).unwrap(),
            format!("{base}part / --ondisk=$disk1 --size=300 --grow --fstype=xfs\n")
        );
    }

    #[test]
    fn exact_kickstart_two_disk_raid1_with_and_without_lvm() {
        let base = "ignoredisk --only-use=$disk1,$disk2\nclearpart --all --initlabel --drives=$disk1,$disk2\nbootloader --boot-drive=$disk1\n";
        assert_eq!(
            translate(&mirror(false), &Value::Null).unwrap(),
            format!(
                "{base}part /boot/efi --ondisk=$disk1 --size=488 --fstype=efi\n\
                part raid.1 --ondisk=$disk1 --size=953 --grow\n\
                part none --ondisk=$disk2 --size=488 --fstype=efi\n\
                part raid.2 --ondisk=$disk2 --size=953 --grow\n\
                raid / --device=md0 --level=1 --fstype=xfs raid.1 raid.2\n"
            )
        );
        assert_eq!(
            translate(&mirror(true), &Value::Null).unwrap(),
            format!("{base}part /boot/efi --ondisk=$disk1 --size=488 --fstype=efi\n\
                part raid.1 --ondisk=$disk1 --size=953\n\
                part raid.2 --ondisk=$disk1 --size=1 --grow\n\
                part none --ondisk=$disk2 --size=488 --fstype=efi\n\
                part raid.3 --ondisk=$disk2 --size=953\n\
                part raid.4 --ondisk=$disk2 --size=1 --grow\n\
                raid /boot --device=md0 --level=1 --fstype=xfs raid.1 raid.3\n\
                raid pv.5 --device=md1 --level=1 raid.2 raid.4\n\
                volgroup system pv.5\n\
                logvol / --vgname=system --name=root --size=28610 --fstype=xfs\n\
                logvol swap --vgname=system --name=swap --size=1907 --fstype=swap\n\
                logvol /srv --vgname=system --name=srv --size=300 --grow --fstype=xfs --fsoptions=noatime,nodev\n")
        );
    }

    #[test]
    fn untranslated_recipes_are_refused_instead_of_rendering_a_partial_layout() {
        for (path, value) in [
            ("/logical_volumes/0/encrypted", json!(true)),
            ("/disks/0/preserve", json!(true)),
            (
                "/disks/0/partitions/0",
                json!({"id":"esp","fs":"biosgrub","size_mb":1}),
            ),
            ("/logical_volumes/0/fs", json!("btrfs")),
            ("/logical_volumes/0/reserved_pct", json!(5)),
            ("/logical_volumes/0/size_mb", json!(200)),
        ] {
            let mut recipe = one_disk(true);
            let (path, key) = path.rsplit_once('/').unwrap();
            let item = recipe.pointer_mut(path).unwrap();
            if let Ok(index) = key.parse::<usize>() {
                item[index] = value;
            } else {
                item[key] = value;
            }
            assert!(translate(&recipe, &Value::Null).is_err(), "{path}/{key}");
        }
        let mut raid = mirror(false);
        raid["raid_arrays"][0]["level"] = json!(0);
        assert!(translate(&raid, &Value::Null).is_err());
    }
}
