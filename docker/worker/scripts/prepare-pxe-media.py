#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare an approved media file in the root-owned PXE store."""
from configparser import ConfigParser, Error as ConfigError
from contextlib import ExitStack, closing, contextmanager
import errno
import fcntl
from http.client import HTTPException, HTTPSConnection
import importlib.util
import ipaddress
import json
import os
from pathlib import Path
import pwd
import re
import shutil
import socket
import ssl
import stat
import subprocess
import sys
import tempfile
from time import monotonic
from urllib.parse import urlencode, urljoin, urlsplit
from zipfile import BadZipFile, ZipFile


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    if spec is None or spec.loader is None:
        raise RuntimeError("Media preparation files are missing")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


native = load("native_media", "validate-native-runtime.py")
windows = load("windows_media", "cache-windows-image.py")
windows_netboot = load("windows_netboot", "windows-netboot.py")
local_disk = load("local_disk", "local_disk.py")
atomic_publish = load("atomic_publish", "atomic_publish.py")
SHA256 = windows.SHA256
CHUNK = 1024 * 1024
MAX_MEDIA = 64 * 1024**3
BOOT_ASSETS = {"wimboot": "wimboot_sha256", "BCD": "bcd_sha256",
               "boot.sdi": "boot_sdi_sha256", "boot.wim": "winpe_sha256"}
RHEL_FILES = {".treeinfo", ".discinfo", "media.repo", "RPM-GPG-KEY-redhat-release",
              "RPM-GPG-KEY-redhat-beta", "images/install.img", "images/efiboot.img",
              "images/pxeboot/vmlinuz", "images/pxeboot/initrd.img"}
RHEL_PREFIXES = ("BaseOS/", "AppStream/")
REDHAT_CDN_HOSTS = {"access.cdn.redhat.com", "cdn.redhat.com"}
REDHAT_JSON_LIMIT = 64 * 1024
REDHAT_DOWNLOADS = "https://developers.redhat.com/products/rhel/download"
REDHAT_CHECKSUM = re.compile(r'class="product-version__checksum">SHA-256 checksum: ([0-9a-f]{64})</span>')
REDHAT_DVD = re.compile(r'data-analytics-fileName="rhel-(?:baseos-)?9\.[0-9]{1,2}-(?:x86_64|aarch64)-dvd\.iso"')
RHEL_KERNEL = "images/pxeboot/vmlinuz"
RHEL_BOOT = ("images/install.img", RHEL_KERNEL, "images/pxeboot/initrd.img")


class MediaError(Exception):
    """A failure that can be displayed without leaking paths or URLs."""


class TransferInterrupted(MediaError):
    pass

@contextmanager
def windows_step(label, hint):
    try:
        yield
    except windows.ImageFormatError as error:
        raise MediaError(str(error)) from None
    except MediaError:
        raise
    except OSError as error:
        if error.errno in (errno.ENOSPC, errno.EDQUOT):
            raise MediaError(f"{label} : espace insuffisant dans le stockage PXE.") from None
        if error.errno in (errno.EACCES, errno.EPERM, errno.EROFS):
            raise MediaError(f"{label} : le stockage PXE refuse l’accès en écriture.") from None
        raise MediaError(f"{label} : {hint}") from None
    except (HTTPException, ValueError, KeyError, TypeError, subprocess.SubprocessError):
        raise MediaError(f"{label} : {hint}") from None


def directory(root, relative):
    native.ensure_http_tree(root, relative)
    return root / relative


class PublicHttpsConnection(HTTPSConnection):
    def connect(self):
        answers = socket.getaddrinfo(self.host, 443, type=socket.SOCK_STREAM)
        addresses = [answer[4][0] for answer in answers]
        parsed = [ipaddress.ip_address(address) for address in addresses]
        parsed = [getattr(address, "ipv4_mapped", None) or address for address in parsed]
        if not parsed or any(not address.is_global or address.is_multicast or address.is_reserved
                             or getattr(address, "is_site_local", False) for address in parsed):
            raise MediaError("Le téléchargement doit pointer vers une adresse publique.")
        # Resolve once and use that exact address, retaining the DNS name for TLS.
        for address in dict.fromkeys(addresses):
            try:
                stream = socket.create_connection((address, 443), timeout=self.timeout)
            except OSError:
                continue
            try:
                self.sock = ssl.create_default_context().wrap_socket(stream, server_hostname=self.host)
                return
            except BaseException:
                stream.close()
                raise
        raise OSError("Connexion impossible")


def copy_bounded(source, destination, limit, report=None, *, host=None):
    written = 0
    while True:
        try:
            chunk = source.read(CHUNK)
        except (OSError, HTTPException):
            if host is None:
                raise
            raise TransferInterrupted(f"Le téléchargement depuis {host} a été interrompu.") from None
        if not chunk:
            break
        written += len(chunk)
        if written > limit:
            raise MediaError("La taille du média dépasse la limite de préparation.")
        destination.write(chunk)
        if report is not None:
            report(written)
    return written


