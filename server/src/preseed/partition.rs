// SPDX-License-Identifier: LGPL-3.0-only

use super::valid_disk;
use crate::disk_identity::{encoded, serial};
use crate::{php_string, php_truthy};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const ATOMIC: &str = "d-i partman-auto/method string lvm
d-i partman-auto/choose_recipe select atomic
d-i partman-auto-lvm/guided_size string max
d-i partman-lvm/device_remove_lvm boolean true
d-i partman-md/device_remove_md boolean true
d-i partman-lvm/confirm boolean true
d-i partman-lvm/confirm_nooverwrite boolean true
d-i partman/choose_partition select finish
d-i partman/confirm boolean true
d-i partman/confirm_nooverwrite boolean true";

pub(super) struct Layout {
    targets: Vec<(String, String)>,
    strict: bool,
    pub(super) firmware: &'static str,
    pub(super) directives: String,
    /// Valeur de GRUB quand l'utilisateur ne désigne aucun disque.
    pub(super) default_bootdev: String,
    /// Grappe en UEFI : la machine installée entretient elle-même une partition EFI par disque.
    pub(super) esp_per_disk: bool,
    reserved: Vec<(String, u8)>,
}

impl Layout {
    pub(super) fn new(config: &Value) -> Result<Self, &'static str> {
        let mode = config["partition_mode"].as_str().unwrap_or_default();
        match mode {
            "" | "default" => {
                let disk = config["system_disk_path"]
                    .as_str()
                    .filter(|path| valid_disk(path))
                    .ok_or("chemin du disque système absent ou invalide.")?;
                Ok(Self {
                    targets: vec![(disk.to_owned(), identity(&config["system_disk_identity"])? )],
                    strict: false,
                    firmware: "",
                    directives: ATOMIC.to_owned(),
                    default_bootdev: "default".to_owned(),
                    esp_per_disk: false,
                    reserved: Vec::new(),
                })
            }
            "custom" => Self::custom(config).ok_or(
                "plan de partition personnalisé non pris en charge ou identité du disque non vérifiée.",
            ),
            _ => Err("mode de partitionnement non pris en charge."),
        }
    }

    fn custom(config: &Value) -> Option<Self> {
        let plan: Value = serde_json::from_str(config["partition_custom_json"].as_str()?).ok()?;
        let arrays = collection(&plan["raid_arrays"])?;
        let lvm = Lvm::parse(&plan)?;
        let mut targets = Vec::new();
        let plan_targets = plan["target_disks"].as_array()?;
        let recipes = plan["disks"].as_array()?;
        if plan_targets.is_empty() || recipes.len() != plan_targets.len() {
            return None;
        }
        let multi = plan_targets.len() > 1;
        let raid_layout = !arrays.is_empty();
        let raid_lvm = raid_layout && lvm.first_group.is_some();
        if !raid_layout && multi && lvm.first_group.is_none() {
            // D-I regular mode partitions only the first matching device.
            return None;
        }
        let constraints = &config["disk_target_constraints"];
        if multi && !empty_collection(constraints) {
            return None;
        }
        for disk in plan_targets {
            let disk = disk.as_str().filter(|disk| whole_disk(disk))?;
            let proof = &plan["target_disk_identities"][disk];
            let identity = identity(proof).ok()?;
            if !constraint_matches(constraints, disk, proof)
                || targets
                    .iter()
                    .any(|(path, saved)| path == disk || *saved == identity)
            {
                return None;
            }
            targets.push((disk.to_owned(), identity));
        }

        let mut bios_partition = false;
        let mut efi_partition = false;
        let mut ids = HashSet::new();
        let mut assigned = HashSet::new();
        let mut pv_ids = HashSet::new();
        let mut raid_members = HashMap::new();
        let mut mounts = HashSet::new();
        let mut reserved = Vec::new();
        let mut segments = Vec::new();

        for recipe in recipes {
            let disk = recipe["path"].as_str()?;
            if !assigned.insert(disk) || !targets.iter().any(|(path, _)| path == disk) {
                return None;
            }
            let mut fill = false;
            let mut disk_segments = Vec::new();
            let entries = recipe["partitions"]
                .as_array()
                .filter(|entries| !entries.is_empty())?;
            for (position, entry) in entries.iter().enumerate() {
                let id = entry["id"].as_str().filter(|id| !id.is_empty())?;
                let fs = entry["fs"].as_str()?;
                if (raid_layout && !matches!(fs, "biosgrub" | "efi" | "raid-member"))
                    || (multi && !raid_layout && disk != targets[0].0 && fs != "lvm-pv")
                {
                    return None;
                }
                let uses_fill = php_truthy(&entry["fill"]);
                if !ids.insert(id) || (uses_fill && fill) {
                    return None;
                }
                fill |= uses_fill;
                let size = if uses_fill {
                    0
                } else {
                    php_string(&entry["size_mb"])
                        .parse::<u32>()
                        .ok()
                        .filter(|size| *size > 0)?
                };
                let ignore = if raid_lvm { "$lvmignore{ } " } else { "" };
                if fs == "biosgrub" {
                    if position != 0 || uses_fill || size > 4 {
                        return None;
                    }
                    bios_partition = true;
                    disk_segments.push(format!(
                        "{size} {size} {size} free {ignore}$bios_boot{{ }} method{{ biosgrub }} ."
                    ));
                    continue;
                }
                // Une par disque, en tête. Sans point de montage : D-I en refuserait deux sur
                // /boot/efi, et y monte de lui-même la première.
                if raid_layout && fs == "efi" {
                    if position != 0
                        || uses_fill
                        || entry["mount"] != "/boot/efi"
                        || !empty_collection(&entry["mount_options"])
                    {
                        return None;
                    }
                    efi_partition = true;
                    disk_segments.push(format!(
                        "{size} {size} {size} fat32 {ignore}$primary{{ }} $bootable{{ }} method{{ efi }} format{{ }} ."
                    ));
                    continue;
                }
                let filesystem = match fs {
                    "swap" => "linux-swap",
                    "efi" if !uses_fill => "fat32",
                    "ext2" | "ext3" | "ext4" | "xfs" => fs,
                    "lvm-pv" | "raid-member" => "ext4",
                    _ => return None,
                };
                let mut segment = sized_segment(uses_fill, size, filesystem);
                segment.push_str(" $primary{ }");
                match fs {
                    "lvm-pv" => {
                        let group = lvm.physical.get(id)?;
                        pv_ids.insert(id);
                        if !entry["mount"].is_null() || !empty_collection(&entry["mount_options"]) {
                            return None;
                        }
                        if multi {
                            segment.push_str(&format!(" device{{ {disk} }}"));
                        }
                        segment.push_str(&format!(
                            " $defaultignore{{ }} method{{ lvm }} vg_name{{ {group} }}"
                        ));
                    }
                    "raid-member" => {
                        if !raid_layout
                            || !entry["mount"].is_null()
                            || !empty_collection(&entry["mount_options"])
                        {
                            return None;
                        }
                        let separator = if disk.as_bytes().last()?.is_ascii_digit() {
                            "p"
                        } else {
                            ""
                        };
                        let path = format!("{disk}{separator}{}", position + 1);
                        raid_members.insert(id, (disk, path));
                        if raid_lvm {
                            segment.push_str(" $lvmignore{ }");
                        }
                        segment.push_str(" method{ raid }");
                    }
                    _ => {
                        filesystem_directives(
                            entry,
                            fs,
                            true,
                            &mut segment,
                            &mut mounts,
                            &mut reserved,
                        )?;
                        efi_partition |= fs == "efi";
                    }
                }
                segment.push_str(" .");
                disk_segments.push(segment);
            }
            if raid_layout && !segments.is_empty() {
                if disk_segments != segments {
                    return None;
                }
            } else {
                segments.extend(disk_segments);
            }
        }
        let raid = if raid_layout {
            raid_directives(arrays, &raid_members, &lvm, &mut pv_ids, &mut mounts)?
        } else {
            String::new()
        };
        if (lvm.first_group.is_some() && !mounts.contains("/boot"))
            || !lvm.physical.keys().all(|id| pv_ids.contains(id))
        {
            return None;
        }
        lvm.render_volumes(&mut segments, &mut mounts, &mut reserved)?;
        if !mounts.contains("/") || (bios_partition && efi_partition) {
            return None;
        }
        // The RAID recipe fixes physical partition numbers. GPT keeps those
        // numbers independent of the number of primary partitions.
        if raid_layout && !bios_partition && !efi_partition {
            return None;
        }
        let firmware = if efi_partition { "uefi" } else { "bios" };
        if config["review_boot_mode"]
            .as_str()
            .is_some_and(|mode| !mode.is_empty() && !mode.eq_ignore_ascii_case(firmware))
        {
            return None;
        }
        let label = if efi_partition || bios_partition {
            "gpt"
        } else {
            "msdos"
        };
        let recipe = segments.join(" \\\n      ");
        let (base_method, lvm_directives) = match lvm.first_group {
            Some(group) => ("lvm", format!(
                "d-i partman-auto-lvm/new_vg_name string {group}\nd-i partman-auto-lvm/guided_size string max\nd-i partman-lvm/device_remove_lvm boolean true\nd-i partman-lvm/confirm boolean true\nd-i partman-lvm/confirm_nooverwrite boolean true\nd-i partman-auto/purge_lvm_from_device boolean true\n"
            )),
            None => ("regular", String::new()),
        };
        let method = if arrays.is_empty() {
            base_method
        } else {
            "raid"
        };
        let disk = targets
            .iter()
            .map(|(disk, _)| disk.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let directives = format!(
            "d-i partman-auto/disk string {disk}
d-i partman/unmount_active boolean true
d-i partman-auto/method string {method}
d-i partman-partitioning/default_label string {label}
d-i partman-basicfilesystems/default_label string {label}
d-i partman/default_filesystem string ext4
{lvm_directives}{raid}d-i partman-md/device_remove_md boolean true
d-i partman-auto/expert_recipe string custom_recipe :: \\\n      {recipe}
d-i partman-auto/choose_recipe select custom_recipe
d-i partman-partitioning/confirm_write_new_label boolean true
d-i partman/choose_partition select finish
d-i partman/confirm boolean true
d-i partman/confirm_nooverwrite boolean true
d-i partman-basicfilesystems/no_swap boolean false"
        );
        Some(Self {
            targets,
            strict: multi || !arrays.is_empty(),
            firmware,
            directives,
            // En BIOS, chaque disque d'une grappe reçoit GRUB, pour démarrer quel que soit le
            // membre lu par le firmware. La garde réécrit cette liste si le noyau a renommé les
            // disques. En UEFI, les partitions EFI s'en chargent : la garde n'y met qu'un seul membre.
            default_bootdev: if raid_layout && !efi_partition {
                disk
            } else {
                "default".to_owned()
            },
            esp_per_disk: raid_layout && efi_partition,
            reserved,
        })
    }

    pub(super) fn contains_disk(&self, disk: &str) -> bool {
        self.targets.iter().any(|(path, _)| path == disk)
    }

    pub(super) fn guard_mode(&self) -> &'static str {
        if self.strict {
            "strict"
        } else {
            "remap"
        }
    }

    pub(super) fn guard_specs(&self) -> String {
        self.targets
            .iter()
            .map(|(disk, id)| format!("'{disk}:{id}'"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn reserve_blocks(&self) -> Option<String> {
        if self.reserved.is_empty() {
            return None;
        }
        let args = self
            .reserved
            .iter()
            .map(|(mount, pct)| format!("{mount}:{pct}"))
            .collect::<Vec<_>>()
            .join(" ");
        Some(format!(
            r#"in-target /bin/bash -c 'for pair in {args}; do mp="${{pair%%:*}}"; pct="${{pair##*:}}"; d=$(findmnt -n -o SOURCE "$mp" 2>/dev/null) || continue; tune2fs -m "$pct" "$d" || true; done'"#
        ))
    }
}

fn raid_directives<'a>(
    arrays: &'a [Value],
    members: &HashMap<&str, (&str, String)>,
    lvm: &Lvm<'a>,
    pvs: &mut HashSet<&'a str>,
    mounts: &mut HashSet<&'a str>,
) -> Option<String> {
    // partman-auto-raid gives a single VG its PV from the MD recipe. Explicit
    // placement across multiple VGs would require a different installer plan.
    let lvm_raid = lvm.first_group.is_some();
    if lvm_raid && (lvm.groups.len() != 1 || lvm.physical.len() != 1 || arrays.len() != 2) {
        return None;
    }
    let mut names = HashSet::new();
    let mut claimed = HashSet::new();
    let mut recipes = Vec::new();
    for array in arrays {
        let name = lvm_name(&array["name"])?;
        if members.contains_key(name) || !names.insert(name) {
            return None;
        }
        let pv = php_truthy(&array["is_pv"]);
        let mount = if pv {
            if !lvm.physical.contains_key(name)
                || !pvs.insert(name)
                || !matches!(array["mount"].as_str(), None | Some("-"))
            {
                return None;
            }
            "-"
        } else {
            let target = if lvm_raid { "/boot" } else { "/" };
            if array["mount"].as_str().is_some_and(|mount| mount != target)
                || !mounts.insert(target)
            {
                return None;
            }
            target
        };
        recipes.push(raid_array(
            array,
            members,
            &mut claimed,
            if pv { "lvm" } else { "ext4" },
            mount,
        )?);
    }
    if claimed.len() != members.len() {
        return None;
    }
    let continued = " \\\n      ";
    let recipes = recipes.join(&format!("{continued}.{continued}"));
    Some(format!("d-i partman-auto-raid/recipe string{continued}{recipes}{continued}.\nd-i partman-md/confirm boolean true\nd-i partman-md/confirm_nooverwrite boolean true\n"))
}

fn raid_array<'a>(
    array: &'a Value,
    members: &HashMap<&str, (&str, String)>,
    claimed: &mut HashSet<&'a str>,
    filesystem: &str,
    mount: &str,
) -> Option<String> {
    let level = php_string(&array["level"]);
    let minimum = match level.as_str() {
        "0" | "1" => 2,
        "5" => 3,
        "6" | "10" => 4,
        _ => return None,
    };
    let active = array["members"].as_array()?;
    let spares = collection(&array["spares"])?;
    if active.len() < minimum || (level == "0" && !spares.is_empty()) {
        return None;
    }
    let mut disks = HashSet::new();
    let mut paths = |values: &'a [Value]| -> Option<String> {
        let paths = values
            .iter()
            .map(|value| {
                let id = value.as_str()?;
                let (disk, path) = members.get(id)?;
                (disks.insert(*disk) && claimed.insert(id)).then_some(path.as_str())
            })
            .collect::<Option<Vec<_>>>()?;
        Some(paths.join("#"))
    };
    let devices = paths(active)?;
    // Debian auto-raidcfg passes the optional seventh field directly to mdadm.
    let spare_field = if spares.is_empty() {
        String::new()
    } else {
        format!(" {}", paths(spares)?)
    };
    Some(format!(
        "{level} {} {} {filesystem} {mount} {devices}{spare_field}",
        active.len(),
        spares.len()
    ))
}

