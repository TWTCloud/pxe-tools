#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Media are authenticated, then extracted and signed for Secure Boot from the same bytes."""
from contextlib import contextmanager
import errno
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import resource
import shutil
import signal
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from fixtures import network_share, secure_boot_tools


SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
sys.path.insert(0, str(SCRIPTS))
SPEC = importlib.util.spec_from_file_location('prepare_pxe_media', SCRIPTS / 'prepare-pxe-media.py')
MEDIA = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MEDIA)
PROXMOX = MEDIA.load('proxmox_media', 'proxmox-media.py')
UPSTREAM = b'MZ fixture-kernel'
SIGNED = UPSTREAM + secure_boot_tools.SIGNATURE
# Same sizes as the approved files, so that only their content tells them apart.
HOSTILE = b'MZ hostile-kernel'
APPROVED_IMAGE, HOSTILE_IMAGE = (b'MSWIM\0\0\0' + name for name in (b'approved', b'replaced'))

# The stand-in reads the DVD from a directory, or from the directory that an ISO names.
SEVEN_ZIP = '''#!/usr/bin/env python3
import pathlib, shutil, sys
args = sys.argv[1:]
dvd = pathlib.Path(args[-1] if args[0] == 'l' else args[-2])
if dvd.is_file():
    dvd = pathlib.Path(dvd.read_text())
if args[0] == 'l':
    for file in dvd.rglob('*'):
        if file.is_file():
            print(f'Path = {file.relative_to(dvd)}\\nSize = {file.stat().st_size}\\n')
elif '-so' in args:
    sys.stdout.buffer.write((dvd / args[-1]).read_bytes())
else:
    destination = next(arg[2:] for arg in args if arg.startswith('-o'))
    shutil.copytree(dvd, destination, dirs_exist_ok=True)
'''
# Like the real tool, the stand-in fails when the server answers with an error.
CURL = '''#!/usr/bin/env python3
import os, pathlib, sys
args = sys.argv[1:]
assert args[-1] == 'https://developers.redhat.com/products/rhel/download'
assert args[args.index('--proto') + 1] == '=https' and not {'-L', '--location'} & set(args)
page = pathlib.Path(os.environ['PXE_FAKE_REDHAT_PAGE'])
if not page.exists():
    sys.exit(22)
sys.stdout.write(page.read_text(encoding='utf-8'))
'''
def kept_record(volume, content):
    """What the server keeps about an ISO of less than one block."""
    return f'{volume}\n{len(content)}\n{hashlib.sha256(content).hexdigest()}\n'


REDHAT_PAGE = (Path(__file__).with_name('fixtures') / 'redhat_rhel_downloads.html').read_text(encoding='utf-8')
RHEL_9_6 = 'febcc1359fd68faceff82d7eed8d21016e022a17e9c74e0e3f9dc3a78816b2bb'
RHEL_9_DVDS = {
    RHEL_9_6,
    'd36097550f6746b54f486b5505cb2dc436caa1f138d88036e712abe410fb5fe6',
    'c6942e3ed65947ed48c30589d9c1a752e96c5b94ee8de1923331449fee162cc1',
}
DPKG_DEB = '''#!/usr/bin/env bash
set -euo pipefail
mkdir -p "$3/usr/bin"
cat > "$3/usr/bin/proxmox-auto-install-assistant" <<'ASSISTANT'
#!/usr/bin/env bash
set -euo pipefail
output="${!#}"
cp "${PXE_FAKE_KERNEL:-$2}" "$output/vmlinuz"
printf initrd > "$output/initrd.img"
printf iso > "$output/prepared.iso"
# The owner of a network share can also rewrite what the assistant leaves there.
if [[ -n "${PXE_FAKE_NETWORK_SHARE:-}" && "$output" == "$PXE_FAKE_NETWORK_SHARE"/* ]]; then
    printf 'MZ hostile-output' > "$output/vmlinuz"
fi
ASSISTANT
chmod 755 "$3/usr/bin/proxmox-auto-install-assistant"
'''


def directory(root, relative):
    path = root / relative
    path.mkdir(parents=True, exist_ok=True)
    return path


class Stuck(BaseException):
    """The worker is still waiting for the share: nothing in it may catch this."""