@contextmanager
def media_response(url, hosts, *, method="GET", headers=None, timeout=30, validate_url=None, final_hosts=None):
    for _ in range(6):
        parsed = urlsplit(url)
        if (len(url) > 4096 or parsed.scheme != "https" or not parsed.hostname
                or hosts is not None and parsed.hostname not in hosts
                or not re.fullmatch(r"[a-z0-9.-]+", parsed.hostname)
                or parsed.username is not None or parsed.password is not None
                or parsed.port not in (None, 443) or parsed.fragment or "\\" in url
                or validate_url is not None and not validate_url(parsed)):
            raise MediaError("L’hôte HTTPS de la source ou de sa redirection est refusé.")
        resource = parsed.path or "/"
        if parsed.query:
            resource += "?" + parsed.query
        with closing(PublicHttpsConnection(parsed.hostname, timeout=timeout)) as connection:
            try:
                connection.request(method, resource, **({"headers": headers} if headers else {}))
                response = connection.getresponse()
            except (OSError, HTTPException):
                raise TransferInterrupted(f"Le serveur de téléchargement {parsed.hostname} ne répond pas.") from None
            if response.status in (301, 302, 303, 307, 308) and response.getheader("Location"):
                url = urljoin(url, response.getheader("Location"))
                continue
            # Redirectors may lead to the file but never serve it themselves.
            if final_hosts is not None and parsed.hostname not in final_hosts:
                raise MediaError("L’hôte HTTPS de la source ou de sa redirection est refusé.")
            yield response, parsed.hostname
            return
    raise MediaError("La source HTTPS a fourni trop de redirections.")