struct Lvm<'a> {
    physical: HashMap<&'a str, &'a str>,
    groups: HashSet<&'a str>,
    first_group: Option<&'a str>,
    volumes: &'a [Value],
}

impl<'a> Lvm<'a> {
    fn parse(plan: &'a Value) -> Option<Self> {
        let groups = collection(&plan["vgs"])?;
        let volumes = collection(&plan["logical_volumes"])?;
        if groups.is_empty() != volumes.is_empty() {
            return None;
        }
        let mut parsed = Self {
            physical: HashMap::new(),
            groups: HashSet::new(),
            first_group: None,
            volumes,
        };
        for group in groups {
            let name = lvm_name(&group["name"])?;
            let physical = group["pvs"].as_array().filter(|ids| !ids.is_empty())?;
            if !parsed.groups.insert(name) {
                return None;
            }
            parsed.first_group.get_or_insert(name);
            for member in physical {
                let id = member.as_str().filter(|id| !id.is_empty())?;
                if parsed.physical.insert(id, name).is_some() {
                    return None;
                }
            }
        }
        Some(parsed)
    }

    fn render_volumes<'b>(
        &'b self,
        segments: &mut Vec<String>,
        mounts: &mut HashSet<&'b str>,
        reserved: &mut Vec<(String, u8)>,
    ) -> Option<()> {
        let mut ids = HashSet::new();
        let mut fills = HashSet::new();
        for lv in self.volumes {
            let group = lv["vg"].as_str().filter(|vg| self.groups.contains(vg))?;
            let name = lvm_name(&lv["name"])?;
            let fs = lv["fs"].as_str()?;
            let filesystem = match fs {
                "swap" => "linux-swap",
                "ext2" | "ext3" | "ext4" | "xfs" => fs,
                _ => return None,
            };
            let fill = php_truthy(&lv["fill"]);
            if !ids.insert((group, name)) || (fill && !fills.insert(group)) {
                return None;
            }
            let size = if fill {
                0
            } else {
                php_string(&lv["size_mb"])
                    .parse::<u32>()
                    .ok()
                    .filter(|size| *size > 0)?
            };
            let mut segment = sized_segment(fill, size, filesystem);
            segment.push_str(&format!(
                " $defaultignore{{ }} $lvmok{{ }} in_vg{{ {group} }} lv_name{{ {name} }}"
            ));
            filesystem_directives(lv, fs, false, &mut segment, mounts, reserved)?;
            segment.push_str(" .");
            segments.push(segment);
        }
        Some(())
    }
}

