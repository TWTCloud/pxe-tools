#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Proxmox VE and RHEL media receive the Secure Boot signature of this server."""
import hashlib
import importlib.util
import os
from pathlib import Path
import shutil
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from fixtures import secure_boot_tools


SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
sys.path.insert(0, str(SCRIPTS))
SPEC = importlib.util.spec_from_file_location('prepare_pxe_media', SCRIPTS / 'prepare-pxe-media.py')
MEDIA = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MEDIA)
PROXMOX = MEDIA.load('proxmox_media', 'proxmox-media.py')
UPSTREAM = b'MZ fixture-kernel'
SIGNED = UPSTREAM + secure_boot_tools.SIGNATURE

# The stand-in reads the DVD from a directory.
SEVEN_ZIP = '''#!/usr/bin/env python3
import pathlib, shutil, sys
args = sys.argv[1:]
if args[0] == 'l':
    dvd = pathlib.Path(args[-1])
    for file in dvd.rglob('*'):
        if file.is_file():
            print(f'Path = {file.relative_to(dvd)}\\nSize = {file.stat().st_size}\\n')
else:
    destination = next(arg[2:] for arg in args if arg.startswith('-o'))
    shutil.copytree(args[-2], destination, dirs_exist_ok=True)
'''
DPKG_DEB = '''#!/usr/bin/env bash
set -euo pipefail
mkdir -p "$3/usr/bin"
cat > "$3/usr/bin/proxmox-auto-install-assistant" <<'ASSISTANT'
#!/usr/bin/env bash
set -euo pipefail
output="${!#}"
cp "$PXE_FAKE_KERNEL" "$output/vmlinuz"
printf initrd > "$output/initrd.img"
printf iso > "$output/prepared.iso"
ASSISTANT
chmod 755 "$3/usr/bin/proxmox-auto-install-assistant"
'''


def directory(root, relative):
    path = root / relative
    path.mkdir(parents=True, exist_ok=True)
    return path


def replace_kernel(path):
    path.unlink()
    path.write_bytes(UPSTREAM)
    path.chmod(0o444)


class MediaKernelSignature(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory(prefix='pxe-media-signature-')
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)
        self.http = directory(self.root, 'http')
        self.kernel = self.root / 'vmlinuz'
        tools = directory(self.root, 'bin')
        secure_boot_tools.install(tools)
        for name, script in (('7z', SEVEN_ZIP), ('dpkg-deb', DPKG_DEB)):
            (tools / name).write_text(script, encoding='ascii')
            (tools / name).chmod(0o755)
        environment = patch.dict(os.environ, {
            'PATH': f"{tools}{os.pathsep}{os.environ['PATH']}",
            'MOK_DIR': str(directory(self.root, 'mok')),
            'PXE_FAKE_KERNEL': str(self.kernel),
        })
        environment.start()
        self.addCleanup(environment.stop)

    def assert_signed(self, kernel):
        self.assertEqual(kernel.read_bytes(), SIGNED)
        self.assertEqual(kernel.stat().st_mode & 0o777, 0o444)
        self.assertEqual(list(kernel.parent.glob('.sign.*')), [])

    def prepare_rhel(self, kernel, location):
        dvd = self.root / 'dvd'
        files = {'images/install.img': b'stage2', 'images/pxeboot/vmlinuz': kernel,
                 'images/pxeboot/initrd.img': b'initrd', 'BaseOS/repodata/repomd.xml': b'baseos',
                 'AppStream/repodata/repomd.xml': b'appstream'}
        for name, content in files.items():
            directory(dvd, Path(name).parent)
            (dvd / name).write_bytes(content)
        (dvd / '.treeinfo').write_text(
            '[general]\narch = x86_64\nfamily = Red Hat Enterprise Linux\nversion = 9.9\n[checksums]\n'
            + ''.join(f'{name} = sha256:{hashlib.sha256(files[name]).hexdigest()}\n'
                      for name in MEDIA.RHEL_BOOT), encoding='ascii')
        with tempfile.TemporaryDirectory(dir=self.root) as stage:
            return MEDIA.prepare_rhel(dvd, Path(stage), location)

    def test_rhel_kernel_is_signed_after_verification(self):
        digest = 'a' * 64
        location = directory(self.http, 'media/rhel9') / digest
        self.assertIn('RHEL 9.9 amd64', self.prepare_rhel(UPSTREAM, location))
        kernel = location / 'images/pxeboot/vmlinuz'
        self.assert_signed(kernel)

        # Media prepared by an earlier version only miss the signature.
        replace_kernel(kernel)
        request = {'kind': 'rhel9', 'sha256': digest, 'profile': '', 'source': 'absent.iso', 'remote': False}
        for _ in range(2):
            with patch.object(MEDIA, 'directory', directory):
                self.assertIn('déjà préparé', MEDIA.prepare(request, self.http, lambda percent: None))
            self.assert_signed(kernel)

    def test_rhel_kernel_that_cannot_be_signed_is_not_published(self):
        location = directory(self.http, 'media/rhel9') / ('a' * 64)
        with self.assertRaisesRegex(MEDIA.MediaError, 'clé Secure Boot'):
            self.prepare_rhel(b'not a PE image', location)
        self.assertFalse(location.exists())

    def prepare_proxmox(self, kernel):
        self.kernel.write_bytes(kernel)
        digest = 'b' * 64
        request = {'source': 'arm64', 'proxmox_version': '9.2-1', 'sha256': digest,
                   'profile': f"192.0.2.1:443:{'c' * 64}", 'remote': False}

        def download(url, target, hosts, progress=None):
            target.write_bytes(b'fixture')
            return target

        def fingerprint(path):
            return digest if path.suffix == '.iso' else PROXMOX.ASSISTANT_HASH['amd64']

        with (patch.object(PROXMOX.platform, 'machine', return_value='x86_64'),
              patch.object(shutil, 'which', return_value='/usr/bin/fixture'),
              patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=12 * 1024**3))):
            return PROXMOX.prepare(request, self.http, download, fingerprint, directory,
                                   MEDIA.sign_kernel, MEDIA.MediaError, lambda percent: None)

    def test_proxmox_kernel_is_signed_before_publication(self):
        self.assertIn('prêt dans le menu PXE', self.prepare_proxmox(UPSTREAM))
        kernel = self.http / 'netboot/proxmox/9.2-1/arm64/linux'
        self.assert_signed(kernel)

        replace_kernel(kernel)
        for _ in range(2):
            self.assertIn('déjà prêt', self.prepare_proxmox(UPSTREAM))
            self.assert_signed(kernel)

    def test_proxmox_kernel_that_cannot_be_signed_is_not_published(self):
        with self.assertRaisesRegex(MEDIA.MediaError, 'clé Secure Boot'):
            self.prepare_proxmox(b'not a PE image')
        self.assertFalse((self.http / 'netboot/proxmox/9.2-1/arm64').exists())


if __name__ == '__main__':
    unittest.main()