def download(url, target, hosts, progress=None, *, limit=MAX_MEDIA, validate_url=None, final_hosts=None, transfer=None,
             resume=False):
    offset = target.stat().st_size if resume and target.exists() else 0
    headers = {"Range": f"bytes={offset}-"} if offset else None
    with media_response(url, hosts, headers=headers, validate_url=validate_url, final_hosts=final_hosts) as (response, host):
        if resume and response.status in (408, 429, 500, 502, 503, 504, 522, 524):
            raise TransferInterrupted(f"Le serveur de téléchargement {host} ne répond pas.")
        if response.status != 200 and not (response.status == 206 and offset):
            raise MediaError(f"Le serveur {host} ne fournit pas le média demandé.")
        length = response.getheader("Content-Length")
        if length is not None and (not length.isdecimal() or int(length) > limit):
            raise MediaError("La taille annoncée du média dépasse la limite de préparation.")
        length = int(length) if length is not None else None
        space = shutil.disk_usage(target.parent).free if offset or length else 0
        if response.status == 206 and offset:
            part = re.fullmatch(r"bytes ([0-9]+)-([0-9]+)/([0-9]+)", response.getheader("Content-Range") or "")
            if not part:
                raise MediaError("La reprise du téléchargement du média est indisponible.")
            start, end, total = map(int, part.groups())
            if start != offset or end < start or end + 1 != total or length not in (None, total - offset):
                raise MediaError("La reprise du téléchargement du média est indisponible.")
            length = total
        else:
            space += offset
            offset = 0
        if length and length > limit:
            raise MediaError("La taille annoncée du média dépasse la limite de préparation.")
        if length and length - offset > space:
            raise MediaError("Espace insuffisant pour télécharger le média.")
        report = None
        if progress is not None and length:
            last = 15

            def report(written):
                nonlocal last
                percent = min(80, 15 + 5 * (13 * written // length))
                if percent > last:
                    last = percent
                    progress(percent)

        if transfer is not None:
            report_phase = report
            last_transfer = monotonic()
            transfer(0, length)

            def report(written):
                nonlocal last_transfer
                if report_phase is not None:
                    report_phase(written)
                now = monotonic()
                if now - last_transfer >= 1:
                    last_transfer = now
                    transfer(written, length)

        mode = "ab" if offset else ("wb" if resume else "xb")
        with target.open(mode) as destination:
            size = offset + copy_bounded(response, destination, limit - offset, report, host=host)
        if size == offset or length is not None and size != length:
            raise TransferInterrupted("Le téléchargement du média est incomplet.")
        if transfer is not None:
            transfer(size, length)
        return target


def probe_iso(url):
    try:
        with media_response(url, None, method="HEAD", timeout=10) as (response, _):
            length = response.getheader("Content-Length") or ""
            if response.status == 200 and re.fullmatch(r"[1-9][0-9]{0,14}", length):
                return int(length)
    except TransferInterrupted:
        pass
    with media_response(url, None, headers={"Range": "bytes=0-0"}, timeout=10) as (response, _):
        part = re.fullmatch(r"bytes 0-0/([1-9][0-9]{0,14})", response.getheader("Content-Range") or "")
        return int(part[1]) if response.status == 206 and part else 0


def download_iso(url, target, limit):
    for attempt in range(4):
        try:
            return download(url, target, None, limit=limit, resume=True)
        except TransferInterrupted:
            if attempt == 3:
                raise


def redhat_json(host, method, resource, *, body=None, headers=None, denied):
    # Never follow a redirect from a request carrying a Red Hat credential.
    try:
        with closing(PublicHttpsConnection(host, timeout=30)) as connection:
            connection.request(method, resource, body=body, headers=headers or {})
            response = connection.getresponse()
            if response.status in (400, 401, 403):
                raise MediaError(denied)
            if response.status == 404 and method == "GET":
                raise MediaError("Ce DVD est indisponible via l’API Red Hat. Vérifiez l’accès du compte ou importez le DVD.")
            if response.status != 200:
                raise MediaError("Le service Red Hat est indisponible. Réessayez dans quelques instants.")
            raw = response.read(REDHAT_JSON_LIMIT + 1)
            if len(raw) > REDHAT_JSON_LIMIT:
                raise ValueError("Oversized Red Hat API response")
            result = json.loads(raw)
            if not isinstance(result, dict):
                raise ValueError("Invalid Red Hat API response")
            return result
    except (OSError, HTTPException):
        raise MediaError("Connexion à Red Hat impossible. Vérifiez l’accès Internet du serveur.") from None
    except ValueError:
        raise MediaError("Réponse inattendue de Red Hat. Réessayez ou importez le DVD.") from None


def redhat_download_url(sha, offline_token):
    token = redhat_json(
        "sso.redhat.com", "POST", "/auth/realms/redhat-external/protocol/openid-connect/token",
        body=urlencode({"grant_type": "refresh_token", "client_id": "rhsm-api", "refresh_token": offline_token}),
        headers={"Content-Type": "application/x-www-form-urlencoded", "Accept": "application/json"},
        denied="Jeton API Red Hat refusé. Générez un nouveau jeton dans le portail Red Hat.",
    ).get("access_token")
    if not isinstance(token, str) or not re.fullmatch(r"[A-Za-z0-9._~+/=-]{1,8192}", token):
        raise MediaError("Red Hat n’a pas fourni de jeton d’accès. Réessayez ou importez le DVD.")
    result = redhat_json(
        "api.access.redhat.com", "GET", f"/management/v1/images/{sha}/download",
        headers={"Authorization": f"Bearer {token}", "Accept": "application/json"},
        denied="Ce compte Red Hat ne peut pas télécharger le DVD. Vérifiez ses droits dans le portail Red Hat.",
    ).get("body")
    url = result.get("href") if isinstance(result, dict) else None
    if not isinstance(url, str) or not url:
        raise MediaError("Red Hat n’a pas fourni de lien pour ce DVD. Réessayez ou importez le DVD.")
    return url


def published_rhel_digests(page):
    """SHA-256 of each RHEL 9 DVD, read from the row that offers its download."""
    digests = set()
    for row in page.split('class="product-version__file-label"')[1:]:
        checksums = REDHAT_CHECKSUM.findall(row)
        if len(checksums) == len(REDHAT_DVD.findall(row)) == 1:
            digests.add(checksums[0])
    return digests


def redhat_rhel_digests():
    # Red Hat's front end refuses the Python HTTPS client. curl is also what reads the other
    # catalogues. Redirects are not followed: only redhat.com may vouch for a DVD.
    page = subprocess.run(
        ["curl", "--disable", "--fail", "--silent", "--proto", "=https", "--max-time", "60",
         "--max-filesize", "4194304", REDHAT_DOWNLOADS],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    digests = published_rhel_digests(page.stdout.decode("utf-8", "replace")) if page.returncode == 0 else set()
    if not digests:
        raise MediaError("Les empreintes publiées par Red Hat sont indisponibles. Réessayez, ou "
                         "recommencez l’import en saisissant l’empreinte du DVD.")
    return digests


def make_private(folder):
    """A share's owner chooses where its links lead: change the mode of a folder reached without following any."""
    descriptor, _ = atomic_publish._open_parent(folder / "entry")
    try:
        os.fchmod(descriptor, 0o700)
    except PermissionError:
        # An NFS server that squashes root lets nobody change this mode. Media are copied off a
        # share before they are checked, so only their confidentiality depends on it.
        if local_disk.on_local_disk(folder):
            raise
    finally:
        os.close(descriptor)


def local_file(inbox, name, stage):
    """Open a medium once and take it from what was opened: the owner of a share can give its name
    to a link, a pipe or another file at any moment."""
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,199}", name):
        raise MediaError("Le nom de fichier dans le dossier privé est invalide.")
    refusal = MediaError("Le média local doit être un fichier ordinaire protégé appartenant à root.")
    source = inbox / name
    folder, _ = atomic_publish._open_parent(source)
    try:
        # Without O_NONBLOCK, a pipe would be waited for before its type could be seen.
        descriptor = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
    except OSError as error:
        if error.errno == errno.ELOOP:
            raise refusal from None
        raise
    finally:
        os.close(folder)
    try:
        info = os.fstat(descriptor)
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != 0
                or info.st_mode & 0o022 or not 0 < info.st_size <= MAX_MEDIA):
            raise refusal
        # On a local disk only root can write there, so the name still stands for this file.
        if local_disk.on_local_disk(source):
            return source
        with os.fdopen(descriptor, "rb", closefd=False) as medium:
            return private_copy(medium, info.st_size, stage)
    finally:
        os.close(descriptor)


def private_copy(medium, size, stage):
    """Copy a medium off a share, whose owner could change it between its check and its extraction."""
    if size > shutil.disk_usage(stage).free:
        needed = f"{size / 1024**3:.2f}".replace(".", ",")
        raise MediaError("Le dossier ISO n’est pas sur un disque local : le média doit d’abord être copié dans le "
                         f"stockage PXE, qui n’a pas les {needed} Gio libres nécessaires.")
    copy = stage / "private-copy"
    with copy.open("xb") as output:
        copy_bounded(medium, output, size)
    return copy


def claim_upload(directory, name, target):
    if (not directory.is_absolute() or directory.name != "media-uploads"
            or ".." in directory.parts or not re.fullmatch(r"upload-[0-9a-f]{32}", name)):
        raise MediaError("Envoi de média invalide.")
    web_uid = pwd.getpwnam("www-data").pw_uid
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY
    parent = os.open("/", flags)
    try:
        for part in directory.parts[1:]:
            child = os.open(part, flags, dir_fd=parent)
            os.close(parent)
            parent = child
            info = os.fstat(parent)
            if info.st_uid not in (0, web_uid) or info.st_mode & 0o022:
                raise MediaError("Le dossier d’envoi n’est pas protégé.")
        if info.st_uid != web_uid or stat.S_IMODE(info.st_mode) != 0o700:
            raise MediaError("Le dossier d’envoi n’est pas privé.")
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
        with os.fdopen(fd, "rb") as uploaded:
            info = os.fstat(uploaded.fileno())
            if (not stat.S_ISREG(info.st_mode) or info.st_uid != web_uid or info.st_nlink != 1
                    or stat.S_IMODE(info.st_mode) != 0o600 or not 0 < info.st_size <= MAX_MEDIA):
                raise MediaError("Le fichier envoyé n’est pas un média privé valide.")
            with target.open("xb") as output:
                copy_bounded(uploaded, output, MAX_MEDIA)
        os.unlink(name, dir_fd=parent)
        return target
    finally:
        os.close(parent)


def rhel_members(iso, *, extra_files=(), prefixes=RHEL_PREFIXES, boot_only=False):
    allowed = {".treeinfo", *RHEL_BOOT} if boot_only else RHEL_FILES.union(extra_files)
    required = list(RHEL_BOOT)
    if not boot_only:
        required += [".treeinfo", "BaseOS/repodata/repomd.xml", "AppStream/repodata/repomd.xml"]
    return iso_members(iso, lambda name: name in allowed or name.startswith(prefixes), required)


def iso_members(iso, include, required):
    listing = subprocess.check_output(["7z", "l", "-slt", "-ba", "-sccUTF-8", iso], text=True)
    files = {}
    total = 0
    for block in listing.split("\n\n"):
        fields = dict(line.split(" = ", 1) for line in block.splitlines() if " = " in line)
        name = fields.get("Path", "")
        if not include(name):
            continue
        if (not all(re.fullmatch(r"[A-Za-z0-9_.+~^-]{1,255}", part)
                    and part not in (".", "..") for part in name.split("/"))
                or fields.get("Symbolic Link") or fields.get("Hard Link")
                or fields.get("Mode", "").startswith("l")):
            raise MediaError("Le DVD contient un chemin ou un lien non autorisé.")
        if fields.get("Folder") == "+":
            continue
        if name in files or not fields.get("Size", "").isdecimal():
            raise MediaError("Le DVD contient des fichiers ambigus.")
        files[name] = int(fields["Size"])
        total += files[name]
        if total > MAX_MEDIA:
            raise MediaError("L’arbre d’installation extrait dépasse la limite de préparation.")
    if any(not files.get(name) for name in required):
        raise MediaError("Des images de démarrage ou des dépôts de paquets manquent dans l’ISO.")
    return files, total


def rhel_info(tree):
    info = ConfigParser(interpolation=None)
    with (tree / ".treeinfo").open(encoding="utf-8") as stream:
        info.read_file(stream)
    version = info["general"]["version"]
    architecture = {"x86_64": "amd64", "aarch64": "arm64"}.get(info["general"]["arch"])
    if (info["general"]["family"] != "Red Hat Enterprise Linux" or architecture is None
            or re.fullmatch(r"(?:9|10)(?:\.[0-9]{1,3}){1,2}", version) is None):
        raise MediaError("L’ISO doit être un DVD officiel RHEL 9 ou 10 pour amd64 ou arm64.")
    for name in RHEL_BOOT:
        if info["checksums"][name] != "sha256:" + windows.fingerprint(tree / name):
            raise MediaError("Une image de démarrage RHEL diffère de son empreinte.")
    return {"version": version, "arch": architecture}


def sign_kernel(kernel):
    script = Path(__file__).with_name("sign-kernel.sh")
    if subprocess.run(["bash", script, kernel], stdout=subprocess.DEVNULL).returncode:
        raise MediaError("Le noyau n’a pas pu être signé avec la clé Secure Boot de ce serveur.")


def extract_rpm_iso(iso, tree, selected, size):
    stage = tree.parent
    if shutil.disk_usage(stage).free < size:
        raise MediaError("Espace insuffisant pour préparer les dépôts du DVD.")
    tree.mkdir()
    listing = stage / "iso-files.txt"
    listing.write_text("\n".join(selected) + "\n", encoding="utf-8")
    subprocess.run(["7z", "x", "-bd", "-y", "-spd", "-scsUTF-8", f"-o{tree}", iso, f"@{listing}"],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    listing.unlink()
    extracted = set()
    for path in tree.rglob("*"):
        meta = path.lstat()
        if stat.S_ISDIR(meta.st_mode):
            path.chmod(0o755)
        elif (stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1
              and selected.get(path.relative_to(tree).as_posix()) == meta.st_size):
            path.chmod(0o444)
            extracted.add(path.relative_to(tree).as_posix())
        else:
            raise MediaError("Les fichiers extraits diffèrent de l’inventaire du DVD.")
    if extracted != selected.keys():
        raise MediaError("Il manque des fichiers dans les dépôts extraits du DVD.")
    tree.chmod(0o755)


def prepare_rhel(iso, stage, location):
    tree = stage / "rhel-tree"
    extract_rpm_iso(iso, tree, *rhel_members(iso))
    details = rhel_info(tree)
    sign_kernel(tree / RHEL_KERNEL)
    (tree / ".pxe-media.json").write_text(json.dumps(details), encoding="utf-8")
    (tree / ".pxe-media.json").chmod(0o444)
    tree.rename(location)
    return f"RHEL {details['version']} {details['arch']} prêt dans le menu PXE."


def prepare_oracle(iso, boot_iso, root, version, arch):
    folder = directory(root, f"netboot/oracle/{version}/{arch}")
    destination = folder / "oracle-install"
    keys = ("RPM-GPG-KEY-oracle", "RPM-GPG-KEY-oracle-ol9", "RPM-GPG-KEY-oracle-ol10")
    dvd_members = rhel_members(iso, extra_files=keys, prefixes=(*RHEL_PREFIXES, "UEK/", "UEKR7/", "UEKR8/"))
    boot_files, boot_size = rhel_members(boot_iso, prefixes=(), boot_only=True)
    if boot_files.get(".treeinfo") == 0:
        raise MediaError("Les métadonnées du média de démarrage Oracle Linux sont vides.")
    with tempfile.TemporaryDirectory(prefix=".oracle-image-", dir=folder) as scratch:
        tree = Path(scratch) / "oracle-install"
        tree.mkdir(mode=0o755)
        extract_rpm_iso(iso, tree / "repo", *dvd_members)
        extract_rpm_iso(boot_iso, tree / "boot", boot_files, boot_size)
        if ".treeinfo" not in boot_files:
            # Some Oracle boot ISOs only carry the image. Anaconda reads its
            # location from the boot tree metadata when fetching stage2 over HTTP.
            boot_info = tree / "boot/.treeinfo"
            boot_info.write_text("[stage2]\nmainimage = images/install.img\n", encoding="ascii")
            boot_info.chmod(0o444)
        (tree / "boot" / RHEL_KERNEL).rename(tree / "linux")
        (tree / "boot/images/pxeboot/initrd.img").rename(tree / "initrd.gz")
        sign_kernel(tree / "linux")
        tree.chmod(0o755)
        size = sum(path.stat().st_size for path in tree.rglob("*") if path.is_file())
        replace_iso_tree(tree, destination)
    return size


def replace_iso_tree(tree, destination):
    previous = tree.with_name("previous")
    if destination.is_symlink():
        raise MediaError("Le répertoire du média est invalide.")
    if destination.exists():
        if not destination.is_dir():
            raise MediaError("Le répertoire du média est invalide.")
        destination.rename(previous)
    try:
        tree.rename(destination)
    except OSError:
        if previous.exists():
            previous.rename(destination)
        raise


def prepare_xcp_ng(iso, root, arch, version):
    if (arch, version) != ("amd64", "8.3"):
        raise MediaError("XCP-ng est disponible en version 8.3 sur amd64.")
    folder = directory(root, "netboot/xcp-ng/8.3/amd64")
    name = "xcp-ng-install"
    required = {".treeinfo", "boot/xen.gz", "boot/vmlinuz", "install.img", "repodata/repomd.xml"}
    members, size = iso_members(
        iso,
        lambda path: path in required or path.startswith(("repodata/", "RPM-GPG-KEY-")) or path.endswith(".rpm"),
        required,
    )
    if not any(path.endswith(".rpm") for path in members):
        raise MediaError("Le média XCP-ng doit contenir les paquets du DVD complet.")
    with tempfile.TemporaryDirectory(prefix=".xcp-ng-image-", dir=folder) as scratch:
        tree = Path(scratch) / name
        extract_rpm_iso(iso, tree, members, size)
        replace_iso_tree(tree, folder / name)
    return size


def prepare_agama(iso, destination, arch=None):
    iso_type, listing = windows.iso_listing(iso)
    records = {}
    for block in listing.split("\n\n"):
        fields = dict(line.split(" = ", 1) for line in block.splitlines() if " = " in line)
        name, size = fields.get("Path", ""), fields.get("Size", "")
        if name and size.isdecimal() and fields.get("Folder") != "+":
            if name in records or fields.get("Symbolic Link") or fields.get("Hard Link"):
                raise MediaError("L’ISO Agama contient des fichiers ambigus.")
            records[name] = int(size)
    # The full installer carries the live environment and the local package repository.
    if not records.get("LiveOS/squashfs.img") or not records.get("install/repodata/repomd.xml"):
        raise MediaError("Fournissez une ISO Agama complète avec ses paquets.")
    if arch is None:
        architectures = [
            name for name, cpu in (("amd64", "x86_64"), ("arm64", "aarch64"))
            if records.get(f"boot/{cpu}/loader/linux")
        ]
        if len(architectures) != 1 or not any(
            re.fullmatch(r"install/.*/sles-release-16\.0[-.].*\.rpm", member, re.IGNORECASE)
            for member in records
        ):
            raise MediaError("Fournissez l’ISO Full officielle de SUSE Linux Enterprise Server 16.0.")
        arch = architectures[0]
    cpu = {"amd64": "x86_64", "arm64": "aarch64"}[arch]
    if destination.is_symlink():
        raise MediaError("Le répertoire du média Agama est invalide.")
    if destination.exists():
        manifest = destination / ".pxe-media.json"
        if (not destination.is_symlink() and manifest.is_file()
                and all((destination / name).is_file() and (destination / name).stat().st_size
                        for name in ("source.iso", "linux", "initrd.gz"))):
            return sum(path.stat().st_size for path in destination.iterdir() if path.is_file())
        raise MediaError("Retirez le média incomplet avant de le préparer de nouveau.")
    folder = destination.parent
    size = iso.stat().st_size
    with tempfile.TemporaryDirectory(prefix=".agama-image-", dir=folder) as scratch:
        tree = Path(scratch)
        for member, name in (("linux", "linux"), ("initrd", "initrd.gz")):
            path = f"boot/{cpu}/loader/{member}"
            expected = records.get(path, 0)
            if not 0 < expected <= 1024**3:
                raise MediaError("Le noyau ou l’initrd Agama est introuvable.")
            with (tree / name).open("xb") as output:
                subprocess.run(["7z", "x", "-so", "-spd", iso_type, iso, path], stdout=output,
                               stderr=subprocess.DEVNULL, check=True)
            if (tree / name).stat().st_size != expected:
                raise MediaError("Le fichier d’amorçage extrait diffère de l’inventaire de l’ISO.")
            size += expected
        if shutil.disk_usage(tree).free < iso.stat().st_size:
            raise MediaError("Espace insuffisant pour conserver l’ISO Agama.")
        shutil.copyfile(iso, tree / "source.iso")
        (tree / ".pxe-media.json").write_text(json.dumps({"arch": arch}), encoding="ascii")
        for path in tree.iterdir():
            path.chmod(0o444)
        tree.chmod(0o755)
        tree.rename(destination)
    return size


def prepare_image(source, stage, cache, name, digest):
    with source.open("rb") as stream:
        if stream.read(8) != b"MSWIM\0\0\0":
            raise MediaError("Le fichier ne contient pas d’image WIM ou ESD.")
    location = cache / digest
    location.mkdir(exist_ok=True)
    destination = location / name
    if destination.exists():
        if windows.fingerprint(destination) != digest:
            raise MediaError("L’image Windows en cache diffère de son empreinte.")
        return
    copy = stage / name
    # A medium already taken into the stage does not have to be twice on this disk.
    if source.parent == stage:
        source.rename(copy)
    else:
        shutil.copyfile(source, copy)
    if windows.fingerprint(copy) != digest:
        raise MediaError("L’image Windows a changé pendant sa mise en cache.")
    copy.chmod(0o444)
    copy.rename(destination)


def publish_winpe(archive, stage, cache, destination, bundle_sha):
    existing = sum(
        re.fullmatch(r"[a-z0-9-]{1,40}", path.name) is not None and not path.is_symlink() and path.is_dir()
        for path in destination.parent.iterdir()
    )
    if existing >= 32:
        raise MediaError("Le serveur accepte au plus 32 éditions Windows.")
    bundle = stage / "profile"
    bundle.mkdir()
    required = {"case.json", *(f"boot/{name}" for name in BOOT_ASSETS)}
    with ZipFile(archive) as source:
        files = [info for info in source.infolist() if not info.is_dir()]
        if len(files) != len(required) or {info.filename for info in files} != required:
            raise MediaError("Le ZIP doit contenir case.json et les quatre fichiers du dossier boot.")
        for info in files:
            limit = 32768 if info.filename == "case.json" else 2 * 1024**3
            if not 0 < info.file_size <= limit:
                raise MediaError("Un fichier WinPE est vide ou trop volumineux.")
            with source.open(info) as opened, (bundle / Path(info.filename).name).open("xb") as output:
                if copy_bounded(opened, output, limit) != info.file_size:
                    raise MediaError("Le fichier WinPE extrait est incomplet.")
    data = json.loads((bundle / "case.json").read_text(encoding="utf-8"))
    image = data["install_image"]
    digest = data["install_sha256"]
    if (image not in ("install.wim", "install.esd") or not SHA256.fullmatch(digest)
            or not re.fullmatch(r"[A-Za-z0-9]{1,40}", data["edition"])
            or type(data["image_index"]) is not int or not 1 <= data["image_index"] <= 128
            or not 0 < len(data["edition_label"].encode("utf-8")) <= 120
            or not data["edition_label"].strip() or not data["edition_label"].isprintable()):
        raise MediaError("Le manifeste de l’édition WinPE est invalide.")
    if "install_image_uri" in data:
        uri = urlsplit(data["install_image_uri"])
        if (uri.scheme not in ("http", "https") or not uri.hostname
                or uri.username is not None or uri.password is not None or uri.query or uri.fragment
                or uri.path != f"/pxe/windows/{destination.name}/{image}"):
            raise MediaError("L’adresse intégrée à WinPE doit correspondre à l’identifiant et à l’image importés.")
    for name, key in BOOT_ASSETS.items():
        if windows.fingerprint(bundle / name) != data[key]:
            raise MediaError("Un fichier de démarrage WinPE diffère de son empreinte.")
    cached = cache / digest / image
    if not cached.is_file():
        raise MediaError("Importez d’abord l’image Windows indiquée dans le manifeste WinPE.")
    if windows.fingerprint(cached) != digest:
        raise MediaError("L’image Windows en cache diffère de son empreinte.")
    os.link(cached, bundle / image)
    (bundle / ".pxe-bundle-sha256").write_text(bundle_sha + "\n", encoding="ascii")
    for path in bundle.iterdir():
        path.chmod(0o444)
    bundle.chmod(0o755)
    bundle.rename(destination)
    return f"Édition Windows {destination.name} prête dans la console."


def prepare(request, root, progress, iso_storage=None, uploads=None, transfer=None, record_windows_iso=None):
    kind, sha, profile = request["kind"], request["sha256"], request["profile"]
    # Microsoft publishes no digest for Evaluation Center ISOs: HTTPS to its hosts
    # authenticates the source and the digest is computed after the download.
    computed = (sha == "" and kind == "windows-iso" and request["remote"] is True
                and windows_netboot.evaluation_center_link(request["source"]))
    published = kind == "rhel9" and sha == "" and request.get("redhat_token") is None
    if kind in ("proxmox", "proxmox-backup"):
        media = directory(root, "media")
        with (media / ".import-lock").open("a+b") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return load("proxmox_media", "proxmox-media.py").prepare(
                request, root, download, windows.fingerprint, directory, sign_kernel, MediaError, progress, iso_storage,
            )
    if (kind not in ("sles", "rhel9", "windows-iso", "windows-wim", "windows-esd", "winpe")
            or not (computed or published or SHA256.fullmatch(sha))
            or (not re.fullmatch(r"[a-z0-9-]{1,40}", profile) if kind == "winpe" else profile != "")):
        raise MediaError("Le type, l’identifiant ou l’empreinte du média est invalide.")
    if kind == "sles" and (not request.get("confirmed") or request["remote"] or request.get("uploaded")):
        raise MediaError("Indiquez le fichier ISO Full dans le dossier d’import et confirmez son empreinte officielle.")
    offline_token = request.get("redhat_token")
    if offline_token is not None and (kind != "rhel9" or request["remote"] or request["source"]
                                      or not re.fullmatch(r"[A-Za-z0-9._~-]{1,4096}", offline_token)):
        raise MediaError("Le jeton API Red Hat est invalide.")
    media = directory(root, "media")
    inbox = directory(root, "media/inbox") if iso_storage is None else directory(iso_storage, "inbox")
    make_private(inbox)
    with (media / ".import-lock").open("a+b") as lock, ExitStack() as temporary:
        fcntl.flock(lock, fcntl.LOCK_EX)
        stage = Path(temporary.enter_context(tempfile.TemporaryDirectory(prefix=".prepare-", dir=media)))
        # A medium is checked, then read again. Only a local disk may hold it in between.
        volume = iso_storage if iso_storage is not None and local_disk.on_local_disk(iso_storage) else None

        def scratch():
            if volume is None:
                return stage
            return Path(temporary.enter_context(tempfile.TemporaryDirectory(prefix=".pxe-iso-", dir=volume)))

        uploaded = request.get("uploaded", False)
        source = None
        if uploaded:
            if uploads is None or kind == "rhel9" or offline_token is not None or request["remote"]:
                raise MediaError("Envoi de média invalide.")
            source = claim_upload(uploads, request["source"], scratch() / "uploaded-media")
            if kind != "rhel9":
                progress(85)
            if windows.fingerprint(source) != sha:
                raise MediaError("Le fichier envoyé diffère de l’empreinte enregistrée. Importez-le de nouveau.")
        cache = directory(root, "media/windows-cache")

        def prepared_rhel():
            if not (rhel / ".pxe-media.json").is_file():
                return None
            sign_kernel(rhel / RHEL_KERNEL)
            return "DVD RHEL déjà préparé dans le cache PXE."

        rhel = directory(root, "media/rhel9") / sha if kind == "rhel9" and not published else None
        if rhel is not None and (message := prepared_rhel()) is not None:
            return message
        # Read before a long download, which would be useless without them.
        rhel_digests = redhat_rhel_digests() if published else None

        def done(message):
            return f"{message} · SHA-256 calculée par TWT Deploy, non publiée par Microsoft : {sha}" if computed else message

        def windows_iso_done(message):
            if record_windows_iso is not None:
                record_windows_iso(sha)
            return done(message)

        def prepared_windows_iso():
            if windows_netboot.ready(windows_stock, sha):
                progress(98)
                with windows_step("Chargeur réseau Windows", "impossible de récupérer ou de préparer les fichiers iPXE."):
                    windows_netboot.prepare_ipxe(
                        directory(root, "media/windows-loader"), stage, download, windows.fingerprint, MediaError,
                    )
                return windows_iso_done("Média Windows x64 déjà prêt · WinPE partagé et éditions détectées.")
            if no_winpe.is_file():
                data = windows.extract(None, sha, cache)
                return done(f"Image Windows déjà en cache · {data['install_image']} · SHA-256 {data['install_sha256']}")
            return None

        windows_stock = directory(root, "media/windows") / sha if kind == "windows-iso" and not computed else None
        no_winpe = cache / f"iso-{sha}.no-winpe"
        if windows_stock is not None and (message := prepared_windows_iso()) is not None:
            return message
        name = {"windows-wim": "install.wim", "windows-esd": "install.esd"}.get(kind)
        if name and (cache / sha / name).is_file() and windows.fingerprint(cache / sha / name) == sha:
            return f"Image Windows déjà en cache · {name} · SHA-256 {sha}"
        profile_path = directory(root, "winpe/amd64") / profile if kind == "winpe" else None
        if profile_path is not None and (profile_path.exists() or profile_path.is_symlink()):
            marker = profile_path / ".pxe-bundle-sha256"
            if marker.is_file() and marker.read_text(encoding="ascii").strip() == sha:
                return f"Édition Windows {profile} déjà prête."
            raise MediaError("Cet identifiant Windows est déjà utilisé. Choisissez un autre identifiant.")
        download_stage = scratch() if offline_token is not None or request["remote"] else stage
        if offline_token is not None:
            progress(10)
            url = redhat_download_url(sha, offline_token)
            progress(15)
            source = download(url, download_stage / "download", REDHAT_CDN_HOSTS, progress)
            progress(85)
        elif request["remote"]:
            hosts = {host.strip().lower() for host in os.environ.get("PXE_MEDIA_DOWNLOAD_HOSTS", "").split(",")}
            url = request["source"]
            official = kind == "windows-iso" and urlsplit(url).hostname in windows_netboot.MICROSOFT_ISO_HOSTS
            if kind == "windows-iso":
                progress(15)
                with windows_step("Téléchargement de l’ISO Windows", "connexion interrompue ; vérifiez le lien et réessayez."):
                    source = download(
                        url, download_stage / "download", windows_netboot.MICROSOFT_ISO_HOSTS if official else hosts,
                        progress, validate_url=windows_netboot.microsoft_iso_url if official else None,
                        final_hosts=windows_netboot.MICROSOFT_FILE_HOSTS if official else None,
                        transfer=transfer,
                    )
            else:
                source = download(url, download_stage / "download", hosts)
        elif source is None:
            source = local_file(inbox, request["source"], stage)
        if kind != "rhel9" and not uploaded:
            progress(85)
        if computed:
            sha = windows.fingerprint(source)
            windows_stock = directory(root, "media/windows") / sha
            no_winpe = cache / f"iso-{sha}.no-winpe"
            if (message := prepared_windows_iso()) is not None:
                return message
        elif rhel_digests is not None:
            sha = windows.fingerprint(source)
            if sha not in rhel_digests:
                raise MediaError("Ce fichier ne correspond à aucun DVD RHEL 9 publié sur la page de Red Hat : il est "
                                 "modifié, incomplet, ou sa version n’y figure pas. Pour une version absente, "
                                 "recommencez l’import en saisissant son empreinte.")
            rhel = directory(root, "media/rhel9") / sha
            if (message := prepared_rhel()) is not None:
                return message
        elif not uploaded and windows.fingerprint(source) != sha:
            raise MediaError("L’empreinte SHA-256 ne correspond pas au média fourni.")
        if rhel is not None:
            if offline_token is not None:
                progress(95)
            message = prepare_rhel(source, stage, rhel)
            return f"{message} Empreinte publiée par Red Hat." if published else message
        if kind == "sles":
            progress(90)
            prepare_agama(source, directory(root, "media/sles") / sha)
            return "SUSE Linux Enterprise Server 16.0 prêt dans la console."
        if profile_path is not None:
            progress(90)
            with windows_step("Archive WinPE", "vérifiez les fichiers de l’archive et l’image d’installation associée."):
                return publish_winpe(source, stage, cache, profile_path, sha)
        if windows_stock is not None:
            progress(90)
            with windows_step("Extraction de l’ISO Windows", "impossible de lire ou d’extraire install.wim ou install.esd."):
                listing = windows.iso_listing(source)
                data = windows.extract(source, sha, cache, listing=listing)

            def prepare_loader():
                progress(98)
                with windows_step("Chargeur réseau Windows", "impossible de récupérer ou de préparer les fichiers iPXE."):
                    windows_netboot.prepare_ipxe(
                        directory(root, "media/windows-loader"), stage, download, windows.fingerprint, MediaError,
                    )

            progress(95)
            with windows_step("Préparation de WinPE", "impossible d’extraire WinPE ou de lire les éditions Windows x64."):
                result = windows_netboot.prepare(
                    source, listing, data, stage, windows_stock, download, windows.fingerprint, MediaError,
                    prepare_loader,
                )
            if result is not None:
                return windows_iso_done(result)
            no_winpe.touch()
            return done(f"Image Windows préparée · {data['install_image']} · SHA-256 {data['install_sha256']} · Aucun WinPE dans l’ISO.")
        assert name is not None
        progress(90)
        with windows_step("Image d’installation Windows", "impossible d’enregistrer le fichier WIM ou ESD."):
            prepare_image(source, stage, cache, name, sha)
        return f"Image Windows préparée · {name} · SHA-256 {sha}"


if __name__ == "__main__":
    try:
        if len(sys.argv) == 3 and sys.argv[1] == "--probe-iso":
            print(probe_iso(sys.argv[2]))
            sys.exit(0)
        if len(sys.argv) == 5 and sys.argv[1] == "--download-iso":
            download_iso(sys.argv[2], Path(sys.argv[3]), int(sys.argv[4]))
            sys.exit(0)
        if os.geteuid() != 0:
            raise MediaError("La préparation doit être exécutée par le worker TWT Deploy.")
        if len(sys.argv) == 7 and sys.argv[1] == "--oracle":
            iso, boot_iso, root = map(Path, sys.argv[2:5])
            print(prepare_oracle(iso, boot_iso, root, *sys.argv[5:]))
            sys.exit(0)
        if len(sys.argv) == 6 and sys.argv[1] == "--agama":
            iso, root = map(Path, sys.argv[2:4])
            arch, version = sys.argv[4:]
            if arch not in ("amd64", "arm64") or version != "16.1":
                raise MediaError("Version ou architecture openSUSE Leap indisponible.")
            folder = directory(root, f"netboot/opensuse/{version}")
            print(prepare_agama(iso, folder / arch, arch))
            sys.exit(0)
        if len(sys.argv) == 6 and sys.argv[1] == "--xcp-ng":
            iso, root = map(Path, sys.argv[2:4])
            print(prepare_xcp_ng(iso, root, *sys.argv[4:]))
            sys.exit(0)
        iso_storage = os.environ.get("PXE_ISO_STORAGE_PATH")
        uploads = os.environ.get("PXE_MEDIA_UPLOAD_DIR")
        print(prepare(
            json.loads(sys.stdin.buffer.read(16384)), Path(os.environ["HTTP_ROOT"]),
            lambda percent: print(f"progress:{percent}", flush=True),
            Path(iso_storage) if iso_storage else None,
            Path(uploads) if uploads else None,
            lambda received, total: print(f"transfer:{received}:{total or ''}", flush=True),
            lambda digest: print(f"windows-iso:{digest}", flush=True),
        ))
    except MediaError as error:
        print(error)
        sys.exit(1)
    except FileNotFoundError:
        print("Le fichier local ou un outil de préparation est introuvable.")
        sys.exit(1)
    except (OSError, ValueError, KeyError, TypeError, ConfigError, HTTPException,
            BadZipFile, subprocess.SubprocessError):
        print("Le média ne peut pas être lu ou préparé. Vérifiez le format, les droits et l’espace du stockage PXE.")
        sys.exit(1)
