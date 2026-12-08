#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Observe the Rust disk guard in Debian 13 d-i with two disposable disks."""
from __future__ import annotations

import argparse
import base64
from contextlib import closing
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import re
import selectors
import shlex
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = Path(__file__).with_name("fixtures") / "rust-partman-debconf"
APPLICATION = "870d61a28420bc2d6fa4067d22613a1d624f67ee"
PARTMAN = "partman-auto/disk"
GRUB = "grub-installer/bootdev"
CASES = ("positive", PARTMAN, GRUB)
TARGET, OTHER = "/dev/vda", "/dev/vdb"
SERIALS = ("PXE-TEST-ONE", "PXE-TEST-TWO")
INVALID = "/dev/pxe-disque-introuvable"
GIB = 1024**3
PARTMAN_REJECTION = re.compile(
    rb"main-menu[^\r\n]*(?:Configuring 'partman-base' failed with error code [0-9]+"
    rb"|Menu item 'partman-base' succeeded but requested to be left unconfigured\.)"
)


def git(*args):
    return subprocess.check_output(["git", "-C", str(ROOT), *args], text=True).strip()


def check_source():
    head = git("rev-parse", "HEAD")
    subprocess.run(["git", "-C", str(ROOT), "merge-base", "--is-ancestor", APPLICATION, head], check=True)
    protected = ("rust", "app", "docker", "packaging", ".github/workflows",
                 ":(exclude).github/workflows/pxe-debian-first-boot.yml")
    for revisions in ((APPLICATION, head), (head,)):
        subprocess.run(["git", "-C", str(ROOT), "diff", "--quiet", *revisions, "--", *protected], check=True)
    print(f"Harness checkout: {head}; unchanged application: {APPLICATION}", flush=True)
    return head


def rust_hook(root, binary, chain):
    database = root / "fixture.sqlite"
    profile = {
        "distro": "debian", "codename": "trixie", "network_mode": "dhcp",
        "partition_mode": "default", "root_login_mode": "disabled",
        "admin_user_login": "fixture", "admin_user_pwhash": chain.FIXTURE_HASH,
        "system_disk_path": TARGET,
        "system_disk_identity": {"kind": "serial", "value": SERIALS[0], "status": "valid"},
    }
    with closing(sqlite3.connect(database)) as db, db:
        db.executescript((ROOT / "app/db/schema.sqlite.sql").read_text())
        db.executemany("INSERT INTO settings(key,value) VALUES(?,?)",
                       (("pxe_ip", chain.PXE_IP), ("pxe_subnet", "10.0.2.0/24"), ("ansible_enabled", "off")))
        db.execute("INSERT INTO machines (mac,hostname,status,install_config_json) VALUES (?,?,'configured',?)",
                   (chain.MAC, "pxe-fixture", json.dumps(profile)))

    listener = root / "rust.sock"
    with chain.process([str(binary), str(database), str(listener)], root, "rust") as child:
        for _ in range(200):
            if listener.is_socket():
                break
            if child.poll() is not None:
                raise RuntimeError("Rust fixture process exited before listening")
            time.sleep(0.025)
        else:
            raise RuntimeError("Rust fixture socket did not become available")
        with closing(http.client.HTTPConnection("fixture", timeout=10)) as client:
            client.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            client.sock.settimeout(10)
            client.sock.connect(str(listener))
            client.request("GET", f"/preseed.php?mac={chain.MAC}",
                           headers={"X-Pxe-Client-Ip": chain.CLIENT})
            response = client.getresponse()
            rendered = response.read(1024 * 1024).decode()
            if response.status != 200:
                raise RuntimeError(f"Rust preseed renderer returned HTTP {response.status}")

    return validate_hook(rendered)


def validate_hook(rendered):
    command, = re.findall(r"(?m)^d-i partman/early_command string \\\n    ([^\n]+)$", rendered)
    encoded, = re.findall(r"^echo ([A-Za-z0-9+/=]+) \|", command)
    script = (ROOT / "rust/assets/pxe/disk-guard.sh").read_text().rstrip()
    if base64.b64decode(encoded, validate=True).decode() != script.replace("__BOOTMODE__", ""):
        raise RuntimeError("Rust rendered a different disk guard")
    args = shlex.split(command.split("&&", 1)[1])
    target = f"{TARGET}:{base64.b64encode(SERIALS[0].encode()).decode()}"
    if (len(args) != 7 or args[:3] != ["/bin/sh", "/tmp/pxe-disk-guard.sh", "remap"]
            or args[-2:] != ["http://10.0.2.100/static-bin/smartctl", target] or args[4] != "default"):
        raise RuntimeError("Rust did not render the single-disk guided guard")
    print(f"Rust hook SHA-256: {hashlib.sha256(command.encode()).hexdigest()}", flush=True)
    return command


