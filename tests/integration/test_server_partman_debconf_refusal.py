#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Prepare a client-specific Debian Installer fixture for the Hyper-V bench."""
import argparse
import base64
import gzip
import hashlib
from ipaddress import IPv4Address
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = Path(__file__).with_name("fixtures") / "server-partman-debconf"
PARTMAN_LOCK = ("|| { for s in /usr/lib/partman/init.d/*; do case $s in *early_command) ;; "
                "*) [ ! -f \"$s\" ] || { echo '#!/bin/sh'; echo 'exit 1'; } >\"$s\" ;; esac; done; false; }")
CASES = ("positive", "partman-auto/disk", "grub-installer/bootdev")
WWID = re.compile(r"NAA\.[A-F0-9]{32}")
ARTIFACTS = {
    "hook.sh": "usr/lib/pxe-fixture/hook",
    "mark.sh": "usr/lib/pxe-fixture/mark",
    "debconf-set.sh": "usr/lib/pxe-fixture/bin/debconf-set",
    "report.sh": "usr/lib/pxe-fixture/report",
    "after-early.sh": "usr/lib/partman/init.d/02pxe-fixture-observe",
    "commit-stop.sh": "usr/lib/partman/commit.d/00pxe-fixture-stop",
}


def application_guard(source_commit):
    return subprocess.check_output(
        ["git", "-C", str(ROOT), "show", f"{source_commit}:server/assets/pxe/disk-guard.sh"]
    ).rstrip()


def validate_hook(rendered, wwid, server, client_mac, guard):
    hooks = re.findall(r"(?m)^d-i partman/early_command string \\\n    ([^\r\n]+)$", rendered)
    if len(hooks) != 1:
        raise ValueError("the candidate must render exactly one Partman early hook")
    match = re.fullmatch(
        r"echo ([A-Za-z0-9+/=]+) \| base64 -d > /tmp/pxe-disk-guard.sh && (.+)", hooks[0]
    )
    if not match or not match[2].endswith(" " + PARTMAN_LOCK) or base64.b64decode(match[1], validate=True) != guard.replace(b"__BOOTMODE__", b""):
        raise ValueError("the embedded guided disk guard differs from the application candidate")
    args = shlex.split(match[2].removesuffix(PARTMAN_LOCK))
    identity = base64.b64encode(wwid.encode()).decode()
    phase = f"http://{server}/api/task-phase?task=install&mac={client_mac}"
    if (len(args) != 7 or args[:3] != ["/bin/sh", "/tmp/pxe-disk-guard.sh", "remap"]
            or args[3] != phase
            or args[4:6] != ["default", f"http://{server}/static-bin/smartctl"]
            or not re.fullmatch(r"/dev/sd[a-z]+:wwid=" + re.escape(identity), args[6])):
        raise ValueError("the rendered hook is not the expected single-disk Hyper-V plan")
    expected = (f"echo {match[1]} | base64 -d > /tmp/pxe-disk-guard.sh && "
                f"/bin/sh /tmp/pxe-disk-guard.sh remap '{phase}' 'default' "
                f"'{args[5]}' '{args[6]}' {PARTMAN_LOCK}")
    if hooks[0] != expected:
        raise ValueError("the candidate used unexpected shell quoting")
    return expected


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def prepare_initrd(source, dest):
    with tempfile.TemporaryDirectory(prefix="pxe-partman-overlay-") as directory:
        root = Path(directory)
        for script, member in ARTIFACTS.items():
            output = root / member
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(FIXTURE / script, output)
            output.chmod(0o755)
        members = ["./" + str(path.relative_to(root)) for path in sorted(root.rglob("*"))]
        with tempfile.TemporaryFile() as archive, dest.open("xb") as combined:
            subprocess.run(["cpio", "-o", "--format", "newc"], cwd=root,
                           input=("\n".join(members) + "\n").encode(), stdout=archive,
                           stderr=subprocess.PIPE, check=True)
            with source.open("rb") as stream:
                shutil.copyfileobj(stream, combined)
            archive.seek(0)
            with gzip.GzipFile(fileobj=combined, mode="wb", mtime=0) as overlay:
                shutil.copyfileobj(archive, overlay)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES, required=True)
    parser.add_argument("--source-commit", required=True, help="full application SHA from the verified artifact")
    parser.add_argument("--client-mac", required=True, type=str.lower)
    parser.add_argument("--target-wwid", required=True, type=str.upper)
    parser.add_argument("--witness-wwid", required=True, type=str.upper)
    parser.add_argument("--server", required=True, type=IPv4Address)
    parser.add_argument("--rendered-preseed", required=True, type=Path)
    parser.add_argument("--initrd", required=True, type=Path)
    parser.add_argument("--initrd-sha256", required=True)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if not re.fullmatch(r"[a-f0-9]{40}", args.source_commit):
        parser.error("the full application commit SHA is required")
    if not re.fullmatch(r"(?:[a-f0-9]{2}:){5}[a-f0-9]{2}", args.client_mac):
        parser.error("a complete client MAC is required")
    identities = (args.target_wwid, args.witness_wwid)
    if (len(set(identities)) != 2 or not all(WWID.fullmatch(value) and value != "NAA." + "0" * 32
                                              for value in identities)):
        parser.error("two different nonzero guest-observed Hyper-V NAA identities are required")
    if sha256(args.initrd) != args.initrd_sha256:
        parser.error("the initrd differs from the verified media")
    guard = application_guard(args.source_commit)
    command = validate_hook(args.rendered_preseed.read_text(), identities[0], args.server, args.client_mac, guard)
    args.output.mkdir(mode=0o700, exist_ok=False)
    prepare_initrd(args.initrd, args.output / "initrd.gz")
    # Use the product hook alone. The fixture never carries product credentials,
    # post-install callbacks, LVM/RAID preparation, or a full-install late command.
    hook = shlex.join(("/usr/lib/pxe-fixture/hook", args.case, *identities, args.client_mac, command))
    seed = (FIXTURE / "preseed.cfg").read_text().replace("@SERVER@", str(args.server))
    (args.output / "preseed.cfg").write_text(seed + f"d-i partman/early_command string {hook}\n")
    print(f"Application: {args.source_commit}; hook SHA-256: {hashlib.sha256(command.encode()).hexdigest()}")
    for path in sorted(args.output.iterdir()):
        print(f"{sha256(path)}  {path.name}")


if __name__ == "__main__":
    main()
