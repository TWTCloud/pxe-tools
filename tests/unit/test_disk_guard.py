#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""The disk guard run by partman/early_command, against a fake sysfs and a fake debconf."""

import base64
import os
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "server/assets/pxe/disk-guard.sh"
UNUSABLE = "/dev/pxe-disque-introuvable"
DISK = "partman-auto/disk"
RECIPE = "partman-auto-raid/recipe"
BOOTDEV = "grub-installer/bootdev"

# As debconf does, SET drops the blanks before the value and keeps the others.
TOOLS = {
    "debconf-get": 'cat "$STATE/debconf/$(echo "$1" | tr / _)"',
    "debconf-set": """
        echo "$1" >> "$STATE/written"
        [ "$1" != "$DEBCONF_IGNORES" ] || exit 0
        printf '%s\\n' "$2" | sed 's/^ *//' > "$STATE/debconf/$(echo "$1" | tr / _)"
    """,
    "logger": 'echo "$*" >> "$STATE/syslog"',
    "wget": "exit 0",
}


def wwid(number):
    return f"naa.{number:032x}"


def by_wwid(path, number):
    return f"{path}:wwid={base64.b64encode(wwid(number).upper().encode()).decode()}"


def by_serial(path, serial):
    return f"{path}:{base64.b64encode(serial.encode()).decode()}"