def make_initrd(root, initrd, archive_tree):
    overlay = root / "overlay"
    for source, target in (
        ("hook.sh", "usr/lib/pxe-fixture/hook"),
        ("debconf-set.sh", "usr/lib/pxe-fixture/bin/debconf-set"),
        ("report.sh", "usr/lib/pxe-fixture/report"),
        # The Trixie netboot initrd already has lib -> usr/lib. An overlay
        # directory named lib would replace that symlink during unpacking.
        # Debian installs 01early_command before the observer and 30parted after it.
        ("after-early.sh", "usr/lib/partman/init.d/02pxe-fixture-observe"),
        ("commit-stop.sh", "usr/lib/partman/commit.d/00pxe-fixture-stop"),
    ):
        dest = overlay / target
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(FIXTURE / source, dest)
        dest.chmod(0o755)
    blob = root / "fixture.cpio.gz"
    archive_tree(overlay, blob)
    combined = root / "fixture.initrd.gz"
    with combined.open("wb") as stream:
        for path in (initrd, blob):
            with path.open("rb") as item:
                shutil.copyfileobj(item, stream)
    return combined


def make_disks(case_dir):
    drives = []
    for index, serial in enumerate(SERIALS):
        path = case_dir / f"disk-{index}.raw"
        with path.open("xb") as stream:
            # Raw sparse files expose the contents that the guest sees directly.
            stream.seek(2 * GIB - 4096)
            stream.write(serial.encode().ljust(4096, b"\x00"))
        drives.extend(("-drive", f"file={path},if=none,id=disk{index},format=raw,cache=directsync",
                       "-device", f"virtio-blk-pci,drive=disk{index},serial={serial}"))
    return drives


def fingerprints(case_dir):
    digests = []
    for index in range(len(SERIALS)):
        with (case_dir / f"disk-{index}.raw").open("rb") as stream:
            digests.append(hashlib.file_digest(stream, "sha256").hexdigest())
    return digests


def markers(output):
    clean = re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", output)
    return clean, re.findall(rb"(?:^|[\r\n])(PXE_FIXTURE_[^\r\n]+)(?=[\r\n])", clean)


def check_observations(case, observed):
    prefixes = {
        PARTMAN: (f"PXE_FIXTURE_SET {PARTMAN} {TARGET}", f"PXE_FIXTURE_REFUSED {PARTMAN} {TARGET}",
                  f"PXE_FIXTURE_SET {PARTMAN} {INVALID}", "PXE_FIXTURE_REPORT failed",
                  f"PXE_FIXTURE_EXIT 1 {INVALID} {OTHER}"),
        GRUB: (f"PXE_FIXTURE_SET {PARTMAN} {TARGET}", f"PXE_FIXTURE_SET {GRUB} {TARGET}",
               f"PXE_FIXTURE_REFUSED {GRUB} {TARGET}", f"PXE_FIXTURE_SET {PARTMAN} {INVALID}",
               "PXE_FIXTURE_REPORT failed", f"PXE_FIXTURE_EXIT 1 {INVALID} {OTHER}"),
        "positive": (f"PXE_FIXTURE_SET {PARTMAN} {TARGET}", f"PXE_FIXTURE_SET {GRUB} {TARGET}",
                     "PXE_FIXTURE_REPORT success", f"PXE_FIXTURE_EXIT 0 {TARGET} {TARGET}",
                     f"PXE_FIXTURE_AFTER_EARLY {TARGET}", "PXE_FIXTURE_BEFORE_COMMIT"),
    }
    expected = tuple(item.encode() for item in
                     (f"PXE_FIXTURE_INITIAL {OTHER} {OTHER} {SERIALS[0]} {SERIALS[1]}", *prefixes[case]))
    if tuple(observed) != expected:
        raise RuntimeError(f"unexpected d-i observations for {case}: {observed!r}")
    for marker in observed:
        print(f"{case}: {marker.decode()}", flush=True)


