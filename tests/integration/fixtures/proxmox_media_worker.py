#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Run the real Proxmox media pipeline with a synthetic vendor response and assistant."""
import importlib.util
from io import BytesIO
import json
import os
from pathlib import Path
import sqlite3
import sys
import time
from types import SimpleNamespace
from unittest.mock import patch


scripts = Path(os.environ["PXE_TEST_PROXMOX_SCRIPTS"])
spec = importlib.util.spec_from_file_location("media", scripts / "prepare-pxe-media.py")
media = importlib.util.module_from_spec(spec)
sys.path.insert(0, str(scripts))
spec.loader.exec_module(media)
pve = media.load("proxmox_media", "proxmox-media.py")
request = json.load(sys.stdin)
iso_name = "proxmox-ve_9.3-1.iso"
package = "proxmox-auto-install-assistant_9.2.13_amd64.deb"
iso_payload = b"\0" * (3 * media.CHUNK)
root = Path(os.environ["HTTP_ROOT"])


class OfficialMirror:
    def __init__(self, host, timeout):
        assert host == "download.proxmox.com"

    def request(self, method, path):
        assert method == "GET"
        if path == f"/iso/{iso_name}":
            payload = iso_payload
        else:
            assert path == f"/debian/pve/dists/trixie/pve-no-subscription/binary-amd64/{package}"
            payload = b"fixture package"
        self.response = BytesIO(payload)
        self.response.status = 200
        self.response.getheader = lambda name: str(len(payload)) if name == "Content-Length" else None

    def getresponse(self):
        return self.response

    def close(self):
        self.response.close()


def fixture_digest(path):
    if path.name == iso_name:
        assert path.stat().st_size == len(iso_payload)
        return "c" * 64
    assert path.name == package and path.read_bytes() == b"fixture package"
    return pve.ASSISTANT_HASH["amd64"]


def fixture_assistant(command, **_):
    if command[0] == "dpkg-deb":
        assert command[1] == "-x" and command[2].name == package
        return
    if command[0] == "bash":
        assert command[1].name == "sign-kernel.sh" and command[2].name == "linux"
        with command[2].open("ab") as kernel:
            kernel.write(b" signed")
        return SimpleNamespace(returncode=0)
    assert command[1] == "prepare-iso" and command[2].name == iso_name and "--pxe" in command
    output = command[command.index("--output") + 1]
    for name in ("vmlinuz", "initrd.img", iso_name):
        (output / name).write_bytes(b"fixture Proxmox 9.3-1")


def progress(percent):
    # Synchronize with the Rust worker so all stages can be checked while running.
    print(f"progress:{percent}", flush=True)
    deadline = time.monotonic() + 10
    with sqlite3.connect(os.environ["PXE_TEST_PROXMOX_DB"]) as db:
        while time.monotonic() < deadline:
            state = db.execute("SELECT status,progress_percent,message FROM init_jobs WHERE id=?",
                               (os.environ["PXE_TEST_PROXMOX_JOB"],)).fetchone()
            if state[:2] == ("running", percent):
                with (root.parent / "proxmox-progress").open("a", encoding="utf-8") as log:
                    log.write(f"{percent} {state[2]}\n")
                return
            time.sleep(.025)
    raise AssertionError(f"Unreported progress {percent}: {state}")


with (
    patch.object(media, "load", return_value=pve),
    patch.object(media, "PublicHttpsConnection", OfficialMirror),
    patch.object(media.windows, "fingerprint", fixture_digest),
    patch.object(pve.platform, "machine", return_value="x86_64"),
    patch.object(pve.shutil, "which", return_value="/usr/bin/fixture"),
    patch.object(pve.shutil, "disk_usage", return_value=SimpleNamespace(free=12 * 1024**3)),
    patch.object(pve.subprocess, "run", fixture_assistant),
):
    print(media.prepare(request, root, progress))
