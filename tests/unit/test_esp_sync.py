#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""The EFI partitions of an installed RAID machine, against a fake sysfs and fake tools."""

import os
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "server/assets/pxe/esp-sync.sh"
ESP = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
RAID = "a19d880f-05fc-4d3b-a006-743f0f84911e"

# A mounted device shows its content in the directory, and keeps it once unmounted.
TOOLS = {
    "findmnt": """
        case "$*" in
            "-no SOURCE /boot") echo "$STATE/dev/md/boot" ;;
            *--source*) for last; do :; done; awk -v s="$last" '$1==s {print $2; exit}' "$STATE/mounts" ;;
        esac
    """,
    "mountpoint": """
        for last; do :; done; awk -v t="$last" '$2==t {found=1} END {exit !found}' "$STATE/mounts"
    """,
    "blkid": """
        for last; do :; done; cat "$STATE/types/${last##*/}" 2>/dev/null
    """,
    "mount": """
        for last; do target=$last; source=${previous:-}; previous=$last; done
        [ -d "$STATE/esp/${source##*/}" ] || exit 32
        mkdir -p "$target" && cp -R "$STATE/esp/${source##*/}/." "$target"
        echo "$source $target" >> "$STATE/mounts"
    """,
    "umount": """
        source=$(awk -v t="$1" '$2==t {print $1}' "$STATE/mounts")
        cp -R "$1/." "$STATE/esp/${source##*/}" && rm -rf "$1"/* && mkdir -p "$1"
        awk -v t="$1" '$2!=t' "$STATE/mounts" > "$STATE/mounts.new" && mv "$STATE/mounts.new" "$STATE/mounts"
    """,
    "grub-install": """
        for argument; do case "$argument" in --efi-directory=*) target=${argument#*=} ;; esac; done
        source=$(awk -v t="$target" '$2==t {print $1}' "$STATE/mounts")
        echo "$source $*" >> "$STATE/installed"
        [ ! -e "$STATE/fail-${source##*/}" ] || exit 1
        mkdir -p "$target/EFI/debian"
    """,
    "dpkg-query": 'cat "$STATE/packages"',
}


class EspSync(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.state = self.root / "state"
        self.boot_efi = self.root / "boot-efi"
        for name in ("types", "esp"):
            (self.state / name).mkdir(parents=True)
        (self.state / "mounts").write_text("")
        (self.state / "installed").write_text("")
        (self.state / "packages").write_text("grub-efi-amd64-signed 1\n")
        tools = self.root / "bin"
        tools.mkdir()
        for name, body in TOOLS.items():
            (tools / name).write_text("#!/bin/sh\n" + textwrap.dedent(body).strip() + "\n")
            (tools / name).chmod(0o755)
        self.environment = dict(
            os.environ,
            PATH=f"{tools}{os.pathsep}{os.environ['PATH']}",
            STATE=str(self.state),
            PXE_ESP_SYSFS=str(self.root / "sys"),
            PXE_ESP_MOUNT=str(self.boot_efi),
        )
        (self.root / "sys/md0/slaves").mkdir(parents=True)
        # A named array is a link to its md device.
        (self.state / "dev/md").mkdir(parents=True)
        (self.state / "dev/md0").write_text("")
        (self.state / "dev/md/boot").symlink_to("../md0")

    def disk(self, name, formatted=True):
        """A member of the /boot array: an EFI partition, then the array member."""
        for number, kind in ((1, ESP), (2, RAID)):
            partition = f"{name}{number}"
            (self.root / "sys" / name / partition).mkdir(parents=True)
            (self.root / "sys" / name / partition / "partition").write_text(f"{number}\n")
            (self.state / "types" / partition).write_text(f"{kind}\n")
        (self.root / "sys/md0/slaves" / f"{name}2").symlink_to(f"../../{name}/{name}2")
        if formatted:
            (self.state / "esp" / f"{name}1").mkdir()

    def mount_boot_efi(self, device):
        self.boot_efi.mkdir()
        (self.state / "mounts").write_text(f"{device} {self.boot_efi}\n")

    def sync(self):
        return subprocess.run(
            ["sh", str(SCRIPT)], env=self.environment, capture_output=True, text=True, timeout=30
        )

    def installed(self):
        calls = [line.split()[0] for line in (self.state / "installed").read_text().splitlines()]
        (self.state / "installed").write_text("")
        return calls

    def test_every_disk_gets_the_loader_once_per_package_change(self):
        self.disk("sda")
        self.disk("sdb")
        self.mount_boot_efi("/dev/sda1")

        result = self.sync()

        self.assertEqual(result.returncode, 0, result.stderr)
        arguments = (self.state / "installed").read_text()
        self.assertIn("--force-extra-removable", arguments)
        self.assertIn("--no-nvram", arguments)
        self.assertIn("--bootloader-id=debian", arguments)
        self.assertEqual(self.installed(), ["/dev/sda1", "/dev/sdb1"])
        self.assertEqual((self.state / "mounts").read_text(), f"/dev/sda1 {self.boot_efi}\n")

        self.assertEqual(self.sync().returncode, 0)
        self.assertEqual(self.installed(), [])

        (self.state / "packages").write_text("grub-efi-amd64-signed 2\n")
        self.assertEqual(self.sync().returncode, 0)
        self.assertEqual(self.installed(), ["/dev/sda1", "/dev/sdb1"])

    def test_a_package_dpkg_only_knows_by_name_does_not_change_the_stamp(self):
        self.disk("sda")
        self.assertEqual(self.sync().returncode, 0)
        self.assertEqual(self.installed(), ["/dev/sda1"])

        (self.state / "packages").write_text("grub-efi-amd64-signed 1\ngrub-xen \n")

        self.assertEqual(self.sync().returncode, 0)
        self.assertEqual(self.installed(), [])

    def test_a_missing_first_disk_leaves_the_next_partition_on_boot_efi(self):
        self.disk("sdb")

        result = self.sync()

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.installed(), ["/dev/sdb1"])
        self.assertEqual((self.state / "mounts").read_text(), f"/dev/sdb1 {self.boot_efi}\n")

    def test_one_failing_partition_is_reported_without_stopping_the_others(self):
        self.disk("sda")
        self.disk("sdb")
        self.mount_boot_efi("/dev/sda1")
        (self.state / "fail-sda1").write_text("")

        result = self.sync()

        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.installed(), ["/dev/sda1", "/dev/sdb1"])
        # The failed one is tried again, the other is left alone.
        (self.state / "fail-sda1").unlink()
        self.assertEqual(self.sync().returncode, 0)
        self.assertEqual(self.installed(), ["/dev/sda1"])

    def test_an_unformatted_partition_is_an_error_that_names_it(self):
        self.disk("sda")
        self.disk("sdb", formatted=False)
        self.mount_boot_efi("/dev/sda1")

        result = self.sync()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("/dev/sdb1", result.stderr)
        self.assertEqual(self.installed(), ["/dev/sda1"])

    def test_without_an_efi_partition_nothing_is_written(self):
        result = self.sync()

        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.installed(), [])


if __name__ == "__main__":
    unittest.main()
