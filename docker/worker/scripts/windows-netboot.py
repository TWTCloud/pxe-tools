#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Prepare one shared x64 WinPE and installation image per approved ISO."""

import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
from xml.etree import ElementTree

WIMBOOT_URL = "https://github.com/ipxe/wimboot/releases/download/v2.9.0/wimboot"
WIMBOOT_SHA256 = "5f067ccdc4d084d5bf77b6c853bd0f8402dfc2b4cd1b103d358993ae97fae8e3"
WIMBOOT_HOSTS = {"github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"}
BOOT_WIM_MAX = 2 * 1024**3
WIM_INFO_MAX = 1024 * 1024


MICROSOFT_ISO_HOSTS = {
    "software.download.prss.microsoft.com",
    "software-static.download.prss.microsoft.com",
}


def microsoft_iso_path(path):
    return re.fullmatch(r"/dbazure/[A-Za-z0-9._-]+\.iso", path, re.IGNORECASE) is not None


def editions(image, stage, error):
    xml = stage / "windows-editions.xml"
    subprocess.run(["wimlib-imagex", "info", image, f"--extract-xml={xml}"],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    with xml.open("rb") as stream:
        raw = stream.read(WIM_INFO_MAX + 1)
    if not raw or len(raw) > WIM_INFO_MAX or b"<!DOCTYPE" in raw.replace(b"\0", b"").upper():
        raise error("Les métadonnées de l’image Windows sont invalides.")
    try:
        info = ElementTree.fromstring(raw)
    except ElementTree.ParseError:
        raise error("Les métadonnées de l’image Windows sont illisibles.") from None
    result = {}
    for item in info.findall("IMAGE"):
        if item.findtext("WINDOWS/ARCH") != "9":
            continue
        index = item.get("INDEX", "")
        name = (item.findtext("DISPLAYNAME") or item.findtext("NAME") or "").strip()
        identifier = item.findtext("WINDOWS/EDITIONID") or item.findtext("FLAGS") or ""
        if (not re.fullmatch(r"[1-9][0-9]{0,2}", index) or int(index) > 128 or int(index) in result
                or not re.fullmatch(r"[A-Za-z0-9]{1,40}", identifier)
                or not 0 < len(name.encode("utf-8")) <= 120 or not name.isprintable()):
            raise error("Une édition ou un index de l’image Windows x64 est invalide.")
        result[int(index)] = {"index": int(index), "id": identifier, "label": name}
    if not result:
        raise error("Cette image ne contient aucune édition Windows x64.")
    return [result[key] for key in sorted(result)]


def ready(location, digest):
    if location.is_symlink():
        return False
    try:
        record = location / "media.json"
        info = record.lstat()
        if not stat.S_ISREG(info.st_mode) or not 0 < info.st_size <= 32768:
            return False
        manifest = json.loads(record.read_text(encoding="utf-8"))
        image = manifest["install_image"]
        if manifest["iso_sha256"] != digest or manifest["arch"] != "amd64" or image not in ("install.wim", "install.esd"):
            return False
        for name, size in ((image, manifest["install_size"]), ("boot.wim", manifest["boot_size"]),
                           ("wimboot", manifest["wimboot_size"])):
            status = (location / name).lstat()
            if not stat.S_ISREG(status.st_mode) or status.st_size != size or size <= 0:
                return False
        return bool(manifest["editions"])
    except (OSError, ValueError, KeyError, TypeError):
        return False


def prepare(iso, install, stage, destination, download, fingerprint, error):
    if destination.exists() or destination.is_symlink():
        if ready(destination, install["iso_sha256"]):
            return "Média Windows x64 déjà prêt · WinPE partagé et éditions détectées."
        raise error("Le média Windows partagé en cache est incomplet.")

    listing = subprocess.check_output(["7z", "l", "-slt", iso], text=True)
    entries = [
        block.splitlines() for block in listing.split("\n\n")
        if any(line.lower() == "path = sources/boot.wim" for line in block.splitlines())
    ]
    if not entries:
        return None
    if len(entries) != 1:
        raise error("L’ISO ne contient pas un fichier WinPE unique.")
    entry = next(line[7:] for line in entries[0] if line.lower() == "path = sources/boot.wim")
    raw_size = next((line[7:] for line in entries[0] if line.startswith("Size = ")), "")
    if not raw_size.isascii() or not raw_size.isdecimal() or not 0 < int(raw_size) <= BOOT_WIM_MAX:
        raise error("La taille du fichier WinPE est invalide.")
    boot_size = int(raw_size)
    if shutil.disk_usage(stage).free < boot_size + 2 * 1024**2:
        raise error("Espace insuffisant pour extraire WinPE.")

    image = Path(install["path"])
    choices = editions(image, stage, error)
    prepared = stage / "windows-netboot"
    prepared.mkdir()
    boot = prepared / "boot.wim"
    with boot.open("xb") as output:
        subprocess.run(["7z", "x", "-so", "-spd", iso, entry], stdout=output, check=True)
    with boot.open("rb") as stream:
        if boot.stat().st_size != boot_size or stream.read(8) != b"MSWIM\0\0\0":
            raise error("Le fichier WinPE extrait est invalide.")

    loader = download(WIMBOOT_URL, prepared / "wimboot", WIMBOOT_HOSTS, limit=2 * 1024**2)
    if fingerprint(loader) != WIMBOOT_SHA256:
        raise error("Le chargeur iPXE diffère de sa révision vérifiée.")
    os.link(image, prepared / image.name)
    boot.chmod(0o444)
    loader.chmod(0o444)
    record = {
        "iso_sha256": install["iso_sha256"],
        "arch": "amd64",
        "editions": choices,
        "install_image": image.name,
        "install_sha256": install["install_sha256"],
        "install_size": install["size"],
        "boot_sha256": fingerprint(boot),
        "boot_size": boot_size,
        "wimboot_size": loader.stat().st_size,
    }
    manifest = prepared / "media.json"
    manifest.write_text(json.dumps(record) + "\n", encoding="utf-8")
    manifest.chmod(0o444)
    prepared.chmod(0o755)
    prepared.rename(destination)
    return "Média Windows x64 prêt · WinPE partagé et éditions détectées."
