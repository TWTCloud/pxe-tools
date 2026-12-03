# SPDX-License-Identifier: LGPL-3.0-only
"""Native guest side of the isolated Rust PXE fixture."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import subprocess
import sys
import time

DATA = Path("/var/lib/pxe-tools")
CONF = Path("/etc/pxe-tools")
APP = Path(os.environ.get("PXE_APP_DIR", "/usr/lib/pxe-tools/app"))
HTTP = Path("/var/lib/pxe-tools-http")
TFTP = Path(os.environ.get("TFTP_ROOT", "/var/lib/pxe-tools-tftp"))
UNIT = Path("/etc/systemd/system")
DATABASE = DATA / "chosen.sqlite"
STALE = DATA / "stale.sqlite"
PXE_IP = "192.0.2.1"
MIRROR_IP = os.environ.get("PXE_FIXTURE_MIRROR_IP", PXE_IP)
CLIENT = "192.0.2.100"
NGINX_LOG = Path(os.environ.get("PXE_FIXTURE_NGINX_LOG", "/var/lib/pxe-tools-native/log/nginx-access.log"))
MAC = "02:00:00:00:00:01"
SERIAL = "PXE-TEST-ONE"
INSTALL_MENU = TFTP / "pxelinux.cfg" / ("01-" + MAC.replace(":", "-"))
DIRECT_HTTP = os.environ.get("PXE_RUST_DIRECT_HTTP") == "1"
SECURE_BOOT = os.environ.get("PXE_FIXTURE_SECURE_BOOT") == "1"
EXPECTED_ARCH = "aarch64" if os.environ.get("PXE_FIXTURE_CLIENT_ARCH") == "arm64" else "x86_64"
RAID_LEVEL = int(os.environ.get("PXE_FIXTURE_RAID_LEVEL", "0"))
RAID_LVM = os.environ.get("PXE_FIXTURE_RAID_LVM") == "1"
RAID_DISKS = {0: {}, 1: {"vda":"ONE", "vdb":"TWO"}, 5: {"vda":"ONE", "vdb":"TWO", "vdc":"THREE"}}[RAID_LEVEL]
USE_WORKER_QUEUE = os.environ.get("PXE_FIXTURE_USE_WORKER") == "1"
PROVISION = os.environ.get("PXE_FIXTURE_PROVISION") == "1"
PLAYBOOK = "verify-install"
PLAYBOOK_VARS = {"fixture_stage": "after-first-boot"}


def create_db(path, schema, settings):
    with closing(sqlite3.connect(path)) as db, db:
        db.executescript(schema)
        db.execute("PRAGMA journal_mode=WAL")
        db.executemany("INSERT INTO settings(key,value) VALUES(?,?)", settings.items())
    path.chmod(0o660)


def seed(root):
    if DATA.exists() or CONF.exists():
        raise RuntimeError("The native fixture requires a fresh system")
    DATA.mkdir(mode=0o755)
    CONF.mkdir(mode=0o750)
    (CONF / "db.conf").write_text(json.dumps({"driver": "sqlite", "path": str(DATABASE)}))
    (CONF / "db.conf").chmod(0o640)
    with (CONF / "master.key").open("xb") as key:
        key.write(os.urandom(32))
    (CONF / "master.key").chmod(0o600)
    schema = (root / "schema.sqlite.sql").read_text()
    create_db(DATABASE, schema, {
        "pxe_ip": PXE_IP, "pxe_subnet": "192.0.2.0/24", "pxe_interface": "br-pxetest",
        "pxe_enabled": "on", "dhcp_proxy_enabled": "on", "dhcp_proxy_network": "192.0.2.0",
        "dhcp_proxy_netmask": "255.255.255.0", "https_enabled": "off",
        "wizard_completed": "1", "db_init_done": "1", "admin_created": "1",
        "init_completed": "1", "ansible_enabled": "off", "catalog_auto_refresh_enabled": "off",
    })
    with closing(sqlite3.connect(DATABASE)) as db, db:
        db.execute("""INSERT INTO os_images (distro,version,arch,codename,version_full,enabled,status)
                      VALUES ('debian','13.0','amd64','trixie','13.0',1,'downloaded')""")
    create_db(STALE, schema, {"pxe_ip": "198.51.100.1", "pxe_subnet": "198.51.100.0/24",
                              "pxe_interface": "fixture-stale", "fixture_marker": "preserved"})
    with closing(sqlite3.connect(STALE)) as db, db:
        db.execute("INSERT INTO machines(mac,status) VALUES(?,'wiping')", (MAC,))


def wire(root):
    binary = "/usr/local/libexec/pxe-tools-rust-lab"
    (UNIT / "pxe-tools-rust-lab.service").write_text(f"""[Unit]
