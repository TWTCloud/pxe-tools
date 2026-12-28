#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Exercise the Rust preseed's Partman hook with fake sysfs and Debconf."""

import base64
import json
from pathlib import Path
import re
import shlex
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
PARTMAN = "partman-auto/disk"
GRUB = "grub-installer/bootdev"
INVALID = "/dev/pxe-disque-introuvable"
NO_RAID = "partman-auto-raid/recipe="
STEPS = ("01early_command", "10umount_target", "30parted")
NAA = "naa.60022480000000000000000000000001"


class DiskGuard(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.block = self.root / "sys" / "block"
        for name, serial in (("sda", "OLD-TARGET"), ("sdb", "APPROVED-TARGET")):
            device = self.block / name / "device"
            device.mkdir(parents=True)
            (device.parent / "size").write_text("4194304\n")
            (device / "serial").write_text(serial + "\n")

        self.write_double("debconf-set", """#!/bin/sh
printf '%s=%s\n' "$1" "$2" >> "$FIXTURE/calls"
[ "$1" != "$REFUSE" ] || exit 17
[ "$2" != /dev/pxe-disque-introuvable ] || [ "$REFUSE_INVALIDATION" != 1 ] || exit 18
printf '%s\n' "$2" > "$FIXTURE/${1%%/*}"
""")
        self.write_double("logger", """#!/bin/sh
printf '%s\n' "$*" >> "$FIXTURE/log"
""")
        self.write_double("wget", """#!/bin/sh
printf '%s\n' "$*" >> "$FIXTURE/report"
""")

    def write_double(self, name, contents):
        path = self.bin / name
        path.write_text(contents)
        path.chmod(0o700)

    def invoke(self, *, refuse="", invalidation=False, boot="default", mode="remap",
               path="/dev/sdb", value="APPROVED-TARGET", wwid=False, decode_error=False):
        for key in (PARTMAN, GRUB):
            (self.root / key.split("/")[0]).write_text("/dev/sda\n")

        # Use the product's actual Rust format string for partman/early_command,
        # with synthetic arguments and a private replacement for the output path.
        source = (ROOT / "server/src/preseed.rs").read_text()
        literal, = re.findall(r'format!\(("d-i partman/early_command string .*?"),\n', source)
        template = json.loads(literal)
        asset = (ROOT / "server/assets/pxe/disk-guard.sh").read_text().rstrip()
        asset = asset.replace("__BOOTMODE__", "bios")
        encoded = base64.b64encode(value.encode()).decode()
        if wwid:
            encoded = "wwid=" + encoded
        command = template.splitlines()[1].strip().format(
            mode, boot, shlex.quote(f"{path}:{encoded}"),
            guard=base64.b64encode(asset.encode()).decode(),
            phase_url="http://fixture.invalid/phase?test=1", base_url="",
        )
        command = command.replace("/tmp/pxe-disk-guard.sh",
                                  shlex.quote(str(self.root / "guard.sh")))
        if decode_error:
            self.write_double("base64", """#!/bin/sh
printf 'exit 0\n'
exit 18
""")
        steps = self.root / "init.d"
        steps.mkdir(exist_ok=True)
        for name in STEPS:
            (steps / name).write_text("#!/bin/sh\nexit 0\n")
            (steps / name).chmod(0o700)
        command = command.replace("/usr/lib/partman/init.d", shlex.quote(str(steps)))
        env = {
            "PATH": f"{self.bin}:/usr/bin:/bin",
            "PXE_GUARD_SYSFS": str(self.block),
            "PXE_GUARD_SYSROOT": str(self.block.parent),
            "PXE_GUARD_WGET": str(self.bin / "wget"),
            "FIXTURE": str(self.root),
            "REFUSE": refuse,
            "REFUSE_INVALIDATION": str(int(invalidation)),
        }
        # The continuation represents Partman accepting a successful hook.
        result = subprocess.run(
            ["/bin/sh", "-c", f'(/bin/sh -c "$1") && : > "$FIXTURE/continued"', "fixture", command],
            env=env, capture_output=True, text=True, timeout=5,
        )
        return result

    def step_statuses(self):
        return [subprocess.run([self.root / "init.d" / name]).returncode for name in STEPS]

    def read(self, name):
        path = self.root / name
        return path.read_text().splitlines() if path.exists() else []

    def assert_rejected(self, result, failed_key):
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "continued").exists())
        self.assertEqual(self.step_statuses(), [0, 1, 1])
        self.assertTrue(any("status=failed" in report for report in self.read("report")))
        self.assertFalse(any("status=success" in report for report in self.read("report")))
        self.assertFalse(any("identite confirmee" in item for item in self.read("log")))
        self.assertTrue(any(failed_key in item for item in self.read("log")))

    def assert_accepted(self, result):
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.root / "continued").exists())
        self.assertEqual(self.step_statuses(), [0, 0, 0])
        self.assertTrue(any("status=success" in report for report in self.read("report")))
        self.assertFalse(any("status=failed" in report for report in self.read("report")))

    def test_partman_refusal_leaves_stale_target(self):
        result = self.invoke(refuse=PARTMAN)
        self.assert_rejected(result, PARTMAN)
        self.assertEqual(self.read("partman-auto"), ["/dev/sda"])
        self.assertEqual(self.read("calls"),
                         [f"{GRUB}=/dev/sdb", f"{PARTMAN}=/dev/sdb", f"{PARTMAN}={INVALID}", NO_RAID])

    def test_grub_refusal_never_gives_partman_the_target(self):
        result = self.invoke(refuse=GRUB, boot="/dev/sda", path="/dev/sda")
        self.assert_rejected(result, GRUB)
        self.assertEqual(self.read("partman-auto"), [INVALID])
        self.assertEqual(self.read("grub-installer"), ["/dev/sda"])
        self.assertEqual(self.read("calls"), [f"{GRUB}=/dev/sdb", f"{PARTMAN}={INVALID}", NO_RAID])

    def test_grub_default_single_disk_refusal_stops_even_if_invalidation_fails(self):
        result = self.invoke(refuse=GRUB, invalidation=True)
        self.assert_rejected(result, GRUB)
        self.assertEqual(self.read("partman-auto"), ["/dev/sda"])
        self.assertEqual(self.read("grub-installer"), ["/dev/sda"])
        self.assertIn(f"{PARTMAN}={INVALID}", self.read("calls"))
        self.assertTrue(any("cible-partman-non-invalidee" in item for item in self.read("log")))

    def test_valid_serial_and_default_boot_disk(self):
        self.assert_accepted(self.invoke())
        self.assertEqual(self.read("partman-auto"), ["/dev/sdb"])
        self.assertEqual(self.read("grub-installer"), ["/dev/sdb"])

    def test_valid_wwid_remaps_boot_disk(self):
        device = self.block / "sdb" / "device"
        for name, value in (("vendor", "MSFT"), ("model", "Virtual Disk"), ("wwid", NAA)):
            (device / name).write_text(value + "\n")
        self.assert_accepted(self.invoke(boot="/dev/sda", path="/dev/sda", value=NAA, wwid=True))
        self.assertEqual(self.read("partman-auto"), ["/dev/sdb"])
        self.assertEqual(self.read("grub-installer"), ["/dev/sdb"])

    def test_valid_strict_target_with_unchanged_boot_disk_does_not_call_grub(self):
        self.assert_accepted(self.invoke(refuse=GRUB, mode="strict", boot="/dev/sdb"))
        self.assertEqual(self.read("calls"), [f"{PARTMAN}=/dev/sdb"])

    def test_invalid_identity_still_stops_if_invalidation_fails(self):
        self.assert_rejected(self.invoke(value="ABSENT", invalidation=True), "identite-refusee")
        self.assertEqual(self.read("partman-auto"), ["/dev/sda"])

    def test_other_installers_check_the_identity_without_debconf(self):
        (self.bin / "debconf-set").unlink()
        script = (ROOT / "server/assets/pxe/disk-guard.sh").read_text().replace("__BOOTMODE__", "")
        for path, accepted in (("/dev/sdb", True), ("/dev/sda", False)):
            with self.subTest(path=path):
                result = subprocess.run(
                    ["/bin/sh", "-c", script, "guard", "strict", "", "-", "",
                     f"{path}:{base64.b64encode(b'APPROVED-TARGET').decode()}"],
                    env={"PATH": f"{self.bin}:/usr/bin:/bin", "PXE_GUARD_SYSFS": str(self.block),
                         "PXE_GUARD_SYSROOT": str(self.block.parent), "FIXTURE": str(self.root)},
                    capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode == 0, accepted, result.stderr)

    def test_failed_base64_decode_never_executes_partial_script(self):
        result = self.invoke(decode_error=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "continued").exists())
        self.assertEqual(self.step_statuses(), [0, 1, 1])
        self.assertEqual(self.read("calls"), [])


if __name__ == "__main__":
    unittest.main()
