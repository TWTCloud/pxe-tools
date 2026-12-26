#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Prepare one shared x64 WinPE and installation image per approved ISO."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
from urllib.parse import parse_qsl, urlsplit
from xml.etree import ElementTree

WIMBOOT_URL = "https://github.com/ipxe/wimboot/releases/download/v2.9.0/wimboot"
WIMBOOT_SHA256 = "5f067ccdc4d084d5bf77b6c853bd0f8402dfc2b4cd1b103d358993ae97fae8e3"
WIMBOOT_HOSTS = {"github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"}
IPXE_URL = "https://github.com/ipxe/ipxe/releases/download/v2.0.0/ipxeboot.tar.gz"
IPXE_SHA256 = "01a526d4cc791fc30362259c609d6c506cc64a7bdff51b9a5eb788354e17eee1"
IPXE_FILES = {
    "ipxe-shim.efi": ("shimx64.efi", "83ad71c7d4f2cf328b75b653d09bf3bea5f29bee2e67ca058f37d83c07133885"),
    "ipxe.efi": ("ipxe.efi", "6558e37887516b246d6a97122e8d18bedfe4197b7ba7f67bf1bf102a16678d33"),
}
IPXE_DIRECTORY = "windows-x64"
WINDOWS_HOSTS = Path("/run/pxe-tools-windows-hosts")
# Microsoft's own network boot, without any third-party loader. Every file comes from boot.wim.
MICROSOFT_LOADER = f"{IPXE_DIRECTORY}/bootmgfw.efi"
MICROSOFT_SOURCES = {
    "bootmgfw.efi": ("windows/boot/efi/bootmgfw.efi", b"MZ"),
    "BCD": ("windows/boot/dvd/efi/bcd", b"regf"),
    "boot.sdi": ("windows/boot/dvd/efi/boot.sdi", b"$SDI"),
}
BCD_PATHS = ("\\sources\\boot.wim", "\\boot\\boot.sdi")
# The boot manager and the BCD spell the directory differently, and TFTP keeps the case.
MICROSOFT_TREE = {
    MICROSOFT_LOADER: "bootmgfw.efi",
    "Boot/BCD": "BCD", "boot/BCD": "BCD",
    "Boot/boot.sdi": "boot.sdi", "boot/boot.sdi": "boot.sdi",
    "sources/boot.wim": "boot.wim",
}
BOOT_WIM_MAX = 2 * 1024**3
WIM_INFO_MAX = 1024 * 1024


MICROSOFT_FILE_HOSTS = {
    "software.download.prss.microsoft.com",
    "software-static.download.prss.microsoft.com",
}
# Evaluation Center links reach the file hosts through these Microsoft redirectors.
MICROSOFT_ISO_HOSTS = MICROSOFT_FILE_HOSTS | {"go.microsoft.com", "aka.ms"}
ISO_FILE = r"[A-Za-z0-9._-]+\.iso"
EVALUATION_FILE = re.compile(rf"/(?:dbazure|sg/download)/[A-Za-z0-9-]{{1,64}}/{ISO_FILE}", re.IGNORECASE)
FWLINK_PARAMETERS = {
    "linkid": r"[0-9]{1,10}", "clcid": r"0x[0-9a-f]{1,4}", "culture": r"[a-z]{2}-[a-z]{2}", "country": r"[a-z]{2}",
}


def fwlink(parsed):
    if re.fullmatch(r"/fwlink(?:/p)?/?", parsed.path) is None:
        return False
    try:
        pairs = parse_qsl(parsed.query, keep_blank_values=True, strict_parsing=True)
    except ValueError:
        return False
    keys = [key.lower() for key, _ in pairs]
    return ("linkid" in keys and len(keys) == len(set(keys))
            and all(key in FWLINK_PARAMETERS and re.fullmatch(FWLINK_PARAMETERS[key], value, re.IGNORECASE)
                    for key, (_, value) in zip(keys, pairs)))


def evaluation_center_link(url):
    parsed = urlsplit(url) if isinstance(url, str) else url
    if parsed.hostname == "go.microsoft.com":
        return fwlink(parsed)
    return parsed.hostname in MICROSOFT_FILE_HOSTS and EVALUATION_FILE.fullmatch(parsed.path) is not None