Description=PXE Tools Rust backend for the native disposable fixture
Requires=pxe-tools-init.service
After=pxe-tools-init.service
[Service]
User=www-data
Group=www-data
RuntimeDirectory=pxe-tools-rust-lab
RuntimeDirectoryMode=0700
Environment=PXE_DB_PATH={STALE}
ExecStart=/bin/sh -ec 'exec {binary} "$(/usr/bin/python3 {APP}/database_selection.py)" /run/pxe-tools-rust-lab/http.sock'
""")
    original = Path("/usr/lib/systemd/system/pxe-tools-pxe-http.service")
    native = original.read_text()
    for key in ("Requires=", "After="):
        old = f"{key}pxe-tools-php.service pxe-tools-init.service"
        if native.count(old) != 1:
            raise RuntimeError("PXE HTTP unit no longer matches the expected dependency graph")
        native = native.replace(old, f"{key}pxe-tools-rust-lab.service pxe-tools-init.service")
    (UNIT / original.name).write_text(native)
    boot_dir = HTTP / "netboot/debian/13.0/amd64"
    boot_dir.mkdir(parents=True, exist_ok=True)
    for item in ("linux", "initrd.gz"):
        subprocess.run(["install", "-m", "0644", str(root / item), str(boot_dir / item)], check=True)
    env = Path("/usr/lib/pxe-tools/native/default.env")
    opts = ('language=en country=US locale=en_US.UTF-8 keymap=us console=ttyS0,115200n8 '
            'net.ifnames=0 ipv6.disable=1 netcfg/no_default_route=true netcfg/get_nameservers=192.0.2.2')
    env.write_text(env.read_text().replace(f"PXE_DB_PATH={DATA}/pxe-tools.sqlite", f"PXE_DB_PATH={STALE}")
                   + f'\nKERNEL_OPTS="{opts}"\n')
    template = Path("/opt/pxe-tools/templates/discovery-preseed.cfg.j2")
    text = template.read_text()
    for before, after in [
        ("fr_FR.UTF-8", "en_US.UTF-8"), ("xkb-keymap select fr", "xkb-keymap select us"),
        ("debian-installer/language string fr", "debian-installer/language string en"),
        ("debian-installer/country string FR", "debian-installer/country string US"),
        ("mirror/http/hostname string deb.debian.org", f"mirror/http/hostname string {PXE_IP}"),
        ("clock-setup/ntp boolean true", "clock-setup/ntp boolean false"),
    ]:
        if text.count(before) != 1:
            raise RuntimeError("Unexpected discovery fixture template")
        text = text.replace(before, after)
    template.write_text(text + "\nd-i mirror/udeb/suite string trixie\n")


def assert_php_stopped():
    for proc in Path("/proc").iterdir():
        if proc.name.isdecimal():
            try:
                name = (proc / "comm").read_text().strip()
            except (FileNotFoundError, ProcessLookupError):
                continue
            if name.startswith("php-fpm"):
                raise RuntimeError("PHP-FPM started in the native PXE fixture")
    if os.environ.get("PXE_SERVICE_MANAGER") == "s6":
        return
    for name in ("php8.4-fpm.service", "pxe-tools-php.service"):
        state = subprocess.check_output(
            ["systemctl", "show", "--property=UnitFileState,ActiveState", name], text=True
        ).splitlines()
        if set(state) != {"UnitFileState=masked", "ActiveState=inactive"}:
            raise RuntimeError(f"PHP-FPM unit not masked and inactive: {state}")


def wait_for(query, timeout, description):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        assert_php_stopped()
        result = query()
        if result:
            return result
        time.sleep(1)
    raise RuntimeError("Timed out: " + description)


def inventory():
    with closing(sqlite3.connect(DATABASE)) as db:
        return db.execute("SELECT id,inventory_json FROM machines WHERE mac=? AND status='discovered'", (MAC,)).fetchone()


def schedule_through_console(db, machine, config):
    with db:
        model = db.execute(
            """INSERT INTO presets(name,distro,codename,version_full,partition_mode,partition_custom_json,
               admin_user_login,admin_user_pwhash,admin_user_pubkeys,advanced_config_json,domain,ansible_role)
               VALUES('Fixture RAID','debian','trixie','13.0',?1,?2,?3,?4,?5,?6,'example.test','base')""",
            (config["partition_mode"], config.get("partition_custom_json"), config["admin_user_login"],
             config["admin_user_pwhash"], config["admin_user_pubkeys"], json.dumps(config["advanced"])),
        ).lastrowid
        image, = db.execute("SELECT id FROM os_images WHERE distro='debian' AND version_full='13.0' AND arch='amd64'").fetchone()

    def submit(path, fields, expected):
        encoded = [arg for field, value in fields.items() for arg in ("--data-urlencode", f"{field}={value}")]
        response = subprocess.check_output(
            ["curl", "--silent", "--show-error", "--max-time", "20", "--cacert", "/fixture-data/rust-cert.pem",
             "--header", f"Origin: https://{PXE_IP}",
             "--user", "fixture-admin:fixture-login-password", "--write-out", "\n%{http_code}\n%header{location}",
             *encoded, f"https://{PXE_IP}{path}"], text=True,
        )
        body, status, location = response.rsplit("\n", 2)
        if status != str(expected):
            raise RuntimeError(f"The Debian deployment form {path} returned HTTP {status}")
        return body, location

    target = f"/admin/inventaire/{machine}/install"
    form = {"preset": model, "image": image, "hostname": "pxe-fixture", "ansible_mode": "override",
            "ansible_role": PLAYBOOK, "ansible_extra_vars": json.dumps(PLAYBOOK_VARS)}
    preview, _ = submit(target + "-preview", form, 200)
    review = re.search(r'name="review" value="([a-f0-9]{64})"', preview)
    if review is None or PLAYBOOK not in preview:
        raise RuntimeError("The review did not include the selected playbook and confirmation")
    _, location = submit(target + "/advanced", {**form, "review": review[1], "confirm": "yes"}, 303)
    action = re.fullmatch(r"/tasks/([0-9]+)", location.strip())
    if not action:
        raise RuntimeError(f"The deployment did not redirect to the scheduled task: {location!r}")
    raw, = db.execute("SELECT install_config_json FROM machines WHERE id=?", (machine,)).fetchone()
    snapshot = json.loads(raw)
    if (snapshot["ansible_role"] != PLAYBOOK or json.loads(snapshot["ansible_extra_vars"]) != PLAYBOOK_VARS
            or db.execute("SELECT ansible_role FROM presets WHERE id=?", (model,)).fetchone() != ("base",)):
        raise RuntimeError("The deployment override was lost or modified the stored model")
    job, = db.execute("SELECT MAX(id) FROM init_jobs WHERE job_type='bootstrap:render_templates'").fetchone()
    print("Debian console scheduled the confirmed disks and the per-installation Ansible playbook", flush=True)
    return int(action[1]), job


def schedule(machine, report, root):
    observed = json.loads(report)
    if SECURE_BOOT and (observed["inventory"]["boot_mode"] != "UEFI"
                        or observed["inventory"]["secure_boot"] is not True):
        firmware = observed["inventory"]
        raise RuntimeError(f"Expected Secure Boot inventory, got {firmware['boot_mode']} "
                           f"with secure_boot={firmware['secure_boot']!r}")
    if SECURE_BOOT and observed["inventory"]["cpu_arch"] != EXPECTED_ARCH:
        raise RuntimeError("Discovery inventory reported an unexpected client architecture")
    target = next((item for item in observed["disks"]
                   if item["identity"]["value"] == SERIAL and item["identity"]["status"] == "valid"), None)
    if target is None:
        raise RuntimeError("Discovery failed to identify the disposable disk")
    token = secrets.token_hex(32)
    fixture_hash = subprocess.check_output(
        ["openssl", "passwd", "-6", "-salt", "pxe-native-lab", "fixture-password"], text=True
    ).strip()
    with closing(sqlite3.connect(DATABASE)) as db, db:
        config = {
            "distro": "debian", "codename": "trixie", "version_full": "13.0",
            "network_mode": "dhcp", "partition_mode": "default",
            "root_login_mode": "disabled", "admin_user_login": "fixture", "admin_user_pwhash": fixture_hash,
            "system_disk_path": "/dev/" + target["name"].removeprefix("/dev/"),
            "system_disk_identity": target["identity"],
            "advanced": {"localization": {"locale": "en_US.UTF-8", "keymap": "us"},
                         "mirror": {"hostname": MIRROR_IP}, "timezone": {"zone": "UTC", "ntp": False},
                         "packages": {"tasksel": ["ssh-server"], "pkgsel_include": ["sudo", "openssh-server", "curl"],
                                      "upgrade": "none"},
                         "apt": {"services_select": [], "contrib": False, "non_free_firmware": False,
                                 "hw_detect_load_firmware": False}, "finish": {"reboot": "quiet"}},
        }
        public_key = root / "guest-fixture.pub"
        if public_key.is_file():
            config["admin_user_pubkeys"] = public_key.read_text().strip()
        if RAID_DISKS:
            if config["system_disk_path"] != "/dev/vda":
                raise RuntimeError("Unexpected disk for the disposable partition recipe")
            targets = {}
            for name, serial in RAID_DISKS.items():
                matches = [item for item in observed["disks"] if item["name"].removeprefix("/dev/") == name
                           and item["identity"]["value"] == f"PXE-TEST-{serial}"
                           and item["identity"]["status"] == "valid"]
                if len(matches) != 1:
                    raise RuntimeError(f"Discovery failed to identify the disposable disk {name}")
                targets[f"/dev/{name}"] = matches[0]["identity"]
            config["partition_mode"] = "custom"
            config["review_boot_mode"] = "bios"
            config["advanced"]["bootloader"] = {"bootdev": config["system_disk_path"]}
            plan = {
                "target_disks": list(targets),
                "target_disk_identities": targets,
                "disks": [
                    {"path": f"/dev/{name}", "partitions": [
                        {"id": f"{name}1", "fs": "biosgrub", "size_mb": 1},
                        {"id": f"{name}2", "fs": "raid-member", "fill": True},
                    ]} for name in RAID_DISKS
                ],
                "raid_arrays": [{"name": "md0", "level": RAID_LEVEL, "members": [f"{name}2" for name in RAID_DISKS]}],
            }
            if RAID_LVM:
                for item, name in zip(plan["disks"], RAID_DISKS, strict=True):
                    item["partitions"][1] = {"id": f"{name}2", "fs": "raid-member", "size_mb": 768}
                    item["partitions"].append({"id": f"{name}3", "fs": "raid-member", "fill": True})
                plan["raid_arrays"].append({
                    "name": "md1", "level": RAID_LEVEL, "is_pv": True,
                    "members": [f"{name}3" for name in RAID_DISKS],
                })
                plan["vgs"] = [{"name":"vg_pxe","pvs":["md1"]}]
                plan["logical_volumes"] = [{"vg":"vg_pxe","name":"root","fs":"ext4","mount":"/","fill":True}]
            config["partition_custom_json"] = json.dumps(plan)
        if PROVISION:
            action, job = schedule_through_console(db, machine, config)
        else:
            action = db.execute("INSERT INTO actions(machine_id,type,status,token) VALUES(?,'install_only','pending',?)",
                                (machine, token)).lastrowid
            config["_pending_action_id"] = action
            db.execute("UPDATE machines SET status='configured',hostname='pxe-fixture',domain='example.test',"
                       " install_config_json=? WHERE id=?", (json.dumps(config), machine))
            if USE_WORKER_QUEUE:
                job = db.execute("INSERT INTO init_jobs(job_type,status) VALUES('bootstrap:render_templates','pending')").lastrowid
    if USE_WORKER_QUEUE:
        def rendered():
            with closing(sqlite3.connect(DATABASE)) as db:
                status, = db.execute("SELECT status FROM init_jobs WHERE id=?", (job,)).fetchone()
            if status == "failed":
                raise RuntimeError("The packaged worker failed to render the PXE menu")
            return status == "success"
        wait_for(rendered, 120, "packaged worker rendered the PXE menu")
    else:
        subprocess.run(["bash", "/opt/pxe-tools/scripts/render-per-mac-pxelinux.sh"], check=True)
    menu = INSTALL_MENU.read_text()
    if USE_WORKER_QUEUE:
        ready = any(line.startswith("INCLUDE http://") and line.endswith(f"/pxe/bios.cfg?mac={MAC}")
                    for line in menu.splitlines())
    else:
        ready = "DEFAULT install\n" in menu
    if not ready:
        raise RuntimeError("The native renderer did not publish the install menu")
    with closing(sqlite3.connect(DATABASE)) as db, db:
        db.execute("UPDATE machines SET next_action='reboot' WHERE id=?", (machine,))
    return action


def successful_install(action):
    with closing(sqlite3.connect(DATABASE)) as db:
        state = db.execute("""SELECT i.install_status,m.status,m.local_boot_source,i.ansible_status
                              FROM installations i JOIN machines m ON m.id=i.machine_id
                              WHERE i.action_id=?""", (action,)).fetchone()
        if not state or state[:3] != ("success", "installed", "pxe"):
            return False
        if state[3] != "pending":
            raise RuntimeError("The worker handled the installation before the first boot")
        if PROVISION and db.execute("SELECT 1 FROM machine_events WHERE action_id=? AND checkpoint='ansible_started'",
                                    (action,)).fetchone():
            raise RuntimeError("Ansible started before Debian's first boot")
        expected = db.execute("""SELECT COUNT(*) FROM machine_events
                                 WHERE action_id=? AND checkpoint='os_first_boot_expected'""", (action,)).fetchone()
        if expected != (1,):
            raise RuntimeError("The action did not record exactly one expected first boot")
        receipt = db.execute("""SELECT message FROM machine_events WHERE action_id=?
                                AND message LIKE 'Empreinte SSH déclarée par Debian Installer : SHA256:%'""",
                             (action,)).fetchone()
        if receipt is None:
            raise RuntimeError("Debian Installer did not report its public SSH fingerprint")
        return receipt[0].rsplit(" ", 1)[1]


def first_boot(action):
    with closing(sqlite3.connect(DATABASE)) as db:
        receipts = db.execute("SELECT message FROM machine_events WHERE action_id=? AND checkpoint='os_first_boot'",
                              (action,)).fetchall()
        ready = db.execute("SELECT 1 FROM machine_events WHERE message LIKE 'Appareil signalé en ligne%'").fetchone()
        guard = db.execute("SELECT 1 FROM task_phases WHERE phase_key='disk-guard' AND status='success'").fetchone()
    if ready or len(receipts) > 1:
        raise RuntimeError("The installed guest reported an unexpected legacy or duplicate boot callback")
    if not (receipts and guard):
        return None
    payload = json.loads(receipts[0][0].removeprefix("checkpoint:os_first_boot "))
    if payload["ip"] != CLIENT or payload["_observed_remote_ip"] != CLIENT or not payload["kernel"]:
        raise RuntimeError("The first-boot receipt lacks the original native client address or kernel")
    # The first-boot client asked for an acknowledgement. "accepted\n" is nine bytes.
    if not DIRECT_HTTP and not any(line.startswith(f"{CLIENT} ") and "code=os_first_boot&ack=1" in line and '" 200 9 ' in line
               for line in NGINX_LOG.read_text().splitlines()):
        return None
    return payload["kernel"]


def follow(root):
    def digest(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    original_stale = digest(STALE)
    original_key = digest(CONF / "master.key")
    if INSTALL_MENU.exists():
        raise RuntimeError("The new client already has a specific PXE menu")
    assert_php_stopped()
    print("PXE_NATIVE_READY", flush=True)
    machine, report = wait_for(inventory, 1200, "native inventory")
    action = schedule(machine, report, root)
    print("PXE_NATIVE_DISCOVERY_OK", flush=True)
    # A same-architecture runner without KVM uses TCG for the guest.
    install_timeout = 3600 if EXPECTED_ARCH == "aarch64" else 2400
    fingerprint = wait_for(lambda: successful_install(action), install_timeout, "native install callback")
    print(f"PXE_NATIVE_INSTALL_OK action={action} fingerprint={fingerprint}", flush=True)
    try:
        kernel = wait_for(lambda: first_boot(action), 900, "native first-boot checkpoint and HTTP acknowledgement")
    except RuntimeError:
        with closing(sqlite3.connect(DATABASE)) as db:
            action_state = db.execute(
                "SELECT a.status,i.install_status,i.ansible_status FROM actions a "
                "JOIN installations i ON i.action_id=a.id WHERE a.id=?", (action,),
            ).fetchone()
        print(f"First-boot fixture action and installation states: {action_state}", flush=True)
        if not DIRECT_HTTP:
            for entry in NGINX_LOG.read_text().splitlines():
                if "code=os_first_boot&ack=1" in entry:
                    print("First-boot HTTP status and bytes:", entry.split('"')[2].strip(), flush=True)
        raise
    if USE_WORKER_QUEUE and not PROVISION:
        def worker_finalized():
            with closing(sqlite3.connect(DATABASE)) as db:
                return db.execute(
                    "SELECT a.status,i.ansible_status FROM actions a "
                    "JOIN installations i ON i.action_id=a.id WHERE a.id=?", (action,),
                ).fetchone() == ("success", "no_role")
        wait_for(worker_finalized, 30, "packaged worker finalized the action after first boot")
    if digest(STALE) != original_stale or digest(CONF / "master.key") != original_key:
        raise RuntimeError("The stale database or existing fixture master key was modified")
    assert_php_stopped()
    if not DIRECT_HTTP:
        log = NGINX_LOG.read_text().splitlines()
        for path in ("/api/discovery", "/preseed.php?mac=", "/api/install-end?", "code=os_first_boot"):
            if not any(line.startswith(f"{CLIENT} ") and path in line and '" 200 ' in line for line in log):
                raise RuntimeError("Missing native HTTP evidence for " + path)
    print(f"PXE_NATIVE_FIRST_BOOT_OK kernel={kernel} peer={CLIENT} action={action} ack=accepted", flush=True)
    while True:
        assert_php_stopped()
        time.sleep(1)


if __name__ == "__main__":
    phase, directory = sys.argv[1:]
    {"seed": seed, "wire": wire, "follow": follow}[phase](Path(directory))
