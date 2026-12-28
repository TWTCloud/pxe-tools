#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Crée un dossier SQLite jetable pour l’audit de la console TWT Deploy."""

import argparse
from contextlib import closing
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import json
import os
from pathlib import Path
import secrets
import sqlite3
from uuid import NAMESPACE_OID, uuid5


REPO = Path(__file__).resolve().parents[2]
GIB = 1024**3
MIB = 1024**2
# Valeur de forme SHA-crypt fabriquée pour tester le formulaire d’installation.
# Les médias de présence associés ne peuvent démarrer aucun système.
MODEL_HASH = "$6$uiaudit$" + "A" * 86
WINDOWS_ISO = sha256(b"Synthetic Windows Server ISO for the PXE Tools UI audit").hexdigest()
WINDOWS_EDITION = f"iso:{WINDOWS_ISO}:1"
DEMO_LAST_SEEN = "2026-12-19 10:37:12"
PROXMOX_CATALOG_KEY = "proxmox_iso_catalog"
PROXMOX_IMAGES = (
    ("9.3-2", "amd64", "ready", 100),
    ("9.3-2", "arm64", "running", 61),
    ("9.3-1", "amd64", "pending", 0),
    ("9.3-1", "arm64", "failed", 17),
    ("9.2-1", "amd64", None, 0),
)

MACHINES = (
    (1, "atelier-01", "discovered"),
    (2, "atelier-02", "inventorying"),
    (3, None, "discovered"),
    (4, "atelier-04", "configured"),
    (5, "atelier-05", "installing"),
    (6, "atelier-06", "installed"),
    (7, "atelier-07", "provisioned"),
    (8, "atelier-08", "failed"),
    (9, "atelier-09", "wiping"),
    (10, "atelier-10", "wiped"),
    (11, "atelier-11", "testing"),
    (12, "atelier-12", "tested"),
    (13, None, "unknown"),
)

IMAGES = (
    # ID, système, version, série, architecture, extraction, état, progression.
    (1, "debian", "13.7.0", "trixie", "amd64", "direct", "downloaded", 100),
    (2, "debian", "12.14.0", "bookworm", "amd64", "direct", "downloading", 61),
    (3, "ubuntu", "24.04.4", "noble", "amd64", "iso_extract", "downloaded", 100),
    (4, "fedora", "44", None, "amd64", "direct", "failed", 17),
    (5, "debian", "13.7.0", "trixie", "arm64", "direct", "downloaded", 100),
)


def encoded(value):
    return json.dumps(value, ensure_ascii=False)


def mac(device_id):
    return f"02:00:00:00:00:{device_id:02x}"


def address(device_id):
    return f"192.0.2.{20 + device_id}"


def nvme_serial(device_id):
    return f"AUDIT-NVME-{device_id:02d}"


def serial_identity(serial):
    return {"kind": "serial", "value": serial, "status": "valid", "source": "sysfs"}


def partition(device_id, path, number, size, filesystem, label):
    return {
        "path": path, "number": number, "size_bytes": size, "fstype": filesystem,
        "uuid": str(uuid5(NAMESPACE_OID, f"pxe-tools-ui-audit:{device_id}:{path}:fs")),
        "partuuid": str(uuid5(NAMESPACE_OID, f"pxe-tools-ui-audit:{device_id}:{path}:partition")),
        "label": label,
    }