fn collection(value: &Value) -> Option<&[Value]> {
    if empty_collection(value) {
        Some(&[])
    } else {
        value.as_array().map(Vec::as_slice)
    }
}

fn lvm_name(value: &Value) -> Option<&str> {
    value.as_str().filter(|name| {
        !name.is_empty()
            && !name.starts_with('-')
            && name.len() <= 127
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    })
}

fn sized_segment(fill: bool, size: u32, filesystem: &str) -> String {
    if fill {
        format!("512 1000 -1 {filesystem}")
    } else {
        format!("{size} {size} {size} {filesystem}")
    }
}

fn filesystem_directives<'a>(
    entry: &'a Value,
    fs: &str,
    physical: bool,
    segment: &mut String,
    mounts: &mut HashSet<&'a str>,
    reserved: &mut Vec<(String, u8)>,
) -> Option<()> {
    if fs == "swap" {
        segment.push_str(" method{ swap } format{ }");
    } else {
        let mount = entry["mount"].as_str().filter(|mount| safe_mount(mount))?;
        if !mounts.insert(mount)
            || (fs == "efi") != (mount == "/boot/efi")
            || (!physical && mount == "/boot")
        {
            return None;
        }
        if fs == "efi" {
            segment.push_str(" $bootable{ } method{ efi } format{ }");
        } else {
            if mount == "/boot" {
                segment.push_str(" $bootable{ }");
            }
            segment.push_str(&format!(
                " method{{ format }} format{{ }} use_filesystem{{ }} filesystem{{ {fs} }}"
            ));
        }
        segment.push_str(&format!(" mountpoint{{ {mount} }}"));
        if matches!(fs, "ext2" | "ext3" | "ext4") && !entry["reserved_pct"].is_null() {
            let pct = php_string(&entry["reserved_pct"]).parse::<u8>().ok()?;
            if pct > 100 {
                return None;
            }
            reserved.push((mount.to_owned(), pct));
        }
    }
    if !entry["mount_options"].is_null() {
        for option in entry["mount_options"].as_array()? {
            let option = option.as_str()?;
            if option.is_empty() {
                continue;
            }
            if !option
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_=,.-".contains(&byte))
            {
                return None;
            }
            segment.push_str(&format!(" options/{option}{{ {option} }}"));
        }
    }
    Some(())
}