class DiskGuard(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.state = self.root / "state"
        (self.state / "debconf").mkdir(parents=True)
        (self.root / "sys/block").mkdir(parents=True)
        tools = self.root / "bin"
        tools.mkdir()
        for name, body in TOOLS.items():
            (tools / name).write_text("#!/bin/sh\n" + textwrap.dedent(body).strip() + "\n")
            (tools / name).chmod(0o755)
        script = self.root / "guard.sh"
        script.write_text(SCRIPT.read_text().replace("__BOOTMODE__", ""))
        self.script = script
        self.environment = dict(
            os.environ,
            PATH=f"{tools}{os.pathsep}{os.environ['PATH']}",
            STATE=str(self.state),
            DEBCONF_IGNORES="",
            PXE_GUARD_SYSFS=str(self.root / "sys/block"),
            PXE_GUARD_SYSROOT=str(self.root / "sys"),
            PXE_GUARD_WGET=str(tools / "wget"),
        )

    def disk(self, name, number=None, serial=None):
        device = self.root / "sys/block" / name / "device"
        device.mkdir(parents=True)
        (device.parent / "size").write_text("41943040\n")
        if number is not None:
            (device / "vendor").write_text("Msft    \n")
            (device / "model").write_text("Virtual Disk    \n")
            (device / "wwid").write_text(wwid(number) + "\n")
        if serial is not None:
            (device / "serial").write_text(serial + "\n")

    def debconf(self, name):
        return (self.state / "debconf" / name.replace("/", "_")).read_text().rstrip("\n")

    def syslog(self):
        return (self.state / "syslog").read_text()

    def guard(self, targets, recipe, bootdev="default", mode="strict"):
        self.before = {DISK: " ".join(target.split(":")[0] for target in targets),
                       RECIPE: recipe, BOOTDEV: bootdev}
        for name, value in self.before.items():
            (self.state / "debconf" / name.replace("/", "_")).write_text(value + "\n")
        return subprocess.run(
            ["sh", str(self.script), mode, "", bootdev, "", *targets],
            env=self.environment, capture_output=True, text=True, timeout=30,
        ).returncode

    def assert_refused(self, code, reason):
        self.assertEqual(code, 1)
        self.assertEqual(self.debconf(DISK), UNUSABLE)
        # D-I goes on once the error is acknowledged, and would build the array on the old names.
        self.assertEqual(self.debconf(RECIPE), "")
        self.assertEqual(self.debconf(BOOTDEV), self.before[BOOTDEV])
        self.assertEqual(set((self.state / "written").read_text().split()), {DISK, RECIPE})
        self.assertIn(reason, self.syslog())

    # The two members and a witness; the kernel swaps names between Discovery and D-I.
    MEMBERS = [by_wwid("/dev/sda", 1), by_wwid("/dev/sdb", 2)]
    MIRROR = "1 2 0 ext4 / /dev/sda2#/dev/sdb2 ."

    def three_renamed_disks(self):
        self.disk("sda", 2)
        self.disk("sdb", 9)
        self.disk("sdc", 1)

    def test_a_renamed_array_is_installed_on_its_own_disks(self):
        self.three_renamed_disks()

        code = self.guard(self.MEMBERS, self.MIRROR, "/dev/sda /dev/sdb")

        self.assertEqual(code, 0)
        self.assertEqual(self.debconf(DISK), "/dev/sdc /dev/sda")
        self.assertEqual(self.debconf(RECIPE), "1 2 0 ext4 / /dev/sdc2#/dev/sda2 .")
        self.assertEqual(self.debconf(BOOTDEV), "/dev/sdc /dev/sda")
        self.assertIn("/dev/sda=/dev/sdc /dev/sdb=/dev/sda", self.syslog())

    def test_no_stale_name_is_ever_offered_to_partman_while_rewriting(self):
        self.three_renamed_disks()

        self.assertEqual(self.guard(self.MEMBERS, self.MIRROR, "/dev/sda /dev/sdb"), 0)

        written = (self.state / "written").read_text().split()
        self.assertEqual(written, [DISK, RECIPE, BOOTDEV, DISK])

    # Left to "default", grub-installer takes the first disk by kernel name and fails when that
    # disk has no partition table, even in UEFI where grub-install ignores it.
    def test_a_uefi_array_never_leaves_the_grub_disk_to_debian(self):
        self.disk("sda", 9)
        self.disk("sdb", 2)
        self.disk("sdc", 1)

        self.assertEqual(self.guard(self.MEMBERS, self.MIRROR, "default"), 0)

        self.assertEqual(self.debconf(DISK), "/dev/sdc /dev/sdb")
        self.assertEqual(self.debconf(BOOTDEV), "/dev/sdc")

    def test_a_uefi_array_after_another_disk_names_its_own_grub_disk(self):
        self.disk("sda", 9)
        self.disk("sdb", 1)
        self.disk("sdc", 2)

        code = self.guard(
            [by_wwid("/dev/sdb", 1), by_wwid("/dev/sdc", 2)], "1 2 0 ext4 / /dev/sdb2#/dev/sdc2 ."
        )

        self.assertEqual(code, 0)
        self.assertEqual(self.debconf(BOOTDEV), "/dev/sdb")

    def test_every_array_and_spare_of_the_recipe_follows(self):
        for name, number in (("sda", 3), ("sdb", 9), ("sdc", 1), ("sdd", 2)):
            self.disk(name, number)
        targets = [*self.MEMBERS, by_wwid("/dev/sdc", 3)]

        code = self.guard(
            targets,
            "   1 2 1 ext4 /boot /dev/sda2#/dev/sdb2 /dev/sdc2   .   "
            "1 2 1 lvm - /dev/sda3#/dev/sdb3 /dev/sdc3   .",
        )

        self.assertEqual(code, 0)
        self.assertEqual(
            self.debconf(RECIPE),
            "1 2 1 ext4 /boot /dev/sdc2#/dev/sdd2 /dev/sda2 . "
            "1 2 1 lvm - /dev/sdc3#/dev/sdd3 /dev/sda3 .",
        )
        self.assertEqual(self.debconf(BOOTDEV), "/dev/sdc")

    def test_names_ending_with_a_digit_keep_their_partition_separator(self):
        self.disk("nvme0n1", 2)
        self.disk("nvme1n1", 9)
        self.disk("nvme0n10", 1)

        code = self.guard(
            [by_wwid("/dev/nvme0n1", 1), by_wwid("/dev/nvme0n10", 2)],
            "1 2 0 ext4 / /dev/nvme0n1p2#/dev/nvme0n10p2 .",
        )

        self.assertEqual(code, 0)
        self.assertEqual(self.debconf(RECIPE), "1 2 0 ext4 / /dev/nvme0n10p2#/dev/nvme0n1p2 .")

    def test_unchanged_names_leave_the_recipe_alone(self):
        self.disk("sda", 1)
        self.disk("sdb", 2)

        self.assertEqual(self.guard(self.MEMBERS, self.MIRROR), 0)

        self.assertEqual((self.state / "written").read_text().split(), [BOOTDEV, DISK])
        self.assertEqual(self.debconf(DISK), "/dev/sda /dev/sdb")

    def test_a_missing_wwid_refuses_the_whole_array(self):
        self.disk("sda", 9)
        self.disk("sdc", 1)

        self.assert_refused(self.guard(self.MEMBERS, self.MIRROR), "wwid-absent")

    def test_a_disk_without_wwid_is_never_taken_for_the_missing_one(self):
        self.disk("sdb")
        self.disk("sdc", 1)

        self.assert_refused(self.guard(self.MEMBERS, self.MIRROR), "wwid-absent")

    def test_a_wwid_seen_twice_refuses_the_whole_array(self):
        self.three_renamed_disks()
        self.disk("sdd", 1)

        self.assert_refused(self.guard(self.MEMBERS, self.MIRROR), "wwid-en-double")

    def test_two_members_never_share_a_disk(self):
        self.disk("sda", 1)
        self.disk("sdb", 9)

        code = self.guard([self.MEMBERS[0], by_wwid("/dev/sdb", 1)], self.MIRROR)

        self.assert_refused(code, "disque-designe-deux-fois")

    SERIAL_MEMBERS = [by_serial("/dev/sda", "DEMO-A"), by_serial("/dev/sdb", "DEMO-B")]

    def test_a_renamed_array_known_by_serial_is_installed_on_its_own_disks(self):
        self.disk("sda", serial="DEMO-B")
        self.disk("sdb", serial="WITNESS")
        self.disk("sdc", serial="DEMO-A")

        code = self.guard(self.SERIAL_MEMBERS, self.MIRROR, "/dev/sda /dev/sdb")

        self.assertEqual(code, 0)
        self.assertEqual(self.debconf(DISK), "/dev/sdc /dev/sda")
        self.assertEqual(self.debconf(RECIPE), "1 2 0 ext4 / /dev/sdc2#/dev/sda2 .")
        self.assertEqual(self.debconf(BOOTDEV), "/dev/sdc /dev/sda")

    def test_an_array_may_mix_wwid_and_serial(self):
        self.disk("sda", serial="DEMO-B")
        self.disk("sdb", 9)
        self.disk("sdc", 1)

        code = self.guard([self.MEMBERS[0], self.SERIAL_MEMBERS[1]], self.MIRROR)

        self.assertEqual(code, 0)
        self.assertEqual(self.debconf(RECIPE), "1 2 0 ext4 / /dev/sdc2#/dev/sda2 .")

    def test_a_serial_seen_twice_refuses_the_whole_array(self):
        self.disk("sda", serial="DEMO-B")
        self.disk("sdb", serial="DEMO-A")
        self.disk("sdc", serial="DEMO-A")

        self.assert_refused(self.guard(self.SERIAL_MEMBERS, self.MIRROR), "numero-serie-ambigu")

    def test_a_missing_serial_refuses_the_whole_array(self):
        self.disk("sda", serial="WITNESS")
        self.disk("sdb")
        self.disk("sdc", serial="DEMO-A")

        self.assert_refused(self.guard(self.SERIAL_MEMBERS, self.MIRROR), "numero-absent")

    def test_a_member_without_any_identifier_refuses_the_whole_array(self):
        self.disk("sdb")
        self.disk("sdc", serial="DEMO-A")
        size = base64.b64encode(str(41943040 * 512).encode()).decode()

        for unidentified, reason in (
            ("/dev/sdb:-", "identite-absente"),
            (f"/dev/sdb:single={size}", "disque-sans-identifiant"),
        ):
            with self.subTest(reason):
                code = self.guard([self.SERIAL_MEMBERS[0], unidentified], self.MIRROR)
                self.assert_refused(code, reason)

    # The WWID is authoritative: one the inventory never recorded cannot be checked.
    def test_a_serial_never_overrules_the_wwid_of_a_renamed_disk(self):
        self.disk("sda", serial="DEMO-B")
        self.disk("sdc", 7, serial="DEMO-A")

        self.assert_refused(
            self.guard(self.SERIAL_MEMBERS, self.MIRROR), "wwid-non-releve-a-l-inventaire"
        )

    def test_members_known_by_serial_still_install_under_their_names(self):
        self.disk("sda", serial="DEMO-A")
        self.disk("sdb", serial="DEMO-B")

        self.assertEqual(self.guard(self.SERIAL_MEMBERS, self.MIRROR), 0)

    def test_a_recipe_naming_another_disk_is_refused(self):
        self.three_renamed_disks()

        code = self.guard(self.MEMBERS, "1 2 0 ext4 / /dev/sda2#/dev/sdz2 .")

        self.assert_refused(code, "recette-raid-absente-ou-non-remappable")

    def test_several_disks_without_an_array_are_still_refused_once_renamed(self):
        self.three_renamed_disks()

        self.assert_refused(self.guard(self.MEMBERS, ""), "recette-raid-absente-ou-non-remappable")

    def test_a_value_debconf_did_not_keep_stops_before_partman(self):
        self.three_renamed_disks()
        self.environment["DEBCONF_IGNORES"] = RECIPE

        self.assertEqual(self.guard(self.MEMBERS, self.MIRROR), 1)

        self.assertEqual(self.debconf(DISK), UNUSABLE)
        self.assertEqual(self.debconf(BOOTDEV), "default")
        self.assertIn("reecriture-debconf-incomplete", self.syslog())

    def test_a_single_disk_still_follows_its_identity(self):
        self.disk("sda", serial="OTHER")
        self.disk("sdb", serial="DEMO-A")

        code = self.guard([by_serial("/dev/sda", "DEMO-A")], "", "/dev/sda", mode="remap")

        self.assertEqual(code, 0)
        self.assertEqual(self.debconf(DISK), "/dev/sdb")
        self.assertEqual(self.debconf(BOOTDEV), "/dev/sdb")


if __name__ == "__main__":
    unittest.main()