def microsoft_iso_url(parsed):
    if parsed.hostname == "aka.ms":
        return not parsed.query and re.fullmatch(r"/[A-Za-z0-9-]{1,64}", parsed.path) is not None
    return evaluation_center_link(parsed) or (
        parsed.hostname in MICROSOFT_FILE_HOSTS and re.fullmatch(rf"/dbazure/{ISO_FILE}", parsed.path, re.IGNORECASE) is not None
    )


def signed_ipxe(data, fingerprint):
    for name, (_, digest) in IPXE_FILES.items():
        path = data / name
        try:
            info = path.lstat()
        except FileNotFoundError:
            return False
        if (not stat.S_ISREG(info.st_mode) or not 0 < info.st_size <= 2 * 1024**2
                or fingerprint(path) != digest):
            return False
    return True


def prepare_ipxe(destination, stage, download, fingerprint, error):

    if signed_ipxe(destination, fingerprint):
        return
    archive = download(IPXE_URL, stage / "ipxeboot.tar.gz", WIMBOOT_HOSTS, limit=16 * 1024**2)
    if fingerprint(archive) != IPXE_SHA256:
        raise error("L’archive iPXE signée diffère de sa révision vérifiée.")

    with tarfile.open(archive, "r:gz") as signed:
        for name, (member, expected) in IPXE_FILES.items():
            entry = signed.getmember(f"ipxeboot/x86_64-sb/{member}")
            if not entry.isfile() or not 0 < entry.size <= 2 * 1024**2:
                raise error("Le chargeur iPXE signé est invalide.")
            output = stage / name
            with signed.extractfile(entry) as stream, output.open("xb") as target:
                shutil.copyfileobj(stream, target)
            if fingerprint(output) != expected:
                raise error("Le binaire iPXE signé diffère de sa révision vérifiée.")
            output.chmod(0o444)
    for name in IPXE_FILES:
        os.replace(stage / name, destination / name)


def wim_xml(image):
    """Read the XML block of a WIM or ESD file, which the format stores uncompressed."""
    with Path(image).open("rb") as stream:
        header = stream.read(96)
        size = int.from_bytes(header[72:79], "little")
        if (len(header) != 96 or header[:8] != b"MSWIM\0\0\0" or header[79] & 0x04
                or not 0 < size <= WIM_INFO_MAX):
            raise ValueError("unreadable WIM header")
        stream.seek(int.from_bytes(header[80:88], "little"))
        data = stream.read(size)
    if len(data) != size:
        raise ValueError("truncated WIM metadata")
    return data