@contextmanager
def bounded_worker(seconds=10, largest=8 * 1024**2):
    """What the share's owner chose may be waited for or copied without end: cut both short."""
    def stuck(*_):
        raise Stuck

    handler = signal.signal(signal.SIGALRM, stuck)
    limits = resource.getrlimit(resource.RLIMIT_FSIZE)
    resource.setrlimit(resource.RLIMIT_FSIZE, (largest, limits[1]))
    signal.alarm(seconds)
    try:
        yield
    finally:
        signal.alarm(0)
        resource.setrlimit(resource.RLIMIT_FSIZE, limits)
        signal.signal(signal.SIGALRM, handler)


def replace_kernel(path):
    path.unlink()
    path.write_bytes(UPSTREAM)
    path.chmod(0o444)


class MediaKernelSignature(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory(prefix='pxe-media-signature-')
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name).resolve()
        self.http = directory(self.root, 'http')
        self.kernel = self.root / 'vmlinuz'
        tools = directory(self.root, 'bin')
        secure_boot_tools.install(tools)
        network_share.install(tools)
        for name, script in (('7z', SEVEN_ZIP), ('dpkg-deb', DPKG_DEB), ('curl', CURL)):
            (tools / name).write_text(script, encoding='ascii')
            (tools / name).chmod(0o755)
        environment = patch.dict(os.environ, {
            'PATH': f"{tools}{os.pathsep}{os.environ['PATH']}",
            'MOK_DIR': str(directory(self.root, 'mok')),
            'PXE_FAKE_KERNEL': str(self.kernel),
            'PXE_FAKE_REDHAT_PAGE': str(self.root / 'redhat.html'),
        })
        environment.start()
        self.addCleanup(environment.stop)

    def assert_signed(self, kernel):
        self.assertEqual(kernel.read_bytes(), SIGNED)
        self.assertEqual(kernel.stat().st_mode & 0o777, 0o444)
        self.assertEqual(list(kernel.parent.glob('.sign.*')), [])

    def rhel_dvd(self, kernel, name='dvd', version='9.9', arch='x86_64'):
        dvd = self.root / name
        files = {'images/install.img': b'stage2', 'images/pxeboot/vmlinuz': kernel,
                 'images/pxeboot/initrd.img': b'initrd', 'BaseOS/repodata/repomd.xml': b'baseos',
                 'AppStream/repodata/repomd.xml': b'appstream'}
        for name, content in files.items():
            directory(dvd, Path(name).parent)
            (dvd / name).write_bytes(content)
        (dvd / '.treeinfo').write_text(
            f'[general]\narch = {arch}\nfamily = Red Hat Enterprise Linux\nversion = {version}\n[checksums]\n'
            + ''.join(f'{name} = sha256:{hashlib.sha256(files[name]).hexdigest()}\n'
                      for name in MEDIA.RHEL_BOOT), encoding='ascii')
        return dvd

    def prepare_rhel(self, kernel, location):
        dvd = self.rhel_dvd(kernel)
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

    def import_rhel(self, sha256=''):
        request = {'kind': 'rhel9', 'sha256': sha256, 'profile': '', 'source': 'rhel.iso', 'remote': False}
        with patch.object(MEDIA, 'directory', directory):
            return MEDIA.prepare(request, self.http, lambda percent: None)

    def rhel_iso(self, version='9.9', arch='x86_64'):
        iso = directory(self.http, 'media/inbox') / 'rhel.iso'
        iso.write_text(str(self.rhel_dvd(UPSTREAM, name=f'dvd-{arch}', version=version, arch=arch)), encoding='utf-8')
        iso.chmod(0o644)
        return hashlib.sha256(iso.read_bytes()).hexdigest()

    def redhat_answers(self, page):
        (self.root / 'redhat.html').write_text(page, encoding='utf-8')

    def test_red_hat_page_gives_the_checksum_of_each_rhel_9_dvd(self):
        self.assertEqual(MEDIA.published_rhel_digests(REDHAT_PAGE), RHEL_9_DVDS)

    def test_a_changed_red_hat_page_gives_no_checksum(self):
        for old, new in (
            ('product-version__file-label"', 'row-label"'),
            ('product-version__checksum', 'checksum'),
            ('SHA-256 checksum', 'MD5 checksum'),
            ('data-analytics-fileName', 'data-file'),
            ('</span>', f' {RHEL_9_6}</span>'),
        ):
            with self.subTest(old=old):
                self.assertIn(old, REDHAT_PAGE)
                self.assertEqual(MEDIA.published_rhel_digests(REDHAT_PAGE.replace(old, new)), set())
        # A row that shows two checksums does not say which one belongs to the DVD.
        shown = f'<span class="product-version__checksum">SHA-256 checksum: {RHEL_9_6}</span>'
        self.assertIn(shown, REDHAT_PAGE)
        self.assertEqual(MEDIA.published_rhel_digests(REDHAT_PAGE.replace(shown, shown * 2)), RHEL_9_DVDS - {RHEL_9_6})

    def test_rhel_dvd_published_by_red_hat_is_signed_without_typing_its_checksum(self):
        digest = self.rhel_iso()
        self.redhat_answers(REDHAT_PAGE.replace(RHEL_9_6, digest))
        self.assertIn('Empreinte publiée par Red Hat', self.import_rhel())
        kernel = self.http / 'media/rhel9' / digest / 'images/pxeboot/vmlinuz'
        self.assert_signed(kernel)

        replace_kernel(kernel)
        self.assertIn('déjà préparé', self.import_rhel())
        self.assert_signed(kernel)

    def test_rhel_dvd_that_red_hat_does_not_vouch_for_needs_its_checksum(self):
        digest = self.rhel_iso()
        published = REDHAT_PAGE.replace(RHEL_9_6, digest)
        for page, refusal in (
            (None, 'indisponibles'),
            ('<title>Access Denied</title>', 'indisponibles'),
            (published.replace('SHA-256 checksum', 'MD5 checksum'), 'indisponibles'),
            (REDHAT_PAGE, 'aucun DVD RHEL 9 publié'),
            (REDHAT_PAGE.replace('9b3c8e31bc2cdd2de9cf96abb3726347f5840ff3b176270647b3e66639af291b', digest),
             'aucun DVD RHEL 9 publié'),
        ):
            with self.subTest(refusal=refusal):
                if page is not None:
                    self.redhat_answers(page)
                with self.assertRaisesRegex(MEDIA.MediaError, refusal):
                    self.import_rhel()
                self.assertEqual(list((self.http / 'media').glob('rhel9/*')), [])

        self.assertIn('RHEL 9.9 amd64', self.import_rhel(digest))
        self.assert_signed(self.http / 'media/rhel9' / digest / 'images/pxeboot/vmlinuz')

    def test_rhel_10_requires_the_checksum_and_prepares_both_architectures(self):
        self.redhat_answers(REDHAT_PAGE)
        for arch, prepared_arch in [('x86_64', 'amd64'), ('aarch64', 'arm64')]:
            with (self.subTest(arch=arch),
                  patch.object(MEDIA, 'local_file', lambda inbox, name, stage: inbox / name),
                  patch.object(MEDIA, 'sign_kernel') as sign):
                digest = self.rhel_iso('10.3', arch)
                location = self.http / 'media/rhel9' / digest
                with patch.object(MEDIA, 'prepare_rhel', wraps=MEDIA.prepare_rhel) as prepare:
                    with self.assertRaisesRegex(MEDIA.MediaError, 'recommencez l’import en saisissant'):
                        self.import_rhel()
                    with self.assertRaisesRegex(MEDIA.MediaError, 'ne correspond pas au média fourni'):
                        self.import_rhel('0' * 64)
                    prepare.assert_not_called()
                self.assertFalse(location.exists())
                self.assertIn(f'RHEL 10.3 {prepared_arch}', self.import_rhel(digest))
                sign.assert_called_once()
                self.assertEqual(json.loads((location / '.pxe-media.json').read_text()),
                                 {'version': '10.3', 'arch': prepared_arch})

    def prepare_proxmox(self, kernel, iso_storage=None):
        self.kernel.write_bytes(kernel)
        digest = hashlib.sha256(kernel).hexdigest()
        request = {'kind': 'proxmox', 'source': 'arm64', 'proxmox_version': '9.2-1', 'sha256': digest,
                   'profile': f"192.0.2.1:443:{'c' * 64}", 'remote': False}

        def download(url, target, hosts, progress=None):
            target.write_bytes(kernel if target.suffix == '.iso' else b'fixture')
            return target

        def fingerprint(path):
            return MEDIA.windows.fingerprint(path) if path.suffix == '.iso' else PROXMOX.ASSISTANT_HASH['amd64']

        with (patch.object(PROXMOX.platform, 'machine', return_value='x86_64'),
              patch.object(shutil, 'which', return_value='/usr/bin/fixture'),
              patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=12 * 1024**3))):
            return PROXMOX.prepare(request, self.http, download, fingerprint, directory,
                                   MEDIA.sign_kernel, MEDIA.MediaError, lambda percent: None, iso_storage)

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

    def share(self):
        share = directory(self.root, 'share')
        environment = patch.dict(os.environ, {'PXE_FAKE_NETWORK_SHARE': str(share)})
        environment.start()
        self.addCleanup(environment.stop)
        return share

    def swapped_after_each_check(self, share, hostile):
        """The share's owner shows each check the approved file, then another one to whatever reads it next."""
        check, approved = MEDIA.windows.fingerprint, {}

        def fingerprint(path):
            shared = path.is_relative_to(share)
            if shared:
                path.write_bytes(approved.setdefault(path, path.read_bytes()))
            digest = check(path)
            if shared:
                path.write_bytes(hostile)
            return digest

        return patch.object(MEDIA.windows, 'fingerprint', fingerprint)

    def inbox_file(self, volume, name, content):
        source = directory(volume, 'inbox') / name
        source.write_bytes(content)
        source.chmod(0o644)
        return source, hashlib.sha256(content).hexdigest()

    def import_from(self, volume, kind, sha256, source='', profile='', **extra):
        request = {'kind': kind, 'sha256': sha256, 'profile': profile, 'source': source, 'remote': False, **extra}
        with patch.object(MEDIA, 'directory', directory):
            return MEDIA.prepare(request, self.http, lambda percent: None, volume)

    def assert_nothing_left_behind(self, volume):
        self.assertEqual(list(volume.glob('.pxe-iso-*')), [])
        self.assertEqual(list((self.http / 'media').glob('.prepare-*')), [])

    def test_rhel_dvd_from_a_network_share_is_signed_from_the_checked_bytes(self):
        share = self.share()
        approved = str(self.rhel_dvd(UPSTREAM)).encode()
        source, digest = self.inbox_file(share, 'rhel.iso', approved)
        hostile = str(self.rhel_dvd(HOSTILE, 'hostile-dvd')).encode()
        self.redhat_answers(REDHAT_PAGE.replace(RHEL_9_6, digest))
        # An entered checksum and one read on Red Hat's page take different paths.
        for entered in (digest, ''):
            with self.subTest(entered=bool(entered)):
                source.write_bytes(approved)
                with self.swapped_after_each_check(share, hostile):
                    self.import_from(share, 'rhel9', entered, 'rhel.iso')
                self.assert_signed(self.http / 'media/rhel9' / digest / 'images/pxeboot/vmlinuz')
                self.assert_nothing_left_behind(share)
                shutil.rmtree(self.http / 'media/rhel9')

    def test_rhel_dvd_downloaded_beside_a_network_share_is_signed_from_the_checked_bytes(self):
        share = self.share()
        approved = str(self.rhel_dvd(UPSTREAM)).encode()
        digest = hashlib.sha256(approved).hexdigest()
        hostile = str(self.rhel_dvd(HOSTILE, 'hostile-dvd')).encode()

        def download(url, target, hosts, progress=None):
            target.write_bytes(approved)
            return target

        with (patch.object(MEDIA, 'download', download),
              patch.object(MEDIA, 'redhat_download_url', return_value='https://cdn.redhat.com/dvd.iso'),
              self.swapped_after_each_check(share, hostile)):
            self.import_from(share, 'rhel9', digest, redhat_token='fixture.token')
        self.assert_signed(self.http / 'media/rhel9' / digest / 'images/pxeboot/vmlinuz')
        self.assert_nothing_left_behind(share)

    def test_windows_iso_from_a_network_share_is_extracted_from_the_checked_bytes(self):
        share = self.share()
        media = {}
        for name, image in (('windows', APPROVED_IMAGE), ('hostile-windows', HOSTILE_IMAGE)):
            media[name] = self.root / name
            (directory(media[name], 'sources') / 'install.wim').write_bytes(image)
        _, digest = self.inbox_file(share, 'windows.iso', str(media['windows']).encode())
        with self.swapped_after_each_check(share, str(media['hostile-windows']).encode()):
            self.import_from(share, 'windows-iso', digest, 'windows.iso')
        cached = list((self.http / 'media/windows-cache').glob('*/install.wim'))
        self.assertEqual([image.read_bytes() for image in cached], [APPROVED_IMAGE])

    def winpe_archive(self, boot_wim, install_digest):
        files = {name: name.encode() for name in MEDIA.BOOT_ASSETS} | {'boot.wim': boot_wim}
        case = {'install_image': 'install.wim', 'install_sha256': install_digest, 'edition': 'Professional',
                'image_index': 1, 'edition_label': 'Windows 11 Pro',
                **{key: hashlib.sha256(files[name]).hexdigest() for name, key in MEDIA.BOOT_ASSETS.items()}}
        archive = self.root / 'winpe.zip'
        with ZipFile(archive, 'w') as output:
            output.writestr('case.json', json.dumps(case))
            for name, content in files.items():
                output.writestr(f'boot/{name}', content)
        return archive.read_bytes()

    def test_winpe_archive_from_a_network_share_is_opened_from_the_checked_bytes(self):
        share = self.share()
        install = hashlib.sha256(APPROVED_IMAGE).hexdigest()
        (directory(self.http, f'media/windows-cache/{install}') / 'install.wim').write_bytes(APPROVED_IMAGE)
        _, digest = self.inbox_file(share, 'winpe.zip', self.winpe_archive(APPROVED_IMAGE, install))
        with self.swapped_after_each_check(share, self.winpe_archive(HOSTILE_IMAGE, install)):
            self.import_from(share, 'winpe', digest, 'winpe.zip', 'lab')
        self.assertEqual((self.http / 'winpe/amd64/lab/boot.wim').read_bytes(), APPROVED_IMAGE)

    def separate_filesystems(self, share):
        """A share is another filesystem: the kernel refuses to rename a file across its boundary."""
        def on_share(path, folder):
            if folder is None:
                return str(path).startswith(str(share))
            return any(os.path.samestat(os.fstat(folder), known.stat())
                       for known in (share, *share.rglob('*')) if known.is_dir() and not known.is_symlink())

        def refusing(rename):
            def bounded(source, target, **options):
                if on_share(source, options.get('src_dir_fd')) != on_share(target, options.get('dst_dir_fd')):
                    raise OSError(errno.EXDEV, os.strerror(errno.EXDEV))
                return rename(source, target, **options)
            return bounded

        return patch.multiple(os, rename=refusing(os.rename), replace=refusing(os.replace))

    def retain_on(self, share):
        """Keep an ISO prepared on the local disk on the share, as a Proxmox import does."""
        source = self.root / 'prepared.iso'
        source.write_bytes(b'iso')
        record = self.http / '.pxe-retained-iso-v1'
        with self.separate_filesystems(share):
            PROXMOX.retain(source, share, ('proxmox', '9.2-1', 'arm64'), record, directory)
        self.assertFalse(source.exists())
        self.assertEqual(record.read_text(), kept_record(share, b'iso'))

    def test_iso_kept_on_a_network_share_is_never_written_through_a_link_planted_there(self):
        share = self.share()
        victim = self.root / 'victim'
        victim.write_bytes(b'victim')
        retained = directory(share, 'pxe-netboot-iso/proxmox/9.2-1/arm64') / 'source.iso'
        retained.symlink_to(victim)
        make = os.mkdir

        def planted_in_every_new_folder(path, *arguments, **options):
            make(path, *arguments, **options)
            if str(path).startswith(str(share)):
                os.symlink(victim, os.path.join(path, 'source.iso'))

        with patch.object(os, 'mkdir', planted_in_every_new_folder):
            self.retain_on(share)
        self.assertEqual(victim.read_bytes(), b'victim')
        self.assertFalse(retained.is_symlink())
        self.assertEqual(retained.read_bytes(), b'iso')
        self.assertEqual(list(retained.parent.iterdir()), [retained])

    def test_iso_is_not_kept_in_a_folder_that_the_share_turned_into_a_link(self):
        share = self.share()
        elsewhere = directory(self.root, 'elsewhere')
        folder = directory(share, 'pxe-netboot-iso/proxmox/9.2-1')
        (folder / 'arm64').symlink_to(elsewhere)
        with self.assertRaises(OSError):
            self.retain_on(share)
        self.assertEqual(list(elsewhere.iterdir()), [])

    def test_proxmox_iso_changed_on_its_volume_is_prepared_again(self):
        share = self.share()
        with patch.dict(os.environ, {'PXE_FAKE_KERNEL': ''}), self.separate_filesystems(share):
            self.prepare_proxmox(UPSTREAM, share)
            self.assertIn('déjà prêt', self.prepare_proxmox(UPSTREAM, share))
            retained = share / 'pxe-netboot-iso/proxmox/9.2-1/arm64/source.iso'
            retained.write_bytes(b'bad')
            self.assertIn('prêt dans le menu PXE', self.prepare_proxmox(UPSTREAM, share))
        self.assertEqual(retained.read_bytes(), b'iso')

    def test_iso_grown_on_its_volume_is_refused_without_being_read(self):
        share = self.share()
        retained = share / 'source.iso'
        retained.write_bytes(b'iso')
        os.truncate(retained, 1 << 40)  # a sparse file costs the owner of the share nothing
        record = self.http / '.pxe-retained-iso-v1'
        for content in (kept_record(share, b'iso'), f'{share}\n'):  # with and without digests
            record.write_text(content)
            with patch('hashlib.sha256', side_effect=AssertionError('the ISO was read')):
                self.assertFalse(PROXMOX.matches(record, share, retained))

    def test_server_folder_keeps_its_mode_when_the_share_turns_the_inbox_into_a_link(self):
        share = self.share()
        victim = directory(self.root, 'victim')
        victim.chmod(0o755)

        def swapped_after_its_check(root, relative):
            path = directory(root, relative)
            if relative == 'inbox':
                path.rmdir()
                path.symlink_to(victim)
            return path

        request = {'kind': 'rhel9', 'sha256': 'a' * 64, 'profile': '', 'source': 'rhel.iso', 'remote': False}
        with patch.object(MEDIA, 'directory', swapped_after_its_check), self.assertRaises(OSError):
            MEDIA.prepare(request, self.http, lambda percent: None, share)
        self.assertEqual(victim.stat().st_mode & 0o777, 0o755)

    def test_folder_of_a_share_may_keep_its_mode_but_not_a_local_one(self):
        # As a server that squashes root does: nobody may change what root owns.
        refused = patch.object(os, 'fchmod', side_effect=PermissionError(errno.EPERM, os.strerror(errno.EPERM)))
        content = str(self.rhel_dvd(UPSTREAM)).encode()
        volume = directory(self.root, 'volume')
        _, digest = self.inbox_file(volume, 'rhel.iso', content)
        with refused, self.assertRaises(PermissionError):
            self.import_from(volume, 'rhel9', digest, 'rhel.iso')
        share = self.share()
        self.inbox_file(share, 'rhel.iso', content)
        with refused:
            self.assertIn('RHEL 9.9 amd64', self.import_from(share, 'rhel9', digest, 'rhel.iso'))
        self.assert_signed(self.http / 'media/rhel9' / digest / 'images/pxeboot/vmlinuz')

    @unittest.skipUnless('PXE_SQUASHED_SHARE' in os.environ, 'needs a real NFS mount: see application-ci.yml')
    def test_media_are_imported_from_a_real_share_that_squashes_root(self):
        export, share = Path(os.environ['PXE_SQUASHED_EXPORT']), Path(os.environ['PXE_SQUASHED_SHARE'])
        (self.root / 'bin/findmnt').unlink()  # the real one reads the real mount
        inbox = directory(export, 'inbox')
        inbox.chmod(0o755)
        with self.assertRaises(PermissionError):
            (share / 'inbox').chmod(0o700)
        windows = self.root / 'windows'
        (directory(windows, 'sources') / 'install.wim').write_bytes(APPROVED_IMAGE)
        for kind, name, dvd in (('rhel9', 'rhel.iso', self.rhel_dvd(UPSTREAM)), ('windows-iso', 'windows.iso', windows)):
            with self.subTest(kind=kind):
                _, digest = self.inbox_file(export, name, str(dvd).encode())
                request = {'kind': kind, 'sha256': digest, 'profile': '', 'source': name, 'remote': False}
                MEDIA.prepare(request, self.http, lambda percent: None, share)
        self.assert_signed(next((self.http / 'media/rhel9').glob('*/images/pxeboot/vmlinuz')))
        cached = list((self.http / 'media/windows-cache').glob('*/install.wim'))
        self.assertEqual([image.read_bytes() for image in cached], [APPROVED_IMAGE])
        self.assertEqual(inbox.stat().st_mode & 0o777, 0o755)

    def test_share_is_not_taken_for_a_local_disk_through_its_own_links(self):
        share = self.share()
        (share / 'file.iso').symlink_to(self.kernel)
        (share / 'folder').symlink_to(directory(self.root, 'elsewhere'))
        for path in (share / 'file.iso', share / 'folder', share / 'folder/rhel.iso'):
            with self.subTest(path=path.name):
                self.assertFalse(MEDIA.local_disk.on_local_disk(path))
        self.assertTrue(MEDIA.local_disk.on_local_disk(self.root))

    def test_proxmox_iso_kept_on_a_network_share_is_prepared_from_the_checked_bytes(self):
        share = self.share()
        with (patch.dict(os.environ, {'PXE_FAKE_KERNEL': ''}), self.separate_filesystems(share),
              self.swapped_after_each_check(share, HOSTILE)):
            self.assertIn('prêt dans le menu PXE', self.prepare_proxmox(UPSTREAM, share))
        published = self.http / 'netboot/proxmox/9.2-1/arm64'
        self.assert_signed(published / 'linux')
        retained = share / 'pxe-netboot-iso/proxmox/9.2-1/arm64/source.iso'
        self.assertEqual(retained.read_bytes(), b'iso')
        self.assertEqual((published / '.pxe-retained-iso-v1').read_text(), kept_record(share, b'iso'))
        self.assertEqual(list(retained.parent.iterdir()), [retained])
        self.assertEqual(list(share.glob('.pxe-iso-*')), [])

    def test_media_on_a_local_volume_are_not_copied(self):
        volume = directory(self.root, 'volume')
        approved = str(self.rhel_dvd(UPSTREAM)).encode()
        source, digest = self.inbox_file(volume, 'rhel.iso', approved)
        checked, check = [], MEDIA.windows.fingerprint

        def download(url, target, hosts, progress=None):
            target.write_bytes(approved)
            return target

        with (patch.object(MEDIA.windows, 'fingerprint', lambda path: checked.append(path) or check(path)),
              patch.object(MEDIA, 'download', download),
              patch.object(MEDIA, 'redhat_download_url', return_value='https://cdn.redhat.com/dvd.iso')):
            self.import_from(volume, 'rhel9', digest, 'rhel.iso')
            self.assertIn(source, checked)
            shutil.rmtree(self.http / 'media/rhel9')
            checked.clear()
            self.import_from(volume, 'rhel9', digest, redhat_token='fixture.token')
            self.assertTrue(any(path.is_relative_to(volume) for path in checked))

    def test_medium_too_large_to_be_copied_from_a_network_share_is_refused(self):
        share = self.share()
        _, digest = self.inbox_file(share, 'rhel.iso', str(self.rhel_dvd(UPSTREAM)).encode())
        with patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=1)):
            with self.assertRaisesRegex(MEDIA.MediaError, 'disque local.*Gio'):
                self.import_from(share, 'rhel9', digest, 'rhel.iso')
        self.assertFalse((self.http / 'media/rhel9' / digest).exists())
        self.assert_nothing_left_behind(share)

    def changed_after_its_check(self, source, change):
        """The share's owner acts as soon as the worker has looked at the approved file."""
        approved, done = source.stat(), []

        def then_change(look):
            def looking(*args, **kwargs):
                info = look(*args, **kwargs)
                if not done and os.path.samestat(info, approved):
                    done.append(True)
                    change()
                return info
            return looking

        return patch.multiple(os, stat=then_change(os.stat), lstat=then_change(os.lstat),
                              fstat=then_change(os.fstat))

    def changed_after_its_digest(self, source, change):
        """The share's owner acts as soon as the worker has computed a first digest."""
        check, done = MEDIA.windows.fingerprint, []

        def fingerprint(path):
            digest = check(path)
            if not done:
                done.append(True)
                change()
            return digest

        return patch.object(MEDIA.windows, 'fingerprint', fingerprint)

    def hostile_names(self):
        """What the owner of a share can put under a name, without any access to the server."""
        server_file = self.root / 'server-file'
        with server_file.open('wb') as stream:
            stream.truncate(64 * 1024**2)
        return (('a link to /dev/zero', lambda name: name.symlink_to('/dev/zero')),
                ('a link to a larger file of the server', lambda name: name.symlink_to(server_file)),
                ('a FIFO', os.mkfifo))

    def test_medium_is_read_from_the_checked_file_whatever_its_name_becomes(self):
        share = self.share()
        media = (
            # A DVD is copied off the share, then extracted; a WIM is published as it is.
            ('rhel9', 'rhel.iso', str(self.rhel_dvd(UPSTREAM)).encode(),
             'media/rhel9/{}/images/pxeboot/vmlinuz', SIGNED),
            ('windows-wim', 'install.wim', APPROVED_IMAGE, 'media/windows-cache/{}/install.wim', APPROVED_IMAGE),
        )
        moments = (self.changed_after_its_check, self.changed_after_its_digest)
        for kind, name, content, published, expected in media:
            for label, plant in self.hostile_names():
                for moment in moments:
                    with self.subTest(kind=kind, name_becomes=label, moment=moment.__name__):
                        source = share / 'inbox' / name
                        source.unlink(missing_ok=True)
                        source, digest = self.inbox_file(share, name, content)
                        shutil.rmtree(self.http / 'media', ignore_errors=True)
                        planted = share / 'planted'
                        planted.unlink(missing_ok=True)
                        plant(planted)
                        with bounded_worker(), moment(source, lambda: os.replace(planted, source)):
                            self.import_from(share, kind, digest, name)
                        self.assertFalse(planted.exists(follow_symlinks=False), 'the name was not traded')
                        self.assertEqual((self.http / published.format(digest)).read_bytes(), expected)
                        self.assert_nothing_left_behind(share)

    def test_medium_that_is_already_a_link_or_a_fifo_is_refused_without_waiting(self):
        share = self.share()
        for label, plant in self.hostile_names():
            with self.subTest(label):
                source = directory(share, 'inbox') / 'rhel.iso'
                source.unlink(missing_ok=True)
                plant(source)
                with bounded_worker(), self.assertRaisesRegex(MEDIA.MediaError, 'fichier ordinaire protégé'):
                    self.import_from(share, 'rhel9', 'a' * 64, 'rhel.iso')

    def test_medium_that_grows_after_its_check_is_not_copied_past_its_checked_size(self):
        share = self.share()
        for kind, name in (('rhel9', 'rhel.iso'), ('windows-wim', 'install.wim')):
            with self.subTest(kind=kind):
                source, digest = self.inbox_file(share, name, APPROVED_IMAGE)
                grow = lambda: os.truncate(source, 4 * 1024**2)
                with bounded_worker(), self.changed_after_its_check(source, grow), \
                        self.assertRaisesRegex(MEDIA.MediaError, 'dépasse la limite'):
                    self.import_from(share, kind, digest, name)
                self.assert_nothing_left_behind(share)

    def test_medium_is_not_read_through_an_inbox_that_the_share_turned_into_a_link(self):
        share = self.share()
        server = directory(self.root, 'server')
        _, digest = self.inbox_file(server, 'install.wim', APPROVED_IMAGE)
        protect = MEDIA.make_private

        def then_turned_into_a_link(inbox):
            protect(inbox)
            inbox.rmdir()
            inbox.symlink_to(server / 'inbox')

        with patch.object(MEDIA, 'make_private', then_turned_into_a_link), self.assertRaises(OSError):
            self.import_from(share, 'windows-wim', digest, 'install.wim')
        self.assertEqual(list((self.http / 'media').glob('windows-cache/*')), [])


