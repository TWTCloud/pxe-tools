# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare verified upstream Proxmox media with the vendor's assistant."""

from contextlib import ExitStack
from ipaddress import IPv4Address
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory

from local_disk import on_local_disk
from retained_iso import RECORD, matches, retain, volume_path

LEGACY_VERSION = "9.2-1"
ASSISTANT = "9.2.13"
ISO_HOST = "download.proxmox.com"
ASSISTANT_HASH = {
    "amd64": "fc5323e06655b8a188e97949562e991f052de23c47ce128c3d400852c0e25598",
    "arm64": "62c232d562bdf246738e0f5d7fa9471f6c2010cb4a4543db7038217209eb4780",
}


def prepare(request, root, download, fingerprint, directory, sign_kernel, error, progress, iso_storage=None):
    arch = request["source"]
    version = request.get("proxmox_version", LEGACY_VERSION)
    family = request["kind"]
    backup = family == "proxmox-backup"
    sha256 = request["sha256"]
    address, port, pin = request["profile"].split(":")
    ip = IPv4Address(address)
    if (family not in ("proxmox", "proxmox-backup")
            or arch not in ("amd64", "arm64") or request["remote"]
            or (backup and (arch != "amd64" or not re.fullmatch(r"4\.[1-9][0-9]{0,3}-(?:0|[1-9][0-9]{0,3})", version)))
            or not re.fullmatch(r"[0-9]{1,4}\.[0-9]{1,4}-[0-9]{1,4}", version)
            or not re.fullmatch(r"[0-9a-f]{64}", sha256)
            or ip.is_unspecified or ip.is_loopback or ip.is_multicast or not 0 < int(port) <= 65535
            or len(pin) != 64 or any(c not in "0123456789abcdef" for c in pin)):
        raise error("Configuration du média Proxmox invalide.")
    host_arch = {"x86_64": "amd64", "aarch64": "arm64"}.get(platform.machine())
    if host_arch is None or not all(shutil.which(tool) for tool in ("xorriso", "dpkg-deb")):
        raise error("La préparation Proxmox nécessite xorriso et dpkg-deb sur un serveur amd64 ou ARM64.")
    title, prefix, iso_host, answer = (
        ("Proxmox Backup Server", "proxmox-backup-server", "enterprise.proxmox.com", "backup/answer")
        if backup else ("Proxmox VE", "proxmox-ve", ISO_HOST, "answer")
    )
    parent = directory(root, f"netboot/{family}/{version}")
    target = parent / arch
    marker = target / ".managed-answer"
    metadata = json.dumps({"pin": pin, "authority": f"{ip}:{port}", "source_sha256": sha256}, sort_keys=True)
    identity = (family, version, arch)
    cached_iso = (target / "source.iso" if iso_storage is None
                  else volume_path(iso_storage, identity, directory))
    if target.is_dir() and not target.is_symlink():
        record = target / RECORD
        if (marker.is_file() and not marker.is_symlink() and marker.read_text() == metadata
                and all(asset.is_file() and not asset.is_symlink() and asset.stat().st_size
                        for asset in (target / "linux", target / "initrd.gz", cached_iso))
                # An ISO changed on its volume is not served any more: prepare it again.
                and (not record.exists() and not record.is_symlink() if iso_storage is None
                     else matches(record, iso_storage, cached_iso))):
            sign_kernel(target / "linux")
            return f"{title} {version} {arch} est déjà prêt."
        # Do not overwrite externally prepared media under the same version and architecture.
        if not marker.is_file() or marker.is_symlink():
            raise error("Ce média Proxmox existe déjà. Retirez le média préparé manuellement avant de réessayer.")
    expected_size = 8 * 1024**3
    # The assistant reads the ISO again after its check, so a share never holds it in between.
    shared = iso_storage is not None and not on_local_disk(iso_storage)
    volumes = [parent] if iso_storage is None else [iso_storage, parent] if shared else [iso_storage]
    if any(shutil.disk_usage(volume).free < expected_size for volume in volumes):
        raise error("Prévoyez au moins 8 Gio libres pour préparer l’installateur Proxmox.")
    # Stage privately on the same filesystem as the serving tree.
    with ExitStack() as temporary:
        stage = Path(temporary.enter_context(TemporaryDirectory(prefix=".proxmox-", dir=parent)))
        download_stage = stage
        if iso_storage is not None and not shared:
            download_stage = Path(temporary.enter_context(
                TemporaryDirectory(prefix=".pxe-iso-", dir=iso_storage)
            ))
        iso_name = f"{prefix}_{version}{'-arm64' if arch == 'arm64' else ''}.iso"
        progress(15)
        iso = download(f"https://{iso_host}/iso/{iso_name}", download_stage / iso_name, {iso_host}, progress)
        progress(85)
        if fingerprint(iso) != sha256:
            raise error("L’empreinte de l’ISO Proxmox diffère de celle publiée par l’éditeur.")
        progress(88)
        pkg = f"proxmox-auto-install-assistant_{ASSISTANT}_{host_arch}.deb"
        package = download(
            f"https://download.proxmox.com/debian/pve/dists/trixie/pve-no-subscription/binary-{host_arch}/{pkg}",
            stage / pkg, {"download.proxmox.com"},
        )
        if fingerprint(package) != ASSISTANT_HASH[host_arch]:
            raise error("L’empreinte de l’assistant Proxmox est invalide.")
        progress(90)
        extract = stage / "assistant"
        subprocess.run(["dpkg-deb", "-x", package, extract], check=True, capture_output=True)
        output = download_stage / "output"
        output.mkdir()
        subprocess.run([
            extract / "usr/bin/proxmox-auto-install-assistant", "prepare-iso", iso,
            "--fetch-from", "http", "--url", f"https://{ip}:{port}/pxe/proxmox/{answer}",
            "--cert-fingerprint", pin, "--pxe", "--output", output,
        ], check=True, capture_output=True)
        prepared = list(output.glob("*.iso"))
        if len(prepared) != 1:
            raise error("L’assistant Proxmox a produit un média incomplet.")
        publication = output if iso_storage is None else stage / "publication"
        publication.mkdir(exist_ok=True)
        for original, name in [(output / "vmlinuz", "linux"), (output / "initrd.img", "initrd.gz"),
                               (prepared[0], "source.iso")]:
            if not original.is_file() or original.is_symlink() or not original.stat().st_size:
                raise error("L’assistant Proxmox a produit un fichier de démarrage invalide.")
            if name == "source.iso" and iso_storage is not None:
                continue
            if publication == output:
                original.rename(publication / name)
            else:
                shutil.copyfile(original, publication / name)
            if name == "linux":
                sign_kernel(publication / name)
            (publication / name).chmod(0o444)
        progress(95)
        (publication / ".managed-answer").write_text(metadata)
        if iso_storage is not None:
            retain(prepared[0], iso_storage, identity, publication / RECORD, directory)
        if target.exists():
            target.rename(stage / "previous")
        try:
            publication.rename(target)
        except OSError:
            if (stage / "previous").exists():
                (stage / "previous").rename(target)
            raise
    return f"{title} {version} {arch} prêt dans le menu PXE."