fn identity(proof: &Value) -> Result<String, &'static str> {
    serial(&proof["value"]).ok_or("identité du disque système absente ou invalide.")?;
    if proof["status"]
        .as_str()
        .is_some_and(|status| status != "valid")
    {
        return Err("identité du disque système non vérifiée.");
    }
    encoded(proof).ok_or("type d'identité du disque système non pris en charge.")
}

fn empty_collection(value: &Value) -> bool {
    value.is_null()
        || value.as_array().is_some_and(Vec::is_empty)
        || value.as_object().is_some_and(serde_json::Map::is_empty)
}

fn constraint_matches(constraints: &Value, disk: &str, proof: &Value) -> bool {
    empty_collection(constraints)
        || (proof["kind"] == "serial"
            && constraints
                .as_object()
                .is_some_and(|items| items.len() == 1)
            && serial(&constraints[disk])
                .is_some_and(|intent| serial(&proof["value"]) == Some(intent)))
}

/// Whether the generator can render a recipe before a device is chosen: disk identities are only
/// known at installation, so distinct placeholders stand in for them.
pub(crate) fn recipe_renderable(plan: &Value) -> bool {
    let identities: serde_json::Map<_, _> = plan["target_disks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, disk)| {
            let proof = serde_json::json!({"kind":"serial","value":format!("PLAN-{index}")});
            Some((disk.as_str()?.to_owned(), proof))
        })
        .collect();
    let mut plan = plan.clone();
    plan["target_disk_identities"] = Value::Object(identities);
    Layout::custom(&serde_json::json!({"partition_custom_json": plan.to_string()})).is_some()
}