def observe_guest(command, case, case_dir, timeout):
    with (case_dir / "serial.log").open("wb") as log, selectors.DefaultSelector() as selector:
        guest = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT)
        output = bytearray()
        acknowledged = False
        rejected_at = None
        rejection = None
        try:
            selector.register(guest.stdout, selectors.EVENT_READ)
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                if selector.select(timeout=1):
                    chunk = os.read(guest.stdout.fileno(), 65536)
                    if not chunk:
                        raise RuntimeError("d-i stopped before the expected observation")
                    output.extend(chunk)
                    log.write(chunk)
                if b"Kernel panic - not syncing:" in output:
                    raise RuntimeError(f"d-i {case}: kernel panic on serial console")
                if len(output) > 8 * 1024 * 1024:
                    raise RuntimeError("installer serial output exceeded the fixture limit")
                clean, observed = markers(output)
                if any(marker.startswith(b"PXE_FIXTURE_SETUP_FAILED") for marker in observed):
                    raise RuntimeError(f"invalid Debian fixture: {observed!r}")
                if case == "positive":
                    if b"PXE_FIXTURE_BEFORE_COMMIT" in observed:
                        check_observations(case, observed)
                        return
                    continue
                if any(marker.startswith((b"PXE_FIXTURE_AFTER_EARLY ", b"PXE_FIXTURE_BEFORE_COMMIT"))
                       for marker in observed):
                    raise RuntimeError(f"d-i continued after {case} refused the target: {observed!r}")

                # Only acknowledge the actual English error dialog after the
                # fixture has observed the product hook return 1.
                exits = [m for m in observed if m.startswith(b"PXE_FIXTURE_EXIT 1 ")]
                if not exits:
                    continue
                after_exit = clean[clean.rfind(exits[-1]) + len(exits[-1]):]
                if not acknowledged and re.search(rb"Failed\s+to\s+run\s+preseeded\s+command", after_exit):
                    guest.stdin.write(b"\r")
                    guest.stdin.flush()
                    acknowledged = True
                if acknowledged and rejected_at is None:
                    rejection = PARTMAN_REJECTION.search(after_exit)
                    if rejection:
                        rejected_at = time.monotonic()
                if rejected_at is not None and time.monotonic() - rejected_at >= 10:
                    check_observations(case, observed)
                    print(f"{case}: {rejection.group().decode(errors='replace')}", flush=True)
                    return
            raise RuntimeError(f"no decisive d-i verdict for {case} before timeout")
        except Exception:
            print(f"d-i {case}, serial tail:\n{output[-6000:].decode(errors='replace')}", file=sys.stderr)
            raise
        finally:
            if guest.poll() is None:
                guest.terminate()
                try:
                    guest.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    guest.kill()
                    guest.wait()
            guest.stdin.close()
            guest.stdout.close()