def inventory(device_id):
    example = device_id in (1, 3)
    disks = [
        {
            "name": "/dev/nvme0n1", "vendor": "Démo Storage", "model": "Atlas NVMe 512",
            "serial": nvme_serial(device_id), "firmware": "D1.02", "transport": "nvme",
            "rota": False, "size_bytes": 512_110_190_592, "filesystem": {},
            "metadata_collection": {"filesystem_status": "available", "mmc_status": "not_applicable"},
            "smart": {"verdict": "passed", "power_on_hours": 820, "temperature_c": 31,
                      "reallocated": 0, "pending": 0, "crc_errors": 0},
            "partitions": [
                partition(device_id, "/dev/nvme0n1p1", 1, 512 * MIB, "vfat", "Démarrage EFI"),
                partition(device_id, "/dev/nvme0n1p2", 2, 64 * GIB, "ext4", "Système Debian"),
                partition(device_id, "/dev/nvme0n1p3", 3, 400 * GIB, "ext4", "Données de démonstration"),
            ],
        },
        {
            "name": "/dev/sda", "vendor": "Démo Storage", "model": "Archive SATA 4 To",
            "serial": f"AUDIT-SATA-{device_id:02d}", "firmware": "D2.00", "transport": "sata",
            "rota": True, "size_bytes": 4_000_787_030_016, "filesystem": {},
            "metadata_collection": {"filesystem_status": "available", "mmc_status": "not_applicable"},
            "smart": {"verdict": "failed" if device_id == 8 else "passed", "power_on_hours": 4_200,
                      "temperature_c": 29, "reallocated": 3 if device_id == 8 else 0,
                      "pending": 1 if device_id == 8 else 0, "crc_errors": 0},
            "partitions": [partition(device_id, "/dev/sda1", 1, 3_900_000_000_000, "ext4", "Sauvegardes")],
        },
    ]
    if example:
        disks.append({
            "name": "/dev/mmcblk0", "vendor": "n/a", "model": "EMMC64", "serial": f"AUDIT-MMC-{device_id:02d}",
            "firmware": "n/a", "transport": "mmc", "rota": False, "size_bytes": 64_000_000_000,
            "smart": {}, "filesystem": {},
            "metadata_collection": {"filesystem_status": "available", "mmc_status": "available"},
            "partitions": [partition(device_id, "/dev/mmcblk0p1", 1, 16 * GIB, "ext4", "Secours local")],
            "mmc": {
                "type": "MMC", "name": "EMMC64",
                "cid": uuid5(NAMESPACE_OID, f"pxe-tools-ui-audit:{device_id}:cid").hex,
                "csd": uuid5(NAMESPACE_OID, f"pxe-tools-ui-audit:{device_id}:csd").hex,
                "manfid": "0x15", "oemid": "0x0100", "date": "12/2026", "fwrev": "0x3",
                "life_time": "0x02 0x03", "pre_eol_info": "0x01",
                "hardware_regions": [
                    {"name": f"mmcblk0{suffix}", "path": f"/dev/mmcblk0{suffix}",
                     "parent_path": "/dev/mmcblk0", "size_bytes": 4 * MIB, "force_ro": 1}
                    for suffix in ("boot0", "boot1", "rpmb")
                ],
            },
        })

    return {
        "discovery_ip": address(device_id),
        "boot_mac": mac(device_id),
        "inventory": {
            "vendor": "Atelier Démo", "product": "Nœud A200" if example else "Nœud B300",
            "serial": f"AUDIT-SYSTEM-{device_id:02d}", "board_vendor": "Atelier Démo",
            "board_name": "Default string" if example else "Carte B3",
            "cpu_model": "Atelier Demo 8-Core", "cpu_arch": "aarch64" if device_id == 12 else "x86_64",
            "cpu_cores": 8, "cpu_sockets": 1, "cpu_current_mhz": 2300, "cpu_max_mhz": 3600,
            "cpu_virt": True, "boot_mode": "UEFI", "bios_vendor": "Atelier Démo", "bios_version": "2.03",
            "secure_boot": False, "tpm_present": True, "tpm_version": "2.0",
            "kernel": "6.12.0-demo", "memory_kb": 32 * 1024**2,
        },
        "memory_modules": [
            {"locator": f"DIMM_{slot}", "size_mb": 16384, "type": "DDR4", "speed_mts": 3200,
             "configured_speed_mts": 2933, "form_factor": "DIMM", "manufacturer": "Démo Memory",
             "part_number": "AUDIT-DDR4-16", "serial": f"AUDIT-RAM-{device_id:02d}-{slot}"}
            for slot in ("A1", "B1")
        ],
        "interfaces": [{
            "name": "eth0", "type": "ethernet", "mac": mac(device_id), "ipv4": [f"{address(device_id)}/24"],
            "ipv6": [], "driver": "igb", "pci_vendor_id": "0x8086", "pci_device_id": "0x1533",
            "speed_mbps": 1000, "link": "up", "mtu": 1500,
        }],
        "gpus": [{"slot": "0000:03:00.0", "vendor": "Atelier Démo", "model": "Affichage intégré"}],
        "display_probe": {"connectors": [{"connector": "HDMI-A-1", "status": "connected",
                                          "first_mode": "1920x1080", "modes_count": 4, "edid_bytes": 128}]},
        "usb_devices": [{"class": "Mass Storage", "vid": "ffff", "pid": "f001", "vendor_name": "Atelier Démo",
                         "product_name": "Lecteur de service", "serial": f"AUDIT-USB-{device_id:02d}", "speed_mbps": 480}],
        "disks": disks,
    }


