#!/usr/bin/env python3
"""Disposable-container checks for verified image staging and publication."""
from datetime import datetime, timezone
from email.utils import format_datetime
from contextlib import closing
import gzip
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import threading
import time
import unittest

from fixtures import network_share, secure_boot_tools


ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / 'docker/worker/scripts'
if os.environ.get('PXE_DOWNLOAD_ISOLATED') != '1' or not Path('/.dockerenv').exists():
    raise SystemExit('Run only in a disposable container on the isolated PXE test VM')
if os.geteuid() != 0:
    raise SystemExit('The isolated test must exercise the root worker boundary')


class ImagePublication(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='pxe-image-publication-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.mirror = self.root / 'mirror'
        self.mirror.mkdir()
        self.http = self.root / 'http'
        self.http.mkdir()
        self.app = self.root / 'app'
        self.app.mkdir()
        (self.app / 'database_selection.py').write_text(
            'import os\nprint(os.environ["PXE_DB_PATH"])\n', encoding='ascii')
        self.db_path = self.root / 'images.sqlite'
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.executescript('''
                CREATE TABLE os_images (
                    id INTEGER PRIMARY KEY, distro TEXT, version TEXT, version_full TEXT,
                    arch TEXT, kernel_url TEXT, initrd_url TEXT, codename TEXT,
                    firmware_url TEXT, iso_url TEXT, extract_method TEXT,
                    status TEXT, message TEXT, progress_percent INTEGER,
                    updated_at TEXT, error_msg TEXT, downloaded_at TEXT, size_bytes INTEGER);
                CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
                CREATE TABLE init_jobs (job_type TEXT, status TEXT, message TEXT);
                ''')
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        self.entered = self.root / 'verify-entered'
        self.release = self.root / 'verify-release'
        (self.bin / 'gpgv').write_text('''#!/usr/bin/env bash
set -euo pipefail
touch "$PXE_VERIFY_ENTERED"
until test -e "$PXE_VERIFY_RELEASE"; do sleep 0.05; done
for arg in "$@"; do
    if [[ "$arg" == --output ]]; then want_output=1; continue; fi
    if [[ "${want_output:-0}" == 1 ]]; then
        cp "$PXE_FAKE_RELEASE" "$arg"
        break
    fi
done
''', encoding='ascii')
        (self.bin / 'gpgv').chmod(0o755)
        (self.bin / 'wget').write_text('''#!/usr/bin/env python3
import sys
import urllib.request
args = sys.argv[1:]
if '-L' in args:
    sys.exit("Unknown option '-L'")  # like wget2, the wget of Fedora
output = args[args.index('-O') + 1]
with urllib.request.urlopen(args[-1], timeout=10) as response, open(output, 'wb') as target:
    while chunk := response.read(65536):
        target.write(chunk)
''', encoding='ascii')
        (self.bin / 'wget').chmod(0o755)
        (self.bin / '7z').write_text('''#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
    case "$arg" in -o*) dest="${arg#-o}" ;; esac
done
cp "$PXE_FAKE_KERNEL" "$dest/vmlinuz"
cp "$PXE_FAKE_INITRD" "$dest/initrd.gz"
cp "$PXE_FAKE_INITRD" "$dest/initrd"
# The extracted kernel follows the ISO that is read.
if grep -qs hostile-iso -- "$4"; then printf 'MZ hostile-kernel' > "$dest/vmlinuz"; fi
''', encoding='ascii')
        (self.bin / '7z').chmod(0o755)
        self.keyring = self.root / 'fixture.gpg'
        self.keyring.write_bytes(b'fixture-keyring')
        class QuietHandler(SimpleHTTPRequestHandler):
            def __init__(handler_self, *args, **kwargs):
                super().__init__(*args, directory=str(self.mirror), **kwargs)

            def log_message(handler_self, _format, *args):
                pass

        self.server = ThreadingHTTPServer(('127.0.0.1', 0), QuietHandler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.base_url = f'http://127.0.0.1:{self.server.server_port}'
        self.env = dict(os.environ, PXE_APP_DIR=str(self.app), PXE_DB_PATH=str(self.db_path),
                        HTTP_ROOT=str(self.http), IMAGE_ID='1',
                        DEBIAN_ARCHIVE_KEYRING=str(self.keyring),
                        DEBIAN_CD_KEYRING=str(self.keyring),
                        UBUNTU_CD_KEYRING=str(self.keyring),
                        PXE_VERIFY_ENTERED=str(self.entered),
                        PXE_VERIFY_RELEASE=str(self.release),
                        PXE_FAKE_RELEASE=str(self.root / 'Release'),
                        PATH=str(self.bin) + os.pathsep + os.environ['PATH'])

    def wait_for_verify(self, process):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if self.entered.exists():
                return
            if process.poll() is not None:
                self.fail(f'download exited before verification: {process.returncode}')
            time.sleep(0.05)
        process.kill()
        self.fail('verification was not reached')

    def run_download(self, script, destination, *, accepted):
        process = subprocess.Popen(['bash', str(SCRIPTS / script)], env=self.env,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        try:
            self.wait_for_verify(process)
            # The old scripts published the direct image before gpgv ran.
            self.assertFalse((destination / 'linux').exists())
            self.assertFalse((destination / 'initrd.gz').exists())
            storage = self.env.get('PXE_ISO_STORAGE_PATH')
            if storage:
                # An ISO is only staged on a volume that nobody else can write.
                staged = 0 if 'PXE_FAKE_NETWORK_SHARE' in self.env else 1
                self.assertEqual(len(list(Path(storage).glob('pxe-image.*/.tmp.iso'))), staged)
            self.release.touch()
            _, stderr = process.communicate(timeout=30)
            self.assertEqual(process.returncode == 0, accepted, stderr.decode(errors='replace'))
            self.assertEqual((destination / 'linux').exists(), accepted)
            self.assertEqual((destination / 'initrd.gz').exists(), accepted)
            if storage:
                self.assertEqual(list(Path(storage).glob('pxe-image.*')), [])
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()

    def seed_direct(self):
        images = self.mirror / 'dists/trixie/main/installer-amd64/current/images'
        netboot = images / 'netboot/debian-installer/amd64'
        netboot.mkdir(parents=True)
        kernel, initrd = b'fixture-kernel', b'fixture-initrd'
        (netboot / 'linux').write_bytes(kernel)
        (netboot / 'initrd.gz').write_bytes(initrd)
        sums = ''.join(hashlib.sha256(data).hexdigest() + '  ./netboot/debian-installer/amd64/'
                       + name + '\n' for name, data in [('linux', kernel), ('initrd.gz', initrd)]).encode()
        (images / 'SHA256SUMS').write_bytes(sums)
        release = ('Origin: Debian\nCodename: trixie\nDate: '
                   + format_datetime(datetime.now(timezone.utc), usegmt=True) + '\nSHA256:\n '
                   + hashlib.sha256(sums).hexdigest() + ' ' + str(len(sums))
                   + ' main/installer-amd64/current/images/SHA256SUMS\n')
        (self.root / 'Release').write_text(release, encoding='ascii')
        (self.mirror / 'dists/trixie/InRelease').write_text('fixture', encoding='ascii')
        kernel_url = self.base_url + '/dists/trixie/main/installer-amd64/current/images/netboot/debian-installer/amd64/linux'
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.execute('INSERT INTO os_images (id,distro,version,version_full,arch,kernel_url,initrd_url,codename,status) '
                           'VALUES (1,?,?,?,?,?,?,?,?)', ('debian','trixie','13.5.0','amd64', kernel_url,
                           kernel_url.replace('/linux', '/initrd.gz'), 'trixie', 'pending'))
        destination = self.http / 'netboot/debian/13.5.0/amd64'
        return destination, kernel

    def test_direct_image_stays_private_until_verification(self):
        destination, kernel = self.seed_direct()
        self.run_download('bootstrap-download-image.sh', destination, accepted=True)
        self.assertEqual((destination / 'linux').read_bytes(), kernel)

    def test_native_guarded_tree_uses_the_same_private_staging(self):
        native = Path(tempfile.mkdtemp(prefix='pxe-native-image-', dir='/root'))
        self.addCleanup(lambda: shutil.rmtree(native))
        self.http = native / 'http'
        self.http.mkdir()
        self.env['HTTP_ROOT'] = str(self.http)
        self.env['PXE_SERVICE_MANAGER'] = 'systemd'
        destination, kernel = self.seed_direct()
        self.run_download('bootstrap-download-image.sh', destination, accepted=True)
        self.assertEqual((destination / 'linux').read_bytes(), kernel)

    def test_tampered_direct_image_never_replaces_existing_files(self):
        destination, kernel = self.seed_direct()
        self.run_download('bootstrap-download-image.sh', destination, accepted=True)
        self.entered.unlink()
        self.release.unlink()
        fixture = self.mirror / 'dists/trixie/main/installer-amd64/current/images/netboot/debian-installer/amd64/linux'
        fixture.write_bytes(b'tampered-kernel')
        # The existing verified image must remain readable throughout failure.
        process = subprocess.Popen(['bash', str(SCRIPTS / 'bootstrap-download-image.sh')], env=self.env,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        try:
            self.wait_for_verify(process)
            self.assertEqual((destination / 'linux').read_bytes(), kernel)
            self.release.touch()
            process.communicate(timeout=30)
            self.assertNotEqual(process.returncode, 0)
            self.assertEqual((destination / 'linux').read_bytes(), kernel)
        finally:
            if process.poll() is None:
                process.kill(); process.wait()

    def seed_iso(self, distro='debian', version='13.5.0', kernel=b'fixture-kernel'):
        iso_dir = self.mirror / 'iso'
        iso_dir.mkdir()
        iso = iso_dir / f'{distro}-{version}-amd64.iso'
        iso.write_bytes(b'fixture-iso')
        (iso_dir / 'SHA256SUMS').write_text(hashlib.sha256(iso.read_bytes()).hexdigest()
                                               + '  ' + iso.name + '\n', encoding='ascii')
        for signature in ('SHA256SUMS.sign', 'SHA256SUMS.gpg'):
            (iso_dir / signature).write_bytes(b'fixture-signature')
        (self.root / 'Release').write_text('unused', encoding='ascii')
        fake_kernel = self.root / 'vmlinuz'; fake_kernel.write_bytes(kernel)
        fake_initrd = self.root / 'initrd.gz'; fake_initrd.write_bytes(b'fixture-initrd')
        self.env['PXE_FAKE_KERNEL'] = str(fake_kernel)
        self.env['PXE_FAKE_INITRD'] = str(fake_initrd)
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.execute('INSERT INTO os_images (id,distro,version,version_full,arch,iso_url,status,extract_method) '
                           'VALUES (1,?,?,?,?,?,?,?)', (distro, 'fixture', version, 'amd64',
                           self.base_url + '/iso/' + iso.name, 'pending', 'iso_extract'))
        destination = self.http / 'netboot' / distro / version / 'amd64'
        return destination, iso

    def test_iso_image_stays_private_until_verification(self):
        destination, iso = self.seed_iso()
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.execute("INSERT INTO settings(key,value) VALUES('keep_iso','on')")
        self.run_download('bootstrap-download-image-iso.sh', destination, accepted=True)
        self.assertEqual((destination / 'linux').read_bytes(), b'fixture-kernel')
        self.assertEqual((destination / 'source.iso').read_bytes(), iso.read_bytes())

    def test_tampered_iso_never_reaches_the_http_tree(self):
        destination, iso = self.seed_iso()
        iso.write_bytes(b'tampered-iso')
        self.run_download('bootstrap-download-image-iso.sh', destination, accepted=False)

    def test_external_iso_staging_publishes_verified_media(self):
        destination, iso = self.seed_iso()
        storage = self.root / 'volume iso'
        storage.mkdir()
        self.env['PXE_ISO_STORAGE_PATH'] = str(storage)
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.execute("INSERT INTO settings(key,value) VALUES('keep_iso','on')")
        self.run_download('bootstrap-download-image-iso.sh', destination, accepted=True)
        self.assertEqual((destination / 'source.iso').read_bytes(), iso.read_bytes())

    def test_iso_kept_on_a_network_share_is_extracted_from_the_checked_bytes(self):
        self.install_signing_tools()
        # Retaining an ISO needs parents that other users cannot write, unlike /tmp.
        trusted = Path(tempfile.mkdtemp(prefix='pxe-share-', dir='/root'))
        self.addCleanup(lambda: shutil.rmtree(trusted))
        self.http, share = trusted / 'http', trusted / 'share'
        self.http.mkdir()
        share.mkdir()
        self.env['HTTP_ROOT'] = str(self.http)
        destination, iso = self.seed_iso('ubuntu', '24.04.5', b'MZ fixture-kernel')
        network_share.install(self.bin)
        # The owner of the share replaces a file as soon as it has been checked.
        (self.bin / 'sha256sum').write_text('''#!/usr/bin/env python3
import hashlib, os, pathlib, sys
target = pathlib.Path(sys.argv[1])
print(hashlib.sha256(target.read_bytes()).hexdigest() + '  ' + sys.argv[1])
if sys.argv[1].startswith(os.environ['PXE_FAKE_NETWORK_SHARE'] + '/'):
    target.write_bytes(b'hostile-iso')
''', encoding='ascii')
        (self.bin / 'sha256sum').chmod(0o755)
        self.env['PXE_ISO_STORAGE_PATH'] = self.env['PXE_FAKE_NETWORK_SHARE'] = str(share)
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.execute("INSERT INTO settings(key,value) VALUES('keep_iso','on')")
        self.run_download('bootstrap-download-image-iso.sh', destination, accepted=True)
        self.assertEqual((destination / 'linux').read_bytes(), b'MZ fixture-kernel signed')
        retained = share / 'pxe-netboot-iso/ubuntu/24.04.5/amd64/source.iso'
        self.assertEqual(retained.read_bytes(), iso.read_bytes())
        self.assertEqual(list(retained.parent.iterdir()), [retained])
        self.assertEqual((destination / '.pxe-retained-iso-v1').read_text(),
                         f'{share}\n{iso.stat().st_size}\n{hashlib.sha256(iso.read_bytes()).hexdigest()}\n')

    def install_signing_tools(self):
        mok = self.root / 'mok'
        mok.mkdir()
        self.env['MOK_DIR'] = str(mok)
        secure_boot_tools.install(self.bin)

    def test_ubuntu_kernel_is_unpacked_and_signed_after_verification(self):
        self.install_signing_tools()
        destination, _ = self.seed_iso('ubuntu', '24.04.5', gzip.compress(b'MZ fixture-kernel'))
        self.run_download('bootstrap-download-image-iso.sh', destination, accepted=True)
        self.assertEqual((destination / 'linux').read_bytes(), b'MZ fixture-kernel signed')

    def test_ubuntu_kernel_that_cannot_be_signed_is_not_published(self):
        self.install_signing_tools()
        destination, _ = self.seed_iso('ubuntu', '24.04.5', b'not a PE image')
        self.run_download('bootstrap-download-image-iso.sh', destination, accepted=False)
        with closing(sqlite3.connect(self.db_path)) as db:
            status, error = db.execute('SELECT status, error_msg FROM os_images').fetchone()
        self.assertEqual(status, 'failed')
        self.assertIn('Secure Boot', error)

    def seed_rpm(self, kernel):
        repository = 'repo.almalinux.org/almalinux/8/BaseOS/aarch64/os'
        tree = self.mirror / repository
        boot = tree / 'images/pxeboot'
        boot.mkdir(parents=True)
        files = {'vmlinuz': kernel, 'initrd.img': b'fixture-initrd'}
        self.digests = {name: hashlib.sha256(data).hexdigest() for name, data in files.items()}
        for name, data in files.items():
            (boot / name).write_bytes(data)
        (tree / '.treeinfo').write_text('[checksums]\n' + ''.join(
            f'images/pxeboot/{name} = sha256:{digest}\n' for name, digest in self.digests.items()),
            encoding='ascii')
        self.install_signing_tools()
        self.env['PXE_FAKE_MIRROR'] = str(self.mirror)
        # The size probes get no answer, as with a mirror that hides Content-Length.
        (self.bin / 'curl').write_text('''#!/usr/bin/env python3
import os, pathlib, shutil, sys
args = sys.argv[1:]
output = args[args.index('-o') + 1] if '-o' in args else '/dev/null'
if output != '/dev/null':
    shutil.copyfile(pathlib.Path(os.environ['PXE_FAKE_MIRROR'], args[-1].removeprefix('https://')), output)
''', encoding='ascii')
        (self.bin / 'curl').chmod(0o755)
        self.repository = 'https://' + repository
        with closing(sqlite3.connect(self.db_path)) as db:
            with db:
                db.execute('INSERT INTO os_images (id,distro,version,version_full,arch,kernel_url,initrd_url,status) '
                           "VALUES (1,'almalinux','8','8','arm64',?,?,'pending')",
                           (self.repository + '/images/pxeboot/vmlinuz',
                            self.repository + '/images/pxeboot/initrd.img'))
        return self.http / 'netboot/almalinux/8/arm64'

    def download_rpm(self):
        process = subprocess.run(['bash', str(SCRIPTS / 'bootstrap-download-image.sh')], env=self.env,
                                 capture_output=True, timeout=60)
        with closing(sqlite3.connect(self.db_path)) as db:
            status = db.execute('SELECT status FROM os_images').fetchone()[0]
        return process.returncode, status, process.stderr.decode(errors='replace')

    def test_rpm_kernel_is_unpacked_and_signed_after_verification(self):
        destination = self.seed_rpm(gzip.compress(b'MZ fixture-kernel'))
        code, status, stderr = self.download_rpm()
        self.assertEqual((code, status), (0, 'downloaded'), stderr)
        self.assertEqual((destination / 'linux').read_bytes(), b'MZ fixture-kernel signed')
        self.assertEqual((destination / '.rpm-verified').read_text().splitlines(), [
            self.repository,
            self.digests['vmlinuz'] + '  images/pxeboot/vmlinuz',
            self.digests['initrd.img'] + '  images/pxeboot/initrd.img',
        ])

    def test_rpm_kernel_that_cannot_be_signed_is_not_published(self):
        destination = self.seed_rpm(b'not a PE image')
        code, status, _ = self.download_rpm()
        self.assertNotEqual(code, 0)
        self.assertEqual(status, 'failed')
        self.assertFalse((destination / 'linux').exists())

    def test_publisher_replaces_last_link_and_rejects_linked_parent(self):
        stage = Path(tempfile.mkdtemp(prefix='pxe-image.', dir='/var/tmp'))
        self.addCleanup(lambda: shutil.rmtree(stage))
        source = stage / 'linux'; source.write_bytes(b'verified')
        parent = self.http / 'netboot/debian/13.5.0/amd64'
        parent.mkdir(parents=True)
        parent.chmod(0o777)
        witness = self.root / 'witness'; witness.write_bytes(b'untouched')
        (parent / 'linux').symlink_to(witness)
        publisher = SCRIPTS / 'publish-verified-image.py'
        subprocess.run(['python3', str(publisher), str(source), str(parent / 'linux')], check=True)
        self.assertEqual(witness.read_bytes(), b'untouched')
        self.assertEqual((parent / 'linux').read_bytes(), b'verified')
        link = self.http / 'netboot/link'; link.symlink_to(parent, target_is_directory=True)
        result = subprocess.run(['python3', str(publisher), str(source), str(link / 'linux')],
                                capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(witness.read_bytes(), b'untouched')
        firmware = parent / 'firmware.cpio.gz'
        firmware.symlink_to(witness)
        subprocess.run(['python3', str(publisher), '--remove', str(firmware)], check=True)
        self.assertFalse(firmware.is_symlink())
        self.assertEqual(witness.read_bytes(), b'untouched')
        alias = self.http / 'netboot/trixie/amd64'
        subprocess.run(['python3', str(publisher), '--alias', '../debian/13.5.0/amd64',
                        str(alias)], check=True)
        self.assertTrue(alias.is_symlink())
        result = subprocess.run(['python3', str(publisher), '--alias', '../../etc', str(alias)],
                                capture_output=True)
        self.assertNotEqual(result.returncode, 0)


if __name__ == '__main__':
    unittest.main()