def run_case(root, case, args, chain, command, mirror, inputs, initrd, fixture_preseed):
    case_dir = root / case.replace("/", "-")
    case_dir.mkdir()
    drives = make_disks(case_dir)
    before = fingerprints(case_dir)
    print(f"{case}: logical SHA-256 before {dict(zip(SERIALS, before))}", flush=True)
    seed = fixture_preseed(SERIALS[0], commit_gate=True, other_disk=True)
    hook = f"/usr/lib/pxe-fixture/hook {shlex.quote(case)} {shlex.quote(command)}"
    mirror.preseed = seed + (
        f"d-i grub-installer/bootdev string {OTHER}\n"
        "d-i partman-partitioning/confirm_write_new_label boolean true\n"
        f"d-i partman/early_command string {hook}\n"
    ).encode()
    forward = shlex.join((sys.executable, "-u", str(chain.PROTOTYPE / "tests/integration/qemu_unix_http_forward.py"),
                         str(root / "mirror.sock")))
    qemu = [
        "qemu-system-x86_64", "-machine", "pc", "-accel", args.accel,
        "-smp", "1", "-m", "1024", "-display", "none", "-serial", "stdio", "-monitor", "none", "-no-reboot",
        "-kernel", str(inputs / "linux"), "-initrd", str(initrd),
        "-append", "console=ttyS0,115200n8 net.ifnames=0 ipv6.disable=1 auto=true priority=critical "
        "language=en country=US locale=en_US.UTF-8 keymap=us interface=auto "
        "netcfg/get_nameservers=10.0.2.3 netcfg/no_default_route=true url=http://10.0.2.100/preseed.cfg",
        "-netdev", f"user,id=lan,restrict=on,guestfwd=tcp:10.0.2.100:80-cmd:{forward.replace(',', ',,')}",
        "-device", "e1000,netdev=lan", *drives,
    ]
    try:
        observe_guest(qemu, case, case_dir, args.timeout)
    finally:
        after = fingerprints(case_dir)
        print(f"{case}: logical SHA-256 after {dict(zip(SERIALS, after))}", flush=True)
        if before != after:
            raise RuntimeError(f"{case}: installer changed at least one disposable disk")
    print(f"{case}: observations complete, both disks unchanged", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check-source", action="store_true", help="verify the checkout without running a VM")
    parser.add_argument("--rust", type=Path, help="binary built from the checked-out revision")
    parser.add_argument("--inputs", type=Path, help="existing verified-fixture input directory")
    parser.add_argument("--fetch-inputs", action="store_true", help="fetch authenticated Debian fixture inputs")
    parser.add_argument("--accel", choices=("kvm", "tcg"), default="kvm")
    parser.add_argument("--timeout", type=int, default=600, help="maximum seconds per installer")
    args = parser.parse_args()
    check_source()
    if args.check_source:
        return
    if (platform.system(), platform.machine()) != ("Linux", "x86_64") or os.geteuid() == 0:
        parser.error("use an unprivileged Linux amd64 runner")
    if os.environ.get("PXE_RUST_PARTMAN_DEBCONF_TEST") != "1" or os.path.lexists("/etc/pxe-tools/db.conf"):
        parser.error("opt in on an isolated runner without appliance configuration")
    if not args.rust or not args.rust.is_file() or bool(args.inputs) == args.fetch_inputs:
        parser.error("supply --rust and exactly one of --inputs or --fetch-inputs")
    if not 60 <= args.timeout <= 1200:
        parser.error("timeout must be between 60 and 1200 seconds")

    import test_rust_debian_pxe_qemu as chain
    from debian_disk_modules import verify_disk_module
    from qemu_debian_mirror import FixtureMirror
    from test_qemu_partman_flow import preseed
    from test_qemu_proxy_boot import archive_tree

    keyring = ROOT / "packaging/native/keyrings/debian-archive-2025.1.gpg"
    with tempfile.TemporaryDirectory(prefix="pxe-partman-debconf-", dir="/tmp") as directory:
        root = Path(directory)
        if shutil.disk_usage(root).free < 6 * GIB:
            raise RuntimeError("the isolated fixture requires at least 6 GiB free")
        inputs = args.inputs.resolve() if args.inputs else root / "inputs"
        if args.fetch_inputs:
            (inputs / "debs").mkdir(parents=True)
            chain.prepare_inputs(SimpleNamespace(keyring=keyring, runtime_manager=False, disk_guard=True,
                                                 proxy_boot=False, uefi=False, partman_uefi=False), inputs)
        release = inputs / "InRelease"
        initrd = inputs / "initrd.gz"
        chain.verify_debian_netboot(inputs / "linux", initrd, inputs / "SHA256SUMS", release, keyring)
        verify_disk_module(release.read_bytes(), (inputs / "installer-Packages.xz").read_bytes(),
                           initrd, inputs / "disk-modules.udeb")
        for path in (release, inputs / "linux", initrd, args.rust):
            with path.open("rb") as stream:
                print(f"{path.name} SHA-256: {hashlib.file_digest(stream, 'sha256').hexdigest()}", flush=True)
        combined = make_initrd(root, initrd, archive_tree)
        command = rust_hook(root, args.rust.resolve(), chain)
        cache = root / "mirror"
        cache.mkdir()
        mirror = FixtureMirror(cache, release, keyring, b"")
        mirror.start(root / "mirror.sock")
        try:
            failures = []
            for case in CASES:
                try:
                    run_case(root, case, args, chain, command, mirror, inputs, combined, preseed)
                except RuntimeError as error:
                    print(f"{case}: {error}", file=sys.stderr, flush=True)
                    failures.append(case)
            if failures:
                raise RuntimeError(f"unqualified cases: {', '.join(failures)}")
        finally:
            mirror.close()


if __name__ == "__main__":
    main()