def editions(image, stage, error):
    xml = stage / "windows-editions.xml"
    if shutil.which("wimlib-imagex"):
        subprocess.run(["wimlib-imagex", "info", image, f"--extract-xml={xml}"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    else:
        # EL10 has no wimlib package.
        try:
            xml.write_bytes(wim_xml(image))
        except (OSError, ValueError, OverflowError):
            raise error("Les métadonnées de l’image Windows sont illisibles.") from None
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
        # The Desktop Experience image already says so; the Core one does not.
        if item.findtext("WINDOWS/INSTALLATIONTYPE") == "Server Core":
            name += " · Server Core"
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


def prepare(iso, listing, install, stage, destination, download, fingerprint, error, prepare_loader):
    if destination.exists() or destination.is_symlink():
        if ready(destination, install["iso_sha256"]):
            return "Média Windows x64 déjà prêt · WinPE partagé et éditions détectées."
        raise error("Le média Windows partagé en cache est incomplet.")

    archive_type, paths = listing
    entries = [
        block.splitlines() for block in paths.split("\n\n")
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
        subprocess.run(["7z", "x", "-so", "-spd", archive_type, iso, entry], stdout=output, check=True)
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
    prepare_loader()
    prepared.rename(destination)
    return "Média Windows x64 prêt · WinPE partagé et éditions détectées."


def integer(data, start, length):
    return int.from_bytes(data[start:start + length], "little")


def boot_image(image, error):
    """Return the boot index and the number of images of a WIM."""
    with image.open("rb") as stream:
        header = stream.read(208)
    images, index = integer(header, 44, 4), integer(header, 120, 4)
    if len(header) != 208 or header[:8] != b"MSWIM\0\0\0" or not 1 <= index <= images:
        raise error("L’image WinPE ne désigne aucune image de démarrage.")
    return index, images


def metadata_entry(metadata, path):
    """Find a file in uncompressed WIM metadata, from the root directory entry."""
    entry = integer(metadata, 0, 4) + 7 & ~7
    for part in path.split("/"):
        position = integer(metadata, entry + 16, 8)
        while True:
            length = integer(metadata, position, 8)
            if not length:
                raise ValueError(path)
            name = metadata[position + 102:position + 102 + integer(metadata, position + 100, 2)]
            if name.decode("utf-16-le") == part:
                entry = position
                break
            streams = integer(metadata, position + 96, 2)
            position += length
            for _ in range(streams):
                position += integer(metadata, position, 8)
    return entry


def windows_attributes(image, paths, error):
    """Replace the Unix mode that 7z stores in the attributes of the files it adds."""
    with image.open("r+b") as stream:
        header = stream.read(208)
        # 7z writes the metadata of a changed image and the lookup table uncompressed.
        if header[55] & 0x04 or header[103] & 0x04:
            raise error("L’image WinPE modifiée est illisible.")
        location = integer(header, 104, 8)
        stream.seek(location)
        metadata = bytearray(stream.read(integer(header, 96, 7)))
        for path in paths:
            entry = metadata_entry(metadata, path)
            metadata[entry + 8:entry + 12] = (0x20).to_bytes(4, "little")
            # Windows expects the creation and access times too.
            metadata[entry + 40:entry + 56] = metadata[entry + 56:entry + 64] * 2
        stream.seek(location)
        stream.write(metadata)
        table = integer(header, 56, 8)
        stream.seek(table)
        lookup = stream.read(integer(header, 48, 7))
        record = next(at for at in range(0, len(lookup), 50) if integer(lookup, at + 8, 8) == location)
        stream.seek(table + record + 30)
        stream.write(hashlib.sha1(metadata).digest())


def microsoft_boot(source, files, stage, error):
    """Build in `stage` what bootmgfw.efi reads over TFTP; `files` go to System32."""
    index, images = boot_image(source, error)
    if shutil.disk_usage(stage).free < 2 * source.stat().st_size + 64 * 1024**2:
        raise error("Espace insuffisant pour préparer WinPE.")
    listing = subprocess.check_output(["7z", "l", "-slt", "-ba", source], encoding="utf-8")
    paths = {line[7:].casefold(): line[7:] for line in listing.splitlines() if line.startswith("Path = ")}
    prefix = f"{index}/" if images > 1 else ""

    for name, (member, signature) in MICROSOFT_SOURCES.items():
        entry = paths.get(prefix + member)
        if entry is None:
            raise error(f"WinPE ne contient pas {name}.")
        with (stage / name).open("xb") as output:
            subprocess.run(["7z", "x", "-so", "-spd", source, entry], stdout=output, check=True)
        with (stage / name).open("rb") as stream:
            if stream.read(len(signature)) != signature:
                raise error(f"Le fichier {name} de WinPE est invalide.")
    store = (stage / "BCD").read_bytes().lower()
    if any(path.encode("utf-16-le") not in store for path in BCD_PATHS):
        raise error("Le BCD de WinPE ne désigne pas les fichiers de démarrage attendus.")

    system = paths.get(f"{prefix}windows/system32")
    if system is None:
        raise error("WinPE ne contient pas System32.")
    image = stage / "boot.wim"
    shutil.copyfile(source, image)
    added = [paths.get(f"{system}/{name}".casefold(), f"{system}/{name}") for name in files]
    with tempfile.TemporaryDirectory(dir=stage) as tree:
        for path, content in zip(added, files.values()):
            target = Path(tree) / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(content)
        subprocess.run(["7z", "a", "-twim", "-spd", "-bd", "-y", image, *added],
                       cwd=tree, stdout=subprocess.DEVNULL, check=True)
    if boot_image(image, error) != (index, images):
        raise error("L’image WinPE modifiée ne démarre plus la même image.")
    windows_attributes(image, [path[len(prefix):] for path in added], error)
