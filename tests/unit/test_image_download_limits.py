#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""An image comes from a web address, within the size and the time planned for it."""
import hashlib
import importlib.util
from io import BytesIO
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
TRANSFER = '#!/bin/bash\n[[ "$*" == *" -o "* || "$*" == *" -O "* ]] || exit 0\nulimit -f > "$RECORD/size"\nexit 1\n'
# Each script with the lines that transfer a file, and what they expect to be set.
DIRECT = ('bootstrap-download-image.sh', r'^download_with_progress\(\) \{\n', r'^\}\n',
          'curl_protocols=()\ndeclare -A TOTALS FILE_LABELS\nTOTAL_BYTES=0\nrpm_repository=\n'
          "trap 'download_with_progress https://mirror.example/linux linux kernel 0 1 2' EXIT")
ISO = ('bootstrap-download-image-iso.sh', r'^publish "\$label · téléchargement…" 2\n', r'^done\n',
       'label=image\niso_path=image.iso\niso_size=0\niso_url=https://mirror.example/image.iso')


class ImageDownloadLimits(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='pxe-download-limits-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()

    def tool(self, name, body):
        (self.root / name).write_text(body, encoding='ascii')
        (self.root / name).chmod(0o755)

    def bash(self, script, **environment):
        return subprocess.run(['bash', '-c', script], cwd=self.root, capture_output=True, text=True, timeout=60,
                              env=dict(os.environ, PATH=f'{self.root}:{os.environ["PATH"]}', RECORD=str(self.root),
                                       IMAGE_STAGE_ROOT=str(self.root),
                                       **environment))

    def bounded(self, size, delay, command):
        return self.bash(f'source "{SCRIPTS}/lib-image-verify.sh"\n( bounded_download {size} {delay} {command} ) &\n'
                         'wait "$!"').returncode

    def test_each_limit_stops_the_transfer(self):
        self.assertEqual(self.bounded(64, 20, 'dd if=/dev/zero of=small bs=1024 count=8'), 0)
        self.assertNotEqual(self.bounded(64, 20, 'dd if=/dev/zero of=large bs=1024 count=512'), 0)
        self.assertLessEqual((self.root / 'large').stat().st_size, 64 * 1024)
        self.assertNotEqual(self.bounded(64, 1, 'sleep 30'), 0)

    def transfer(self, script, start, end, prelude):
        text = (SCRIPTS / script).read_text(encoding='utf-8')
        block = re.search(start + r'.*?' + end, text, re.M | re.S).group(0)
        return self.bash(f'source "{SCRIPTS}/lib-image-verify.sh"\npublish() {{ :; }}\npublish_error() {{ :; }}\n'
                         f'human_size() {{ :; }}\nIMAGE_ID=1\nPXE_DB_PATH=fixture\n{prelude}\n{block}')

    def limits(self, *transfer):
        self.tool('timeout', '#!/bin/bash\necho "$1" > "$RECORD/delay"\nshift\nexec "$@"\n')
        for name in ('wget', 'curl'):
            self.tool(name, TRANSFER)
        self.tool('sqlite3', '#!/bin/sh\necho 1\n')
        for name in ('size', 'delay'):
            (self.root / name).unlink(missing_ok=True)
        result = self.transfer(*transfer)
        self.assertTrue((self.root / 'size').exists(), result.stderr)
        self.assertTrue((self.root / 'delay').exists(), 'no time limit')
        return int((self.root / 'size').read_text()), int((self.root / 'delay').read_text())

    def test_both_scripts_use_them(self):
        for repository in ('', 'https://mirror.example/os'):
            size, delay = self.limits(*DIRECT[:3], DIRECT[3] + f'\nrpm_repository={repository}')
            self.assertLessEqual(size, 4 * 1024**2)
            self.assertLessEqual(delay, 4 * 3600)
        size, delay = self.limits(*ISO)
        self.assertLessEqual(size, 32 * 1024**2)
        self.assertLessEqual(delay, 24 * 3600)

    def test_a_removed_image_stops_its_transfer(self):
        self.tool('wget', '#!/bin/bash\necho $$ > "$RECORD/pid"\nexec sleep 30\n')
        self.tool('sqlite3', '#!/bin/bash\nuntil [ -s "$RECORD/pid" ]; do sleep 0.05; done\necho 0\n')
        for transfer in (DIRECT, ISO):
            with self.subTest(script=transfer[0]):
                (self.root / 'pid').unlink(missing_ok=True)
                self.assertEqual(self.transfer(*transfer).returncode, 0)
                with self.assertRaises(ProcessLookupError):
                    os.kill(int((self.root / 'pid').read_text()), 0)

    def test_firmware_of_an_iso_is_bounded_too(self):
        text = (SCRIPTS / 'bootstrap-download-image-iso.sh').read_text(encoding='utf-8')
        self.assertEqual(len(re.findall(r'^\s*(?:if \( )?.*\bwget -', text, re.M)),
                         len(re.findall(r'bounded_download \d+ \d+ \\?\n?\s*wget -', text)))

    def test_a_checksum_list_is_bounded(self):
        size, delay = self.limits('lib-image-verify.sh', r'^_iv_fetch\(\) ', r'\n(?=\n)',
                                  'trap \'_iv_fetch https://mirror.example/SHA256SUMS "$RECORD/list"\' EXIT')
        self.assertLessEqual(size, 64 * 1024)
        self.assertLessEqual(delay, 3600)

    def test_proxmox_backup_prepares_only_the_verified_amd64_iso(self):
        spec = importlib.util.spec_from_file_location('prepare', SCRIPTS / 'prepare-pxe-media.py')
        media = importlib.util.module_from_spec(spec)
        with patch.object(sys, 'path', [str(SCRIPTS), *sys.path]):
            spec.loader.exec_module(media)
            worker = media.load('proxmox_media', 'proxmox-media.py')
        iso_name = 'proxmox-backup-server_4.2-1.iso'
        iso = b'fixture PBS 4.2'
        digest = hashlib.sha256(iso).hexdigest()
        request = {
            'kind': 'proxmox-backup', 'proxmox_version': '4.2-1', 'source': 'amd64',
            'remote': False, 'profile': f'192.0.2.1:8443:{"a" * 64}', 'sha256': digest,
        }

        def download(url, destination, hosts, *args):
            if destination.name == iso_name:
                self.assertEqual(url, f'https://enterprise.proxmox.com/iso/{iso_name}')
                self.assertEqual(hosts, {'enterprise.proxmox.com'})
                destination.write_bytes(iso)
            else:
                self.assertTrue(url.endswith('/proxmox-auto-install-assistant_9.2.13_amd64.deb'))
                self.assertEqual(hosts, {'download.proxmox.com'})
                destination.write_bytes(b'fixture assistant')
            return destination

        def assistant(command, **kwargs):
            if command[0] == 'dpkg-deb':
                return
            self.assertEqual(command[1:9], [
                'prepare-iso', command[2], '--fetch-from', 'http', '--url',
                'https://192.0.2.1:8443/pxe/proxmox/backup/answer', '--cert-fingerprint', 'a' * 64,
            ])
            self.assertEqual(command[2].name, iso_name)
            self.assertIn('--pxe', command)
            for name in ('vmlinuz', 'initrd.img', iso_name):
                (command[-1] / name).write_bytes(iso)

        def fingerprint(path):
            if path.name == iso_name:
                return hashlib.sha256(path.read_bytes()).hexdigest()
            return worker.ASSISTANT_HASH['amd64']

        sign = Mock()
        with (
            patch.object(media, 'load', return_value=worker),
            patch.object(media.native, 'ensure_http_tree',
                         side_effect=lambda root, relative: (root / relative).mkdir(parents=True, exist_ok=True)),
            patch.object(media, 'download', side_effect=download),
            patch.object(media.windows, 'fingerprint', side_effect=fingerprint),
            patch.object(media, 'sign_kernel', sign),
            patch.object(worker.platform, 'machine', return_value='x86_64'),
            patch.object(worker.shutil, 'which', return_value='/usr/bin/fixture'),
            patch.object(worker.shutil, 'disk_usage', return_value=SimpleNamespace(free=12 * 1024**3)),
            patch.object(worker.subprocess, 'run', side_effect=assistant) as runs,
        ):
            for changes, reason in [
                ({'source': 'arm64'}, 'Configuration du média Proxmox invalide'),
                ({'sha256': 'c' * 64}, 'empreinte de l’ISO Proxmox diffère'),
            ]:
                with self.assertRaisesRegex(media.MediaError, reason):
                    media.prepare({**request, **changes}, self.root, Mock())
            runs.assert_not_called()
            self.assertEqual(media.prepare(request, self.root, Mock()),
                             'Proxmox Backup Server 4.2-1 amd64 prêt dans le menu PXE.')
            self.assertEqual(
                worker.volume_path(self.root, ('proxmox-backup', '4.2-1', 'amd64'), media.directory),
                self.root / 'pxe-netboot-iso/proxmox-backup/4.2-1/amd64/source.iso',
            )
        media_path = self.root / 'netboot/proxmox-backup/4.2-1/amd64'
        self.assertTrue((media_path / '.managed-answer').is_file())
        self.assertEqual((media_path / 'source.iso').read_bytes(), iso)
        self.assertEqual(sign.call_args.args[0].name, 'linux')

    def test_oracle_uses_only_the_verified_cleartext_and_the_exact_iso_name(self):
        image = 'OracleLinux-R10-U3-aarch64-boot-uek.iso'
        contents = b'oracle-boot-fixture'
        checksum_url = 'https://linux.oracle.com/security/gpg/checksum/OracleLinux-R10-U3-Server-aarch64.checksum'
        keyring = SCRIPTS.parents[1] / 'pxe-tools/keyrings/pxe-oracle-ol9.gpg'
        (self.root / image).write_bytes(contents)
        digest = hashlib.sha256(contents).hexdigest()
        self.tool('timeout', '#!/bin/bash\nshift\nexec "$@"\n')
        self.tool('curl', '#!/bin/bash\nset -eu\n'
                  'while [[ "$1" != -o ]]; do shift; done\n'
                  '[[ "$3" = "$ORACLE_CHECKSUM_URL" ]]\n'
                  'printf "empreintes signees" > "$2"\n')
        self.tool('gpgv', '#!/bin/bash\nset -eu\n'
                  '[[ "$1" = --keyring && "$2" = "$ORACLE_CD_KEYRING" && -s "$2" ]]\n'
                  '[[ "$3" = --homedir && "$5" = --output && "$#" = 7 ]]\n'
                  '[[ "$(cat "$7")" = "empreintes signees" ]]\n'
                  'printf "%s\\n" "$ORACLE_VERIFIED" > "$6"\n'
                  'exit "$ORACLE_SIGNATURE_STATUS"\n')
        for signature, name, sha, success in [
            (0, image, digest, True),
            (1, image, digest, False),
            (0, image.replace('boot-uek', 'dvd'), digest, False),
            (0, image, '0' * 64, False),
        ]:
            with self.subTest(signature=signature, filename=name, digest=sha):
                result = self.bash(f'source "{SCRIPTS}/lib-image-verify.sh"\n'
                                   f'verify_iso_gpg "{image}" "https://yum.oracle.com/{image}" oracle',
                                   ORACLE_CHECKSUM_URL=checksum_url, ORACLE_CD_KEYRING=str(keyring),
                                   ORACLE_VERIFIED=f'{sha}  {name}', ORACLE_SIGNATURE_STATUS=str(signature))
                self.assertEqual(result.returncode == 0, success, result.stderr)

    def test_oracle_preparation_takes_the_boot_kernel_and_the_dvd_packages(self):
        source = SCRIPTS / 'prepare-pxe-media.py'
        spec = importlib.util.spec_from_file_location('prepare_pxe_media', source)
        media = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(media)
        boot = dict.fromkeys(media.RHEL_BOOT, b'boot-iso')
        dvd = {**boot, '.treeinfo': b'dvd metadata', media.RHEL_KERNEL: b'dvd-kernel',
               'BaseOS/repodata/repomd.xml': b'base', 'AppStream/repodata/repomd.xml': b'appstream'}
        images = {'dvd.iso': dvd, 'boot.iso': boot}
        folder = self.root / 'netboot/oracle/10.3/arm64'
        folder.mkdir(parents=True)

        def seven_zip_listing(args, **_):
            return '\n\n'.join(f'Path = {path}\nSize = {len(data)}\nFolder = -'
                               for path, data in images[args[-1]].items())

        def seven_zip_extract(args, **_):
            selected = Path(args[-1][1:]).read_text().splitlines()
            tree = Path(next(arg[2:] for arg in args if arg.startswith('-o')))
            for path in selected:
                file = tree / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(images[args[-2]][path])

        with patch.object(media, 'directory', return_value=folder), patch.object(media, 'sign_kernel') as sign, \
                patch.object(media.subprocess, 'check_output', side_effect=seven_zip_listing), \
                patch.object(media.subprocess, 'run', side_effect=seven_zip_extract):
            media.prepare_oracle('dvd.iso', 'boot.iso', self.root, '10.3', 'arm64')
            tree = folder / 'oracle-install'
            self.assertEqual((tree / 'linux').read_bytes(), b'boot-iso')
            self.assertEqual((tree / 'boot/images/install.img').read_bytes(), b'boot-iso')
            self.assertEqual((tree / 'boot/.treeinfo').read_bytes(), b'[stage2]\nmainimage = images/install.img\n')
            self.assertEqual((tree / 'repo/.treeinfo').read_bytes(), b'dvd metadata')
            self.assertEqual((tree / 'repo/AppStream/repodata/repomd.xml').read_bytes(), b'appstream')
            self.assertEqual(sign.call_count, 1)

            boot['.treeinfo'] = b'original boot metadata'
            media.prepare_oracle('dvd.iso', 'boot.iso', self.root, '10.3', 'arm64')
            self.assertEqual((tree / 'boot/.treeinfo').read_bytes(), b'original boot metadata')

            boot['.treeinfo'] = b''
            with self.assertRaisesRegex(media.MediaError, 'métadonnées.*vides'):
                media.prepare_oracle('dvd.iso', 'boot.iso', self.root, '10.3', 'arm64')
            self.assertEqual((tree / 'boot/.treeinfo').read_bytes(), b'original boot metadata')

            boot.pop('.treeinfo')
            boot.pop('images/install.img')
            with self.assertRaises(media.MediaError):
                media.prepare_oracle('dvd.iso', 'boot.iso', self.root, '10.3', 'arm64')
            self.assertEqual((tree / 'boot/images/install.img').read_bytes(), b'boot-iso')

    def test_xcp_ng_download_requires_the_pinned_sha256_before_extraction(self):
        image = self.root / 'xcp-ng.iso'
        image.write_bytes(b'XCP-ng fixture')
        digest = hashlib.sha256(image.read_bytes()).hexdigest()
        script = (SCRIPTS / 'bootstrap-download-image-iso.sh').read_text(encoding='utf-8')
        verify = re.search(r'^verify_downloaded_iso\(\) \{\n.*?^\}', script, re.M | re.S).group(0)
        for expected, status in [(digest, 0), ('1' * 64, 1), ('', 1)]:
            result = self.bash(f'distro=xcp-ng\niso_path={image}\n{verify}\nverify_downloaded_iso',
                               XCP_NG_ISO_SHA256=expected)
            self.assertEqual(result.returncode, status, result.stderr)

    def test_xcp_ng_keeps_the_xen_boot_chain_and_complete_repository_together(self):
        spec = importlib.util.spec_from_file_location('prepare_pxe_media', SCRIPTS / 'prepare-pxe-media.py')
        media = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(media)
        files = {
            'boot/xen.gz': b'xen',
            'boot/vmlinuz': b'kernel',
            'install.img': b'initial ramdisk',
            '.treeinfo': b'index',
            'repodata/repomd.xml': b'repomd',
            'repodata/repomd.xml.asc': b'signature',
            'RPM-GPG-KEY-Platform-V1': b'key',
            'Packages/fixture.x86_64.rpm': b'package',
        }
        folder = self.root / 'netboot/xcp-ng/8.3/amd64'
        folder.mkdir(parents=True)

        def seven_zip_list(*args, **kwargs):
            return '\n\n'.join(f'Path = {path}\nSize = {len(data)}' for path, data in files.items())

        def seven_zip_extract(command, **kwargs):
            tree = Path(next(arg[2:] for arg in command if arg.startswith('-o')))
            for name in Path(command[-1][1:]).read_text().splitlines():
                path = tree / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(files[name])

        with patch.object(media, 'directory', return_value=folder), \
                patch.object(media.subprocess, 'check_output', side_effect=seven_zip_list), \
                patch.object(media.subprocess, 'run', side_effect=seven_zip_extract):
            self.assertEqual(media.prepare_xcp_ng('fixture.iso', self.root, 'amd64', '8.3'),
                             sum(map(len, files.values())))
            tree = folder / 'xcp-ng-install'
            for name, data in files.items():
                self.assertEqual((tree / name).read_bytes(), data)
            for arch, version in [('amd64', '9.0'), ('arm64', '8.3')]:
                with self.assertRaises(media.MediaError):
                    media.prepare_xcp_ng('fixture.iso', self.root, arch, version)
            del files['boot/xen.gz']
            with self.assertRaises(media.MediaError):
                media.prepare_xcp_ng('fixture.iso', self.root, 'amd64', '8.3')
            self.assertEqual((tree / 'boot/xen.gz').read_bytes(), b'xen')

    def test_agama_download_rejects_an_iso_with_a_wrong_or_missing_sha512(self):
        image = self.root / 'leap.iso'
        image.write_bytes(b'leap fixture')
        digest = hashlib.sha512(image.read_bytes()).hexdigest()
        script = (SCRIPTS / 'bootstrap-download-image-iso.sh').read_text(encoding='utf-8')
        verify = re.search(r'^verify_downloaded_iso\(\) \{\n.*?^\}', script, re.M | re.S).group(0)
        for expected, status in [(digest, 0), ('1' * 128, 1), ('', 1)]:
            result = self.bash(f'distro=opensuse\niso_path={image}\n{verify}\nverify_downloaded_iso',
                               OPENSUSE_ISO_SHA512=expected)
            self.assertEqual(result.returncode, status, result.stderr)

    def test_agama_import_verifies_the_full_sles_iso_before_preparation(self):
        spec = importlib.util.spec_from_file_location('prepare_pxe_media', SCRIPTS / 'prepare-pxe-media.py')
        media = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(media)
        iso = self.root / 'dvd.iso'
        iso.write_bytes(b'SLES Full fixture')
        files = {
            'LiveOS/squashfs.img': b'live',
            'install/repodata/repomd.xml': b'repomd',
            'install/aarch64/sles-release-16.0-1.aarch64.rpm': b'sles',
            'boot/aarch64/loader/linux': b'kernel',
            'boot/aarch64/loader/initrd': b'initrd',
        }
        def directory(root, relative):
            folder = root / relative
            folder.mkdir(parents=True, exist_ok=True)
            return folder

        def listing(_):
            return '-tIso', '\n\n'.join(f'Path = {path}\nSize = {len(data)}' for path, data in files.items())

        def extract(args, *, stdout, **_):
            stdout.write(files[args[-1]])

        request = dict(kind='sles', source='dvd.iso', sha256='1' * 64, profile='', remote=False, confirmed=True)
        with patch.object(media, 'directory', side_effect=directory), patch.object(media, 'make_private'), \
                patch.object(media, 'local_file', return_value=iso), \
                patch.object(media.windows, 'iso_listing', side_effect=listing) as list_iso, \
                patch.object(media.subprocess, 'run', side_effect=extract):
            with self.assertRaisesRegex(media.MediaError, 'ne correspond pas au média'):
                media.prepare(request, self.root, Mock())
            list_iso.assert_not_called()
            digest = hashlib.sha256(iso.read_bytes()).hexdigest()
            request['sha256'] = digest
            manifest = self.root / 'media/sles' / digest
            release = files.pop('install/aarch64/sles-release-16.0-1.aarch64.rpm')
            with self.assertRaisesRegex(media.MediaError, 'ISO Full officielle'):
                media.prepare(request, self.root, Mock())
            self.assertFalse(manifest.exists())
            files['install/aarch64/sles-release-16.0-1.aarch64.rpm'] = release
            media.prepare(request, self.root, Mock())
            self.assertEqual((manifest / 'linux').read_bytes(), b'kernel')
            self.assertEqual((manifest / 'initrd.gz').read_bytes(), b'initrd')
            self.assertEqual((manifest / 'source.iso').read_bytes(), iso.read_bytes())
            self.assertEqual((manifest / '.pxe-media.json').read_text(), '{"arch": "arm64"}')

    def test_only_a_web_address_is_requested(self):
        for name in ('wget', 'curl'):
            self.tool(name, '#!/bin/sh\necho "$*" >> "$RECORD/requests"\nexit 1\n')
        (self.root / 'database_selection.py').write_text('import os\nprint(os.environ["PXE_DB_PATH"])\n')
        web = 'https://mirror.example/file'
        for script in ('bootstrap-download-image.sh', 'bootstrap-download-image-iso.sh'):
            for column in ('kernel_url', 'initrd_url', 'firmware_url', 'iso_url'):
                if (column == 'iso_url') != script.endswith('-iso.sh') and column != 'firmware_url':
                    continue
                for address, requested in ((web, True), ('--version', False), ('file:///etc/hostname', False),
                                           ('https://mirror.example/a b', False)):
                    with self.subTest(script=script, column=column, address=address):
                        (self.root / 'requests').unlink(missing_ok=True)
                        base = self.root / 'images.sqlite'
                        base.unlink(missing_ok=True)
                        urls = dict.fromkeys(('kernel_url', 'initrd_url', 'firmware_url', 'iso_url'), web)
                        urls[column] = address
                        with sqlite3.connect(base) as db:
                            db.execute('CREATE TABLE os_images(id INTEGER PRIMARY KEY, distro, version, version_full, arch,'
                                       ' kernel_url, initrd_url, firmware_url, iso_url, codename, extract_method,'
                                       ' status, message, progress_percent, updated_at, error_msg)')
                            db.execute("INSERT INTO os_images VALUES(1,'debian','13','13.1.0','amd64',?,?,?,?,'trixie',"
                                       "'direct','downloading',NULL,0,NULL,NULL)", tuple(urls.values()))
                        db.close()
                        result = self.bash(f'exec bash "{SCRIPTS / script}"', IMAGE_ID='1', PXE_DB_PATH=str(base),
                                           PXE_APP_DIR=str(self.root),
                                           HTTP_ROOT=str(self.root / 'http'), PXE_SERVICE_MANAGER='')
                        self.assertNotEqual(result.returncode, 0)
                        db = sqlite3.connect(base)
                        outcome = db.execute('SELECT status, error_msg FROM os_images').fetchone()
                        db.close()
                        refused = ('failed', 'Adresse de téléchargement invalide')
                        if requested:
                            self.assertNotEqual(outcome, refused)
                        else:
                            self.assertEqual(outcome, refused, result.stderr)
                            self.assertFalse((self.root / 'requests').exists())

    def test_announced_iso_size_is_a_plain_number(self):
        text = (SCRIPTS / 'bootstrap-download-image-iso.sh').read_text(encoding='utf-8')
        block = re.search(r'^publish "\$label · préparation du téléchargement…" 1\n(.*?)(?=^echo )',
                          text, re.M | re.S)[1]
        self.tool('curl', '#!/bin/sh\nprintf "Content-Length: %s\\r\\n" "$ANNOUNCED"\n')
        for announced, expected in (('12345678', '12345678'), ('12abc', '0'), ('1+1', '0'), ('-5', '0'), ('9' * 30, '0')):
            with self.subTest(announced=announced):
                result = self.bash(f'iso_url=https://mirror.example/image.iso\n{block}\necho "$iso_size"',
                                   ANNOUNCED=announced)
                self.assertEqual(result.stdout.strip(), expected)

    def test_finalization_cannot_start_after_cancellation(self):
        base = self.root / 'images.sqlite'
        with sqlite3.connect(base) as db:
            db.executescript((SCRIPTS.parents[2] / 'app/db/schema.sqlite.sql').read_text())
            db.execute("INSERT INTO os_images(id,distro,version,status) VALUES(1,'debian','13','downloading')")
            command = f'source "{SCRIPTS}/lib-image-verify.sh"\nbegin_image_finalization'
            for before, after, code in (('downloading', 'finalizing', 0), ('cancelling', 'cancelling', 1)):
                with self.subTest(status=before):
                    db.execute("UPDATE os_images SET status=? WHERE id=1", (before,))
                    db.commit()
                    result = self.bash(command, IMAGE_ID='1', PXE_DB_PATH=str(base))
                    self.assertEqual(result.returncode, code, result.stderr)
                    self.assertEqual(db.execute("SELECT status FROM os_images WHERE id=1").fetchone()[0], after)

    def test_failed_transfer_names_the_host_without_the_url(self):
        self.tool('curl', '#!/bin/sh\nexit 28\n')
        self.tool('wget', '#!/bin/sh\nexit 4\n')
        self.tool('stat', '#!/bin/sh\necho 1000000000\n')
        (self.root / 'database_selection.py').write_text('import os\nprint(os.environ["PXE_DB_PATH"])\n')
        base = self.root / 'images.sqlite'
        url = 'https://downloads.example:8443/path/image?token=fixture'
        with sqlite3.connect(base) as db:
            db.executescript((SCRIPTS.parents[2] / 'app/db/schema.sqlite.sql').read_text())
            db.execute("INSERT INTO os_images(id,distro,version,version_full,arch,kernel_url,initrd_url,iso_url,status) "
                       "VALUES(1,'debian','13','13','arm64',?, ?, ?, 'downloading')", (url, url, url))
            for script in ('bootstrap-download-image.sh', 'bootstrap-download-image-iso.sh'):
                with self.subTest(script=script):
                    db.execute("UPDATE os_images SET status='pending',error_msg=NULL WHERE id=1")
                    db.commit()
                    result = self.bash(f'exec bash "{SCRIPTS / script}"', IMAGE_ID='1', PXE_APP_DIR=str(self.root),
                                       PXE_DB_PATH=str(base), PXE_SERVICE_MANAGER='')
                    self.assertEqual(result.returncode, 1, result.stderr)
                    status, message = db.execute("SELECT status,error_msg FROM os_images WHERE id=1").fetchone()
                    self.assertEqual(status, 'failed')
                    self.assertIn('depuis downloads.example.', message)
                    for fragment in ('https://', '8443', '/path/', 'token='):
                        self.assertNotIn(fragment, message + result.stdout + result.stderr)

    def test_cancellation_prevents_preparing_the_new_catalogue_isos(self):
        self.tool('curl', '''#!/bin/bash
set -eu
while [ "$#" -gt 0 ] && [ "$1" != -o ]; do shift; done
[[ "$#" = 3 && "$3" = "$ORACLE_CHECKSUM_URL" ]] || exit 1
printf media > "$2"
''')
        self.tool('stat', '#!/bin/sh\necho 524288\n')
        self.tool('gpgv', '#!/bin/bash\nprintf "%s  dvd.iso\\n%s  boot.iso\\n" "$SHA256" "$SHA256" > "$6"\n')
        self.tool('python3', '''#!/bin/bash
if [[ "$1" = */prepare-pxe-media.py ]]; then
    if [[ "$2" = --probe-iso ]]; then
        printf '%s\\n' "$3" >> "$RECORD/probes"
        echo 5
        exit 0
    fi
    if [[ "$2" = --download-iso ]]; then
        printf '%s\\n' "$3" >> "$RECORD/transfers"
        printf media > "$4"
        if [[ "$3" = "$CANCEL_URL" ]]; then
            [ "$(sqlite3 "$PXE_DB_PATH" 'SELECT status FROM os_images WHERE id=1')" = downloading ] || exit 1
            sqlite3 "$PXE_DB_PATH" "UPDATE os_images SET status='cancelling' WHERE id=1"
            touch "$RECORD/cancelled"
        fi
        exit 0
    fi
    touch "$RECORD/prepared"
    exit 1
fi
exec "$FIXTURE_PYTHON" "$@"
''')
        (self.root / 'database_selection.py').write_text('import os\nprint(os.environ["PXE_DB_PATH"])\n')
        base = self.root / 'images.sqlite'
        dvd = 'https://downloads.example/dvd.iso'
        boot = 'https://downloads.example/boot.iso'
        with sqlite3.connect(base) as db:
            db.executescript((SCRIPTS.parents[2] / 'app/db/schema.sqlite.sql').read_text())
            for distro, version in (('oracle', '10.3'), ('opensuse', '16.0'), ('xcp-ng', '8.3')):
                with self.subTest(distro=distro):
                    for name in ('cancelled', 'probes', 'transfers'):
                        (self.root / name).unlink(missing_ok=True)
                    db.execute('DELETE FROM os_images')
                    db.execute("INSERT INTO os_images(id,distro,version,version_full,arch,iso_url,status) "
                               "VALUES(1,?,?,?,'amd64',?,'downloading')", (distro, version, version, dvd))
                    db.commit()
                    result = self.bash(f'exec bash "{SCRIPTS / "bootstrap-download-image-iso.sh"}"',
                                       IMAGE_ID='1', PXE_APP_DIR=str(self.root), PXE_DB_PATH=str(base),
                                       PXE_SERVICE_MANAGER='', FIXTURE_PYTHON=sys.executable,
                                       ORACLE_BOOT_URL=boot, ORACLE_CHECKSUM_URL='https://downloads.example/sums',
                                       ORACLE_CD_KEYRING=str(base), CANCEL_URL=boot if distro == 'oracle' else dvd,
                                       SHA256=hashlib.sha256(b'media').hexdigest(),
                                       OPENSUSE_ISO_SHA512=hashlib.sha512(b'media').hexdigest(),
                                       XCP_NG_ISO_SHA256=hashlib.sha256(b'media').hexdigest())
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertTrue((self.root / 'probes').exists(), result.stderr)
                    self.assertEqual((self.root / 'probes').read_text().splitlines(), [dvd])
                    self.assertEqual((self.root / 'transfers').read_text().splitlines(),
                                     [dvd, boot] if distro == 'oracle' else [dvd])
                    self.assertTrue((self.root / 'cancelled').exists(), result.stderr)
                    self.assertFalse((self.root / 'prepared').exists())
                    self.assertEqual(db.execute('SELECT status FROM os_images WHERE id=1').fetchone()[0], 'cancelling')

    def test_iso_transfers_check_each_network_address(self):
        spec = importlib.util.spec_from_file_location('prepare', SCRIPTS / 'prepare-pxe-media.py')
        media = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(media)
        url = 'https://downloads.example/image.iso'
        redirect = Mock(status=302)
        redirect.getheader.return_value = 'https://miroir.example/image.iso'
        target = self.root / 'image.iso'
        for fetch in (lambda: media.probe_iso(url), lambda: media.download_iso(url, target, 64)):
            image = Mock(status=200)
            image.getheader.side_effect = {'Content-Length': '5'}.get
            image.read.side_effect = [b'media', b'']
            with (patch.object(media.PublicHttpsConnection, 'request', lambda connection, *_a, **_kw: connection.connect()),
                  patch.object(media.PublicHttpsConnection, 'getresponse', side_effect=[redirect, image]),
                  patch.object(media.socket, 'getaddrinfo', side_effect=[
                      [(None, None, None, None, ('93.184.216.34', 443))],
                      [(None, None, None, None, ('192.0.2.10', 443))],
                  ]) as resolve,
                  patch.object(media.socket, 'create_connection') as connect,
                  patch.object(media.ssl, 'create_default_context') as tls):
                with self.assertRaisesRegex(media.MediaError, 'adresse publique'):
                    fetch()
                self.assertEqual(resolve.call_args_list, [
                    call('downloads.example', 443, type=media.socket.SOCK_STREAM),
                    call('miroir.example', 443, type=media.socket.SOCK_STREAM),
                ])
                self.assertEqual(len(connect.call_args_list), 1)
                self.assertEqual(connect.call_args.args[0], ('93.184.216.34', 443))
                tls.return_value.wrap_socket.assert_called_once_with(
                    connect.return_value, server_hostname='downloads.example')
                self.assertFalse(target.exists())

    def test_iso_size_and_download_use_validated_byte_ranges(self):
        spec = importlib.util.spec_from_file_location('prepare', SCRIPTS / 'prepare-pxe-media.py')
        media = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(media)
        url = 'https://downloads.example/image.iso'
        target = self.root / 'image.iso'

        def response(status, data=b'', **headers):
            response = BytesIO(data)
            response.status = status
            response.getheader = headers.get
            return response

        with patch.object(media, 'PublicHttpsConnection') as connection:
            mirror = connection.return_value
            mirror.getresponse.side_effect = [
                response(405), response(206, **{'Content-Range': 'bytes 0-0/5'}),
                response(200, b'me', **{'Content-Length': '5'}),
                response(206, b'dia', **{'Content-Length': '3', 'Content-Range': 'bytes 2-4/5'}),
            ]
            self.assertEqual(media.probe_iso(url), 5)
            media.download_iso(url, target, 5)
            self.assertEqual(target.read_bytes(), b'media')
            self.assertEqual(mirror.request.call_args_list, [
                call('HEAD', '/image.iso'),
                call('GET', '/image.iso', headers={'Range': 'bytes=0-0'}),
                call('GET', '/image.iso'),
                call('GET', '/image.iso', headers={'Range': 'bytes=2-'}),
            ])
            target.write_bytes(b'me')
            mirror.getresponse.side_effect = None
            mirror.getresponse.return_value = response(206, b'dia', **{'Content-Range': 'bytes 1-3/4'})
            with self.assertRaisesRegex(media.MediaError, 'reprise'):
                media.download_iso(url, target, 5)
            self.assertEqual(target.read_bytes(), b'me')


if __name__ == '__main__':
    unittest.main()