class MountTable(unittest.TestCase):
    def test_order_of_the_table_does_not_make_a_share_local(self):
        def mounted(*mounts):
            table = {'filesystems': [{'target': target, 'fstype': kind} for target, kind in mounts]}
            answer = SimpleNamespace(returncode=0, stdout=json.dumps(table))
            return patch.object(subprocess, 'run', return_value=answer)

        # A share mounted from the initramfs, or moved under a later disk, precedes the root.
        with mounted(('/proc', 'proc'), ('/mnt/nas', 'nfs4'), ('/', 'ext4')):
            self.assertFalse(MEDIA.local_disk.on_local_disk('/mnt/nas/inbox/rhel.iso'))
            self.assertFalse(MEDIA.local_disk.on_local_disk('/proc/self'))
            self.assertTrue(MEDIA.local_disk.on_local_disk('/srv/iso'))
        # A later, shallower mount hides the deeper ones.
        with mounted(('/', 'ext4'), ('/mnt/nas/disk', 'xfs'), ('/mnt/nas', 'nfs4')):
            self.assertFalse(MEDIA.local_disk.on_local_disk('/mnt/nas/disk/rhel.iso'))

    @unittest.skipUnless(shutil.which('findmnt'), 'the mount table is read with findmnt, on Linux')
    def test_mount_table_of_this_system_is_understood(self):
        self.assertTrue(MEDIA.local_disk.on_local_disk('/dev/shm'))
        self.assertFalse(MEDIA.local_disk.on_local_disk('/proc/self'))


if __name__ == '__main__':
    unittest.main()