def seed_models_and_machines(db, at):
    db.executemany(
        """INSERT INTO presets(id,name,description,distro,variant,codename,version_full,
                               admin_user_login,admin_user_pwhash,admin_user_fullname)
           VALUES(?,?,?,?,?,?,?,?,?,'Compte de démonstration')""",
        [
            (1, "Debian 13 · Standard", "Modèle guidé pour l’atelier fictif.",
             "debian", "debian", "trixie", "13.7.0", "audit", MODEL_HASH),
            (2, "Debian 13 · Partitionnement", "Modèle avec référence matérielle.",
             "debian", "debian", "trixie", "13.7.0", "audit", MODEL_HASH),
            (3, "Debian 12 · Minimal", "Modèle épinglé à une image en cours de transfert.",
             "debian", "debian", "bookworm", "12.14.0", "audit", MODEL_HASH),
            (4, "Ubuntu 24.04 · Atelier", "Modèle Ubuntu Server de démonstration.",
             "ubuntu", "netboot", "noble", "24.04.4", "audit", MODEL_HASH),
            (5, "Windows Server 2025 · Évaluation", "Édition simulée avec un média non amorçable.",
             "windows", "netboot", None, WINDOWS_EDITION, "", None),
        ],
    )
    for device_id, hostname, status in MACHINES:
        hardware = None
        arch = None
        if status not in ("unknown", "inventorying"):
            hardware = encoded(inventory(device_id))
            arch = "arm64" if device_id == 12 else "amd64"
        domain = "atelier.invalid" if hostname else None
        active_model = None
        install_config = None
        if device_id in (4, 5, 6, 7, 8):
            active_model = 1
            install_config = encoded({
                "distro": "debian", "codename": "trixie", "version_full": "13.7.0",
                "hostname": hostname, "domain": domain, "network_mode": "dhcp",
                "partition_mode": "default", "system_disk_path": "/dev/nvme0n1",
                "system_disk_identity": serial_identity(nvme_serial(device_id)),
                "admin_user_login": "audit", "admin_user_fullname": "Compte de démonstration",
                "admin_user_pwhash": MODEL_HASH,
                "_previous": {"status": "discovered", "hostname": hostname, "preset_id": None,
                              "local_boot_source": "none", "config": None},
            })
        notes = None
        if device_id in (1, 3):
            notes = "Poste de démonstration. Le disque SATA sert aux exercices de stockage."
        last_seen = None if status == "unknown" else at(-4)
        if device_id == 1:
            last_seen = DEMO_LAST_SEEN
        db.execute(
            """INSERT INTO machines(id,mac,hostname,status,domain,preset_id,install_config_json,
                                     inventory_json,notes,last_seen_at,local_boot_source,boot_arch,created_at)
               VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (device_id, mac(device_id), hostname, status, domain, active_model, install_config, hardware,
             notes, last_seen,
             "pxe" if status in ("installed", "provisioned") else "none", arch, at(-180)),
        )
    plan = {"target_disks": ["/dev/nvme0n1"], "disks": [{"path": "/dev/nvme0n1", "partitions": [
        {"id": "efi", "fs": "efi", "mount": "/boot/efi", "size_mb": 512},
        {"id": "system", "fs": "ext4", "mount": "/", "fill": True},
    ]}]}
    db.execute("""UPDATE presets SET based_on_machine_id=1,partition_mode='custom',partition_custom_json=?
                  WHERE id=2""", (encoded(plan),))


def seed_operations(db, at, fixture_repo):
    actions = (
        (2, 2, "discovery", "running", 0), (3, 3, "discovery", "success", 0),
        (4, 4, "install_only", "pending", 0), (5, 5, "install_only", "running", 4),
        (6, 6, "install_only", "success", 7), (7, 7, "install_only", "success", 9),
        (8, 8, "install_only", "failed", 4), (9, 9, "wipe_only", "running", 4),
        (10, 10, "wipe_only", "success", 6), (11, 11, "disktest", "running", 3),
        (12, 12, "disktest", "success", 5), (13, 3, "disktest", "success", 5),
        (14, 1, "install_only", "cancelled", 0),
    )
    catalog = json.loads((fixture_repo / "server/src/checkpoints.json").read_text(encoding="utf-8"))
    for action_id, device_id, kind, status, step_count in actions:
        ended = at(-7) if status in ("success", "failed", "cancelled") else None
        db.execute(
            """INSERT INTO actions(id,machine_id,type,status,token,created_by,created_at,ended_at)
               VALUES(?,?,?,?,?,'audit',?,?)""",
            (action_id, device_id, kind, status, secrets.token_hex(32), at(-20), ended),
        )
        for offset, step in enumerate(catalog[kind][:step_count]):
            db.execute(
                """INSERT INTO machine_events(machine_id,level,message,checkpoint,action_id,created_at)
                   VALUES(?,'info',?,?,?,?)""",
                (device_id, step["label"], step["code"], action_id, at(-18 + offset)),
            )

    db.executemany(
        """INSERT INTO discoveries(id,machine_id,started_at,ended_at,discovery_status,last_phase,
                                    ip_addr,inventory_snapshot_json,action_id)
           VALUES(?,?,?,?,?,?,?,?,?)""",
        [(2, 2, at(-3), None, "running", "started", address(2), None, 2),
         (3, 3, at(-20), at(-7), "success", "started", address(3), encoded(inventory(3)), 3)],
    )
    for device_id, status, log in (
        (5, "in_progress", "08:11 Installeur lancé\n08:13 Écriture sur le disque cible\n"),
        (6, "success", "Installation Debian terminée dans la simulation.\n"),
        (7, "success", "Installation et configuration terminées dans la simulation.\n"),
        (8, "failed", "Échec fictif : table de partitions illisible sur le disque cible.\n"),
    ):
        db.execute(
            """INSERT INTO installations(id,machine_id,started_at,ended_at,install_status,
                                          install_log,ansible_status,ansible_log,action_id)
               VALUES(?,?,?,?,?,?,?,?,?)""",
            (device_id, device_id, at(-16), None if status == "in_progress" else at(-7),
             status, log, "success" if device_id == 7 else None,
             "Configuration de démonstration terminée.\n" if device_id == 7 else None, device_id),
        )
        completed_phases = ["preseed-loaded", "network-configured", "disk-guard", "mirror-fetched"]
        if status == "success":
            completed_phases.extend(("partman-start", "partman-done", "base-install-start", "base-install-done",
                                     "apt-setup", "tasksel", "bootloader", "late-command"))
        db.executemany(
            """INSERT INTO task_phases(task_type,task_id,phase_key,status,started_at,ended_at,message)
               VALUES('install',?,?,?,?,?,?)""",
            [(device_id, phase, "success", at(-16), at(-15), None) for phase in completed_phases] +
            [(device_id, "finished" if status == "success" else "partman-start",
              "running" if status == "in_progress" else status, at(-14),
              None if status == "in_progress" else at(-7), log.splitlines()[-1])],
        )
    db.execute("""INSERT INTO machine_events(machine_id,level,message,action_id,created_at)
                  VALUES(8,'error','Table de partitions illisible sur le disque cible.',8,?)""", (at(-7),))
    db.executemany(
        """INSERT INTO wipes(id,machine_id,disks_json,wipe_mode,wipe_status,post_action,started_at,ended_at,log,action_id)
           VALUES(?,?,'["/dev/sda"]',?,?,'poweroff',?,?,?,?)""",
        [(9, 9, "full", "running", at(-15), None, "Effacement fictif du disque SATA : 38 %", 9),
         (10, 10, "partial", "success", at(-15), at(-7), "Signatures effacées dans la simulation.", 10)],
    )
    db.executemany(
        """INSERT INTO task_phases(task_type,task_id,phase_key,status,started_at,ended_at,message)
           VALUES('wipe',?,?,?,?,?,?)""",
        [(9, "preseed-loaded", "success", at(-15), at(-14), None),
         (9, "disks-detected", "success", at(-14), at(-13), None),
         (9, "wiping", "running", at(-13), None, "Effacement fictif du disque SATA : 38 %")],
    )
    for test_id, device_id, status in ((11, 11, "running"), (12, 12, "success"), (13, 3, "success")):
        seed_diagnostic(db, at, test_id, device_id, status)
    boot_sessions = [
        (1, None, "discovery", "localboot", "2026-12-19 10:22:00", "2026-12-19 10:22:06"),
        (1, None, "discovery", "discovery", "2026-12-19 10:37:00", "2026-12-19 10:37:08"),
        (3, 3, "discovery", "discovery", at(-18), at(-17)),
        (5, 5, "install", "install", at(-18), at(-17)),
        (9, 9, "wipe", "wipe", at(-18), at(-17)),
    ]
    db.executemany(
        """INSERT INTO boot_sessions(machine_id,action_id,mac,default_menu,selected_menu,token,client_ip,served_at,selected_at)
           VALUES(?,?,?,?,?,?,?,?,?)""",
        [(device_id, action_id, mac(device_id), default, selected, secrets.token_hex(32),
          address(device_id), served_at, selected_at)
         for device_id, action_id, default, selected, served_at, selected_at in boot_sessions],
    )
    db.executemany(
        "INSERT INTO machine_events(machine_id,level,message,created_at) VALUES(1,'info',?,?)",
        [("Démarrage local sélectionné", "2026-12-19 10:22:06"),
         ("Menu GRUB servi", "2026-12-19 10:37:00"),
         ("Entrée d’inventaire sélectionnée", "2026-12-19 10:37:08"),
         ("Inventaire matériel reçu", DEMO_LAST_SEEN)],
    )


def seed_diagnostic(db, at, test_id, device_id, status):
    path = "/dev/nvme0n1"
    serial = nvme_serial(device_id)
    job = {"disk": path, "mode": "smart_short", "identity": serial_identity(serial)}
    result = {"disk": path, "mode": "smart_short", "serial": serial, "verdict": "passed",
              "duration_s": 120, "completed_at": at(-7),
              "evidence": {"schema": 1, "tool": "smartctl", "type": "short", "status": "completed",
                           "start_exit_code": 0, "new_entry": True, "passed": True}}
    running = status == "running"
    progress = {path: {"mode": "smart_short", "phase": "smart", "pct": 72, "elapsed_s": 86,
                       "eta_s": 34, "updated_at": at(-1)}}
    db.execute(
        """INSERT INTO disk_tests(id,machine_id,jobs_json,job_status,started_at,ended_at,
                                  log,results_json,progress_json,action_id)
           VALUES(?,?,?,?,?,?,?,?,?,?)""",
        (test_id, device_id, encoded([job]), status, at(-9), None if running else at(-7),
         "Journal SMART synthétique.", None if running else encoded([result]), encoded(progress) if running else None, test_id),
    )
    smart = encoded({"serial_number": serial, "rotation_rate": 0, "smart_status": {"passed": True},
                     "temperature": {"current": 31}, "power_on_time": {"hours": 820}})
    db.executemany(
        """INSERT INTO disk_smart_snapshots(machine_id,test_id,serial,device,phase,smart_json,created_at)
           VALUES(?,?,?,?,?,?,?)""",
        [(device_id, test_id, serial, path, phase, smart, at(offset))
         for phase, offset in ([("before", -9)] if running else [("before", -9), ("after", -7)])],
    )


def seed_images_and_jobs(db, http_root, at):
    for image_id, distro, version, series, arch, method, status, progress in IMAGES:
        major = int(version.split(".", 1)[0])
        db.execute(
            """INSERT INTO os_images(id,distro,version,version_full,codename,arch,extract_method,enabled,status,
                                      progress_percent,major,channel,downloaded_at,size_bytes,error_msg)
               VALUES(?,?,?,?,?,?,?,1,?,?,?,'stable',?,?,?)""",
            (image_id, distro, version, version, series, arch, method, status, progress, major,
             at(-100) if status == "downloaded" else None, 128 * MIB if status == "downloaded" else None,
             "Contrôle d’intégrité simulé en échec" if status == "failed" else None),
        )
        db.execute(
            """INSERT INTO catalog_entries(distro,codename,major,version_full,channel,arch,extract_method,
                                           kernel_url,initrd_url,iso_url,discovered_at)
               VALUES(?,?,?,?,'stable',?,?,?,?,?,?)""",
            (distro, series, major, version, arch, method,
             "https://media.atelier.invalid/linux" if method == "direct" else None,
             "https://media.atelier.invalid/initrd.gz" if method == "direct" else None,
             "https://media.atelier.invalid/source.iso" if method == "iso_extract" else None, at(-105)),
        )
        if status != "downloaded":
            continue
        image_dir = http_root / "netboot" / distro / version / arch
        image_dir.mkdir(parents=True)
        names = ("linux", "initrd.gz", "source.iso") if method == "iso_extract" else ("linux", "initrd.gz")
        for name in names:
            (image_dir / name).write_bytes(b"Non-bootable UI audit fixture.\n")
    db.executemany(
        """INSERT INTO init_jobs(id,job_type,status,progress_percent,message,log,started_at,ended_at,updated_at,created_at)
           VALUES(?,?,?,?,?,?,?,?,?,?)""",
        [(1, "bootstrap:refresh_catalog_v2", "success", 100, "Catalogue fictif actualisé", "5 entrées synthétiques.",
          at(-105), at(-104), at(-104), at(-106)),
         (2, "bootstrap:download_images", "running", 61, "Téléchargement simulé", "Transfert fictif à 61 %.",
          at(-10), None, at(-1), at(-12)),
         (3, "bootstrap:download_images", "failed", 17, "Contrôle d’intégrité en échec", "Erreur fictive du média Fedora.",
          at(-22), at(-20), at(-20), at(-24)),
         (4, "machine:reboot:7", "success", 100, "Redémarrage demandé", "Commande simulée sans appareil réel.",
          at(-4), at(-3), at(-3), at(-5))],
    )


def seed_windows_media(http_root):
    directory = http_root / "media" / "windows" / WINDOWS_ISO
    directory.mkdir(parents=True)
    manifest = {
        "iso_sha256": WINDOWS_ISO,
        "arch": "amd64",
        "editions": [{"index": 1, "id": "ServerStandardEval", "label": "Windows Server 2025 Standard (évaluation fictive)"}],
        "install_image": "install.wim",
    }
    for filename, field in (("install.wim", "install"), ("boot.wim", "boot"), ("wimboot", "wimboot")):
        data = f"Non-bootable UI audit fixture: {filename}\n".encode("ascii")
        (directory / filename).write_bytes(data)
        manifest[f"{field}_size"] = len(data)
        if field in ("install", "boot"):
            manifest[f"{field}_sha256"] = sha256(data).hexdigest()
    (directory / "media.json").write_text(encoded(manifest) + "\n", encoding="utf-8")


def proxmox_iso(version, arch):
    digest = sha256(f"ISO Proxmox fictive {version} {arch}".encode()).hexdigest()
    return {"version": version, "arch": arch, "sha256": digest}


def seed_proxmox_catalog(db, *, checked, unavailable, include_incompatible=False):
    images = [proxmox_iso(version, arch) for version, arch, _, _ in PROXMOX_IMAGES] if checked else []
    if checked and include_incompatible:
        images.append(proxmox_iso("8.4-1", "amd64"))
    snapshot = {"images": images, "checked": checked, "unavailable": unavailable}
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        (PROXMOX_CATALOG_KEY, encoded(snapshot)),
    )


def seed_proxmox_preparations(db, http_root):
    for version, arch, status, progress in PROXMOX_IMAGES:
        if status is None:
            continue
        if status == "ready":
            directory = http_root / "netboot" / "proxmox" / version / arch
            directory.mkdir(parents=True)
            for name in ("linux", "initrd.gz", "source.iso"):
                (directory / name).write_bytes(b"Non-bootable UI audit fixture.\n")
            continue
        job = db.execute(
            """INSERT INTO init_jobs(job_type,status,progress_percent,message,updated_at)
               VALUES('media:prepare',?,?,?,CURRENT_TIMESTAMP)""",
            (status, progress, "Préparation Proxmox VE simulée"),
        ).lastrowid
        request = {
            "kind": "proxmox", "source": arch, "proxmox_version": version, "remote": False,
            "sha256": proxmox_iso(version, arch)["sha256"], "profile": f"192.0.2.1:8443:{'a' * 64}",
        }
        db.execute(
            "INSERT INTO settings(key,value) VALUES(?,?)",
            (f"media_import_request_{job}", encoded(request)),
        )


def create_fixture(directory, empty, fixture_repo=REPO):
    # mkdir sans exist_ok refuse chaque chemin existant, y compris les liens symboliques.
    # La connexion SQLite ne peut ouvrir qu’un fichier à l’intérieur de ce nouveau dossier privé.
    directory.mkdir(mode=0o700)
    directory = directory.resolve(strict=True)
    database = directory / "pxe-tools.sqlite"
    http_root = directory / "http"
    http_root.mkdir()
    anchor = datetime.now(timezone.utc).replace(second=0, microsecond=0)

    def at(minutes):
        return (anchor + timedelta(minutes=minutes)).strftime("%Y-%m-%d %H:%M:%S")

    with closing(sqlite3.connect(database)) as db, db:
        database.chmod(0o600)
        epoch = os.environ.get("PXE_UI_AUDIT_EPOCH")
        if epoch is not None:
            sqlite_epoch, = db.execute("SELECT unixepoch('now')").fetchone()
            if sqlite_epoch != int(epoch) or int(anchor.timestamp()) != int(epoch):
                raise RuntimeError("L’horloge de la fixture n’est pas à l’instant demandé.")
        db.executescript((fixture_repo / "app/db/schema.sqlite.sql").read_text(encoding="utf-8"))
        db.execute("PRAGMA journal_mode = WAL")
        db.executemany(
            "INSERT INTO settings(key,value) VALUES(?,?)",
            [("db_init_done", "1"), ("admin_created", "0"), ("wizard_completed", "0"),
             ("pxe_enabled", "off"), ("dhcp_proxy_enabled", "off"), ("rust_setup_pending", "1")],
        )
        if not empty:
            # L’état prêt sert à afficher les réglages. La fixture ne configure aucun dépôt.
            db.executemany(
                "INSERT INTO settings(key,value) VALUES(?,?)",
                [("ansible_enabled", "on"),
                 ("ansible_runtime_status", encoded({"state": "ready", "checked_at": int(anchor.timestamp())}))],
            )
            seed_models_and_machines(db, at)
            seed_operations(db, at, fixture_repo)
            seed_images_and_jobs(db, http_root, at)
            seed_windows_media(http_root)
        if db.execute("PRAGMA foreign_key_check").fetchone():
            raise RuntimeError("Des relations SQLite sont invalides dans la base de démonstration.")
    config = directory / "db.conf"
    config.write_text(encoded({"driver": "sqlite", "path": str(database)}) + "\n", encoding="utf-8")
    config.chmod(0o600)
    return config


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="nouveau dossier, à créer dans un parent existant")
    parser.add_argument("--empty", action="store_true", help="créer le schéma sans appareils, images ni opérations")
    parser.add_argument("--fixture-repo", type=Path, default=REPO,
                        help="arbre source du binaire pour le schéma SQLite et les jalons")
    args = parser.parse_args()
    try:
        config = create_fixture(args.directory, args.empty, args.fixture_repo.resolve(strict=True))
    except FileExistsError:
        parser.exit(1, f"Le chemin existe déjà : {args.directory}\n")
    print(config)


if __name__ == "__main__":
    main()