pub(crate) fn whole_disk(path: &str) -> bool {
    let Some(name) = path.strip_prefix("/dev/") else {
        return false;
    };
    for prefix in ["sd", "hd", "vd", "xvd"] {
        if let Some(suffix) = name.strip_prefix(prefix) {
            return !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_lowercase());
        }
    }
    let digits = |run: &str| !run.is_empty() && run.bytes().all(|byte| byte.is_ascii_digit());
    name.strip_prefix("mmcblk").is_some_and(digits)
        || name
            .strip_prefix("nvme")
            .and_then(|tail| tail.split_once('n'))
            .is_some_and(|(controller, namespace)| digits(controller) && digits(namespace))
}

fn safe_mount(mount: &str) -> bool {
    mount.starts_with('/')
        && mount
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/_.-".contains(&byte))
        && !mount
            .split('/')
            .any(|component| matches!(component, "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset_import::validated_partition;
    use serde_json::json;

    const DISKS: [&str; 2] = ["/dev/sda", "/dev/sdb"];

    // Saving a preset, then binding its recipe to the disks of a device.
    fn preseed(recipe: &Value) -> Result<String, String> {
        let mut plan = validated_partition(recipe, &Value::Null, &Value::Null)
            .map_err(|error| error.to_string())?;
        for (disk, serial) in DISKS.iter().zip(["DEMO-A", "DEMO-B"]) {
            plan["target_disk_identities"][disk] = json!({"kind":"serial","value":serial});
        }
        let config = json!({"partition_mode":"custom","partition_custom_json":plan.to_string()});
        Layout::new(&config)
            .map(|layout| layout.directives)
            .map_err(str::to_owned)
    }

    fn mirrored(partitions: fn(&str) -> Value) -> Value {
        json!({
            "target_disks": DISKS,
            "disks": [
                {"path":DISKS[0],"partitions":partitions("a")},
                {"path":DISKS[1],"partitions":partitions("b")},
            ],
        })
    }

    fn single_disk(partitions: Value) -> Value {
        json!({"target_disks":["/dev/sda"],"disks":[{"path":"/dev/sda","partitions":partitions}]})
    }

    fn array(name: &str, partition: u8, is_pv: bool) -> Value {
        json!({"name":name,"level":1,"members":[format!("a{partition}"), format!("b{partition}")],"is_pv":is_pv})
    }

    fn raid1() -> Value {
        let mut recipe = mirrored(|disk| {
            json!([
                {"id":format!("{disk}1"),"fs":"biosgrub","size_mb":1},
                {"id":format!("{disk}2"),"fs":"raid-member","fill":true},
            ])
        });
        recipe["raid_arrays"] = json!([array("md0", 2, false)]);
        recipe
    }

    fn raid1_lvm() -> Value {
        let mut recipe = mirrored(|disk| {
            json!([
                {"id":format!("{disk}1"),"fs":"biosgrub","size_mb":1},
                {"id":format!("{disk}2"),"fs":"raid-member","size_mb":768},
                {"id":format!("{disk}3"),"fs":"raid-member","fill":true},
            ])
        });
        recipe["raid_arrays"] = json!([array("md0", 2, false), array("md1", 3, true)]);
        recipe["vgs"] = json!([{"name":"vg0","pvs":["md1"]}]);
        recipe["logical_volumes"] =
            json!([{"vg":"vg0","name":"root","fs":"ext4","mount":"/","fill":true}]);
        recipe
    }

    #[test]
    fn a_saved_raid1_recipe_produces_its_preseed() {
        let directives = preseed(&raid1()).unwrap();

        assert!(directives.contains("d-i partman-auto/method string raid"));
        assert!(directives.contains("1 2 0 ext4 / /dev/sda2#/dev/sdb2"));
    }

    #[test]
    fn a_saved_raid1_lvm_recipe_boots_from_its_own_array() {
        let directives = preseed(&raid1_lvm()).unwrap();

        assert!(directives.contains("1 2 0 ext4 /boot /dev/sda2#/dev/sdb2"));
        assert!(directives.contains("1 2 0 lvm - /dev/sda3#/dev/sdb3"));
        assert!(directives.contains("in_vg{ vg0 } lv_name{ root }"));
    }

    // The guard renames the disks in these two values only: a third one would keep a stale name.
    #[test]
    fn only_the_values_rewritten_by_the_guard_name_the_disks_of_an_array() {
        for recipe in [raid1(), raid1_lvm(), uefi(raid1()), uefi(raid1_lvm())] {
            let directives = preseed(&recipe).unwrap().replace("\\\n", " ");
            let naming_a_disk: Vec<_> = directives
                .lines()
                .filter(|line| line.contains("/dev/"))
                .map(|line| line.split_whitespace().nth(1).unwrap())
                .collect();

            assert_eq!(
                naming_a_disk,
                ["partman-auto/disk", "partman-auto-raid/recipe"]
            );
        }
    }

    #[test]
    fn the_guard_receives_the_wwid_of_every_member() {
        let mut plan = validated_partition(&raid1(), &Value::Null, &Value::Null).unwrap();
        for (index, disk) in DISKS.iter().enumerate() {
            plan["target_disk_identities"][disk] = json!({
                "kind":"wwid","source":"sysfs-wwid","value":format!("naa.{:032x}", index + 1),
            });
        }
        let config = json!({"partition_mode":"custom","partition_custom_json":plan.to_string()});
        let layout = Layout::new(&config).unwrap_or_else(|error| panic!("{error}"));

        assert_eq!(layout.guard_mode(), "strict");
        let specs = layout.guard_specs();
        assert!(specs.starts_with("'/dev/sda:wwid="), "{specs}");
        assert!(specs.contains(" '/dev/sdb:wwid="), "{specs}");
    }

    // A RAID recipe the generator cannot render must not be saved.
    #[test]
    fn saving_refuses_a_raid_recipe_that_could_not_be_installed() {
        // /boot outside any array used to be the only RAID shape that could be saved.
        let mut physical_boot = raid1_lvm();
        physical_boot["disks"][0]["partitions"][1] =
            json!({"id":"a2","fs":"ext4","mount":"/boot","size_mb":768});
        physical_boot["disks"][1]["partitions"][1] = json!({"id":"b2","fs":"swap","size_mb":768});
        physical_boot["raid_arrays"] = json!([array("md1", 3, true)]);
        let mut without_bios_partition = raid1();
        for disk in 0..2 {
            without_bios_partition["disks"][disk]["partitions"]
                .as_array_mut()
                .unwrap()
                .remove(0);
        }
        let mut asymmetric = raid1();
        asymmetric["disks"][1]["partitions"][0]["size_mb"] = json!(2);
        let mut lvm_without_boot_array = raid1();
        lvm_without_boot_array["raid_arrays"] = json!([array("md0", 2, true)]);
        lvm_without_boot_array["vgs"] = json!([{"name":"vg0","pvs":["md0"]}]);
        lvm_without_boot_array["logical_volumes"] = raid1_lvm()["logical_volumes"].clone();
        let mut boot_in_lvm = raid1_lvm();
        boot_in_lvm["logical_volumes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"vg":"vg0","name":"boot","fs":"ext4","mount":"/boot","size_mb":512}));

        for (case, recipe) in [
            ("partition physique /boot", physical_boot),
            ("sans amorçage BIOS", without_bios_partition),
            ("disques différents", asymmetric),
            ("LVM sans grappe /boot", lvm_without_boot_array),
            ("/boot dans LVM", boot_in_lvm),
        ] {
            let error = preseed(&recipe).expect_err(case);
            assert!(
                error.starts_with("Recette RAID non installable"),
                "{case} : {error}"
            );
        }
    }

    // En UEFI, chaque disque commence par sa partition EFI à la place de l’amorçage BIOS.
    fn uefi(mut recipe: Value) -> Value {
        for (disk, id) in ["a1", "b1"].iter().enumerate() {
            recipe["disks"][disk]["partitions"][0] =
                json!({"id":id,"fs":"efi","mount":"/boot/efi","size_mb":512});
        }
        recipe
    }

    // D-I reproduit la recette sur chaque disque et refuse deux montages sur /boot/efi.
    #[test]
    fn each_disk_of_a_uefi_array_gets_an_efi_partition_without_mount_point() {
        let plain = "512 512 512 fat32 $primary{ } $bootable{ } method{ efi } format{ } .";
        let lvm =
            "512 512 512 fat32 $lvmignore{ } $primary{ } $bootable{ } method{ efi } format{ } .";

        for (recipe, efi) in [(raid1(), plain), (raid1_lvm(), lvm)] {
            let directives = preseed(&uefi(recipe)).unwrap();

            assert_eq!(directives.matches(efi).count(), 1, "{directives}");
            assert!(!directives.contains("mountpoint{ /boot/efi }"));
            assert!(!directives.contains("biosgrub"));
            assert!(directives.contains("default_label string gpt"));
            assert!(directives.contains("/dev/sda2#/dev/sdb2"));
        }
    }

    #[test]
    fn saving_refuses_a_uefi_array_that_would_not_boot_from_every_disk() {
        let mut efi_on_one_disk = uefi(raid1());
        efi_on_one_disk["disks"][1]["partitions"][0] =
            json!({"id":"b1","fs":"biosgrub","size_mb":1});
        let mut efi_after_the_member = uefi(raid1());
        let mut efi_twice = uefi(raid1());
        for (disk, id) in ["a", "b"].iter().enumerate() {
            efi_after_the_member["disks"][disk]["partitions"]
                .as_array_mut()
                .unwrap()
                .reverse();
            efi_twice["disks"][disk]["partitions"]
                .as_array_mut()
                .unwrap()
                .insert(
                    1,
                    json!({"id":format!("{id}9"),"fs":"efi","mount":"/boot/efi","size_mb":512}),
                );
        }

        for (case, recipe) in [
            ("EFI sur un seul disque", efi_on_one_disk),
            ("EFI après le membre", efi_after_the_member),
            ("deux EFI par disque", efi_twice),
        ] {
            let error = preseed(&recipe).expect_err(case);
            assert!(
                error.starts_with("Recette RAID non installable"),
                "{case} : {error}"
            );
        }
    }

    // Saving a preset against the disks of a reference device.
    fn save_on(recipe: &Value, gigabytes: &[u64]) -> Result<(), String> {
        let disks: Vec<_> = ["sda", "sdb", "sdc", "sdd"]
            .iter()
            .zip(gigabytes)
            .map(|(name, size)| json!({"name":name,"size_bytes":size * 1_000_000_000}))
            .collect();
        validated_partition(recipe, &json!({"disks":disks}), &Value::Null)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    // The same RAID + LVM layout on each disk: one array for /boot, one for the volume group.
    fn raid_lvm(level: u8, disks: usize, spares: usize, root_mb: u32) -> Value {
        let ids = &["a", "b", "c", "d"][..disks];
        let targets: Vec<_> = ["/dev/sda", "/dev/sdb", "/dev/sdc", "/dev/sdd"][..disks].to_vec();
        let array = |name: &str, level: u8, partition: u8, is_pv: bool| {
            let paths: Vec<_> = ids.iter().map(|id| format!("{id}{partition}")).collect();
            let (members, spares) = paths.split_at(disks - spares);
            json!({"name":name,"level":level,"members":members,"spares":spares,"is_pv":is_pv})
        };
        json!({
            "target_disks": targets,
            "disks": targets.iter().zip(ids).map(|(path, id)| json!({"path":path,"partitions":[
                {"id":format!("{id}1"),"fs":"biosgrub","size_mb":1},
                {"id":format!("{id}2"),"fs":"raid-member","size_mb":768},
                {"id":format!("{id}3"),"fs":"raid-member","fill":true},
            ]})).collect::<Vec<_>>(),
            "raid_arrays": [array("md0", 1, 2, false), array("md1", level, 3, true)],
            "vgs": [{"name":"vg0","pvs":["md1"]}],
            "logical_volumes": [{"vg":"vg0","name":"root","fs":"ext4","mount":"/","size_mb":root_mb}],
        })
    }

    // Each 20 GB disk leaves 19 229 MB to the second array.
    #[test]
    fn logical_volumes_must_fit_the_arrays_holding_them() {
        for (level, disks, spares, fits, overflows) in [
            (0, 2, 0, 38_000, 39_000),
            (1, 2, 0, 19_000, 19_500),
            (1, 3, 1, 19_000, 19_500),
            (5, 3, 0, 38_000, 39_000),
            (6, 4, 0, 38_000, 39_000),
            (10, 4, 0, 38_000, 39_000),
        ] {
            let inventory = vec![20; disks];
            let case = format!("RAID {level}, {disks} disques dont {spares} de secours");

            let fitting = save_on(&raid_lvm(level, disks, spares, fits), &inventory);
            assert_eq!(fitting, Ok(()), "{case}");
            let error =
                save_on(&raid_lvm(level, disks, spares, overflows), &inventory).expect_err(&case);
            assert!(
                error.starts_with("Groupe LVM vg0 : ") && error.contains("Réduisez"),
                "{case} : {error}"
            );
        }
    }

    #[test]
    fn an_array_is_only_as_large_as_its_smallest_member() {
        assert!(save_on(&raid_lvm(1, 2, 0, 19_500), &[20, 40]).is_err());
        assert!(save_on(&raid_lvm(1, 2, 0, 19_500), &[40, 40]).is_ok());
        // Without a reference device the capacity is unknown.
        assert!(save_on(&raid_lvm(1, 2, 0, 500_000), &[]).is_ok());
    }

    #[test]
    fn a_physical_volume_with_no_room_left_holds_no_sized_volume() {
        let recipe = json!({
            "target_disks": ["/dev/sda"],
            "disks": [{"path":"/dev/sda","partitions":[
                {"id":"boot","fs":"ext4","mount":"/boot","size_mb":19_999},
                {"id":"pv","fs":"lvm-pv","fill":true},
            ]}],
            "vgs": [{"name":"vg0","pvs":["pv"]}],
            "logical_volumes": [{"vg":"vg0","name":"root","fs":"ext4","mount":"/","size_mb":1_000}],
        });

        assert!(save_on(&recipe, &[20]).is_err());
    }

    // D-I spans several disks only through RAID or LVM, and partitions the first one alone.
    #[test]
    fn several_disks_need_raid_or_lvm() {
        let root = json!({"id":"root","fs":"ext4","mount":"/","fill":true});
        let data = json!({"id":"data","fs":"ext4","mount":"/data","fill":true});
        let boot = json!({"id":"boot","fs":"ext4","mount":"/boot","size_mb":768});
        let two_disks = |first: Value, second: Value| {
            json!({"target_disks":DISKS,"disks":[
                {"path":DISKS[0],"partitions":first},
                {"path":DISKS[1],"partitions":second},
            ]})
        };
        let plain = two_disks(json!([boot, root]), json!([data]));
        let mut spanned = two_disks(
            json!([boot, {"id":"pv1","fs":"lvm-pv","fill":true}]),
            json!([{"id":"pv2","fs":"lvm-pv","fill":true}]),
        );
        spanned["vgs"] = json!([{"name":"vg0","pvs":["pv1","pv2"]}]);
        spanned["logical_volumes"] =
            json!([{"vg":"vg0","name":"root","fs":"ext4","mount":"/","fill":true}]);
        let mut beside_lvm = spanned.clone();
        beside_lvm["disks"][1]["partitions"] = json!([
            {"id":"pv2","fs":"lvm-pv","size_mb":1_000},
            data,
        ]);

        assert!(preseed(&spanned).is_ok());
        for (case, recipe) in [
            ("sans LVM ni RAID", plain),
            ("données hors LVM", beside_lvm),
        ] {
            let error = preseed(&recipe).expect_err(case);
            assert!(
                error.starts_with("Recette sur plusieurs disques non installable"),
                "{case} : {error}"
            );
        }
    }

    // /boot and one physical volume holding the root, as the recipe editor writes them.
    fn single_lvm() -> Value {
        let mut recipe = single_disk(json!([
            {"id":"boot","fs":"ext4","mount":"/boot","size_mb":"768"},
            {"id":"pv","fs":"lvm-pv","mount":"","mount_options":[],"size_mb":0,"fill":true},
        ]));
        recipe["vgs"] = json!([{"name":"vg0","pvs":["pv"]}]);
        recipe["logical_volumes"] = json!([
            {"vg":"vg0","name":"swap","fs":"swap","mount":"","size_mb":1_024},
            {"vg":"vg0","name":"root","fs":"ext4","mount":"/","mount_options":["noatime"],"reserved_pct":1,"fill":true},
        ]);
        recipe
    }

    #[test]
    fn saved_single_disk_recipes_produce_their_preseed() {
        let efi = single_disk(json!([
            {"id":"efi","fs":"efi","mount":"/boot/efi","size_mb":512},
            {"id":"boot","fs":"ext4","mount":"/boot","size_mb":768},
            {"id":"root","fs":"ext4","mount":"/","fill":true},
        ]));
        let bios = single_disk(json!([
            {"id":"bios","fs":"biosgrub","size_mb":1},
            {"id":"boot","fs":"ext4","mount":"/boot","size_mb":768},
            {"id":"swap","fs":"swap","size_mb":1_024},
            {"id":"root","fs":"xfs","mount":"/","fill":true},
        ]));

        for (case, recipe) in [("UEFI", efi), ("BIOS", bios), ("LVM", single_lvm())] {
            assert!(preseed(&recipe).is_ok(), "{case}");
        }
    }

    #[test]
    fn saving_refuses_a_single_disk_recipe_that_could_not_be_installed() {
        let boot = json!({"id":"boot","fs":"ext4","mount":"/boot","size_mb":768});
        let root = json!({"id":"root","fs":"ext4","mount":"/","fill":true});
        let bios = json!({"id":"bios","fs":"biosgrub","size_mb":1});
        let efi = json!({"id":"efi","fs":"efi","mount":"/boot/efi","size_mb":512});
        let with = |partition: Value| single_disk(json!([boot, root, partition]));
        let lvm = |pointer: &str, value: Value| {
            let mut recipe = single_lvm();
            *recipe.pointer_mut(pointer).unwrap() = value;
            recipe
        };
        let mut group_without_volume = single_lvm();
        group_without_volume["logical_volumes"] = json!([]);
        group_without_volume["disks"][0]["partitions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"root","fs":"ext4","mount":"/","size_mb":1_024}));
        let mut spaced_group = lvm("/vgs/0/name", json!("vg 0"));
        for volume in spaced_group["logical_volumes"].as_array_mut().unwrap() {
            volume["vg"] = json!("vg 0");
        }

        for (case, recipe) in [
            (
                "BIOS et EFI ensemble",
                single_disk(json!([bios, efi, boot, root])),
            ),
            (
                "EFI extensible",
                single_disk(json!([
                    boot,
                    {"id":"root","fs":"ext4","mount":"/","size_mb":1_024},
                    {"id":"efi","fs":"efi","mount":"/boot/efi","fill":true},
                ])),
            ),
            (
                "montage avec espace",
                with(json!({"id":"data","fs":"ext4","mount":"/srv data","size_mb":100})),
            ),
            (
                "option avec espace",
                lvm("/logical_volumes/1/mount_options", json!(["a b"])),
            ),
            ("groupe sans volume", group_without_volume),
            ("nom de groupe avec espace", spaced_group),
            (
                "nom de volume avec espace",
                lvm("/logical_volumes/1/name", json!("ma racine")),
            ),
            (
                "montage sur un volume physique",
                lvm("/disks/0/partitions/1/mount", json!("/data")),
            ),
            (
                "/boot/efi dans LVM",
                lvm(
                    "/logical_volumes/0",
                    json!({"vg":"vg0","name":"efi","fs":"ext4","mount":"/boot/efi","size_mb":512}),
                ),
            ),
        ] {
            let error = preseed(&recipe).expect_err(case);
            assert!(
                error.starts_with("Recette non installable"),
                "{case} : {error}"
            );
        }
    }

    #[test]
    fn without_raid_a_physical_boot_and_a_root_stay_required() {
        let boot = json!({"id":"boot","fs":"ext4","mount":"/boot","size_mb":768});
        let root = json!({"id":"root","fs":"ext4","mount":"/","fill":true});
        let save = |recipe: &Value| validated_partition(recipe, &Value::Null, &Value::Null);

        assert!(save(&single_disk(json!([boot, root]))).is_ok());
        assert!(save(&single_disk(json!([root]))).is_err());
        assert!(save(&single_disk(json!([boot]))).is_err());
        let mut lvm_boot = single_disk(json!([{"id":"pv","fs":"lvm-pv","fill":true}]));
        lvm_boot["vgs"] = json!([{"name":"vg0","pvs":["pv"]}]);
        lvm_boot["logical_volumes"] = json!([
            {"vg":"vg0","name":"boot","fs":"ext4","mount":"/boot","size_mb":768},
            {"vg":"vg0","name":"root","fs":"ext4","mount":"/","fill":true},
        ]);
        assert!(save(&lvm_boot).is_err());
    }
}
