#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the experimental RPM of Enterprise Linux 10 and Fedora without publishing it.

The payload is the guided Debian one: only the metadata, the scriptlets and the
APT pieces differ. Run on Enterprise Linux 10: Fedora 44 and 45 have a newer
glibc and install the same file.
"""
import argparse
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location('pxe_native_package', ROOT/'packaging/native/build-local-package.py')
if _spec is None or _spec.loader is None:
    raise RuntimeError('Native package staging unavailable')
native = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(native)

ARCHITECTURES = {'amd64': 'x86_64', 'arm64': 'aarch64'}
# On Enterprise Linux, several of these come from EPEL, which the administrator
# enables first. Fedora has them all: its wget is wget2, and gnupg2 brings gpgv.
# apt, dpkg and debian-keyring verify and unpack the signed Debian boot files.
# The downloaded Proxmox assistant still links to libcrypt.so.1, which libxcrypt-compat carries.
REQUIRES = (
    'python3 >= 3.11', '7zip', 'apt', 'ca-certificates', 'cpio', 'curl', 'debian-keyring', 'diffutils', 'findutils',
    'dnsmasq', 'dpkg', 'gettext-envsubst', 'git-core', 'gnupg2', 'grub2-efi-aa64-modules',
    'grub2-efi-x64-modules', 'grub2-tools', 'iproute', 'ipxe-bootimgs-x86',
    'libxcrypt-compat', 'mokutil', 'openssh-clients',
    'openssl', 'python3-jinja2', 'python3-pynacl', 'sbsigntools', 'sqlite', 'sshpass', 'syslinux-tftpboot',
    'systemd', 'tzdata', 'util-linux', 'wget', 'xorriso', 'xz',
)
APT_ONLY = (
    'usr/lib/pxe-tools/native/apt-console-update.py',
    'usr/lib/pxe-tools/native/uninstall-apt.py',
    'usr/lib/systemd/system/pxe-tools-apt-update.service',
)
ADDED = (
    ('pxe-tools.sysusers', 'usr/lib/sysusers.d/pxe-tools.conf'),
    ('pxe-tools.firewalld.xml', 'usr/lib/firewalld/services/pxe-tools.xml'),
    ('pxe-tools.cil', 'usr/share/selinux/packages/targeted/pxe-tools.cil'),
)


def rpm_packer(version: str, architecture: str):
    """Turn the staged Debian tree into an RPM."""
    def pack(root: Path, temporary: Path) -> Path:
        tracked = native.source_inventory.tracked_files(ROOT)
        checked = lambda name: native.source_inventory.checked_file(ROOT, ROOT/name, tracked)
        shutil.rmtree(root/'DEBIAN')
        for name in APT_ONLY:
            (root/name).unlink()
        environment = root/'usr/lib/pxe-tools/native/default.env'
        environment.write_text(native.replace_exact(
            environment.read_text(), 'PXE_APT_CONSOLE_UPDATES=1\nPXE_APT_PACKAGE_VERSION=',
            'PXE_PACKAGE_MANAGER=dnf\nPXE_PACKAGE_VERSION='))
        for source, target in ADDED:
            destination = root/target
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(checked('packaging/rpm/' + source), destination)
            destination.chmod(0o644)
        lifecycle = checked('packaging/native/upgrade-lifecycle.py').read_text()
        units = sorted((root/'usr/lib/systemd/system').iterdir())
        text = checked('packaging/rpm/pxe-tools.spec.in').read_text()
        for token, value in (
            ('@@VERSION@@', version),
            ('@@ARCH@@', ARCHITECTURES[architecture]),
            ('@@REQUIRES@@', ', '.join(REQUIRES)),
            ('@@PAYLOAD@@', str(root)),
            ('@@UNITS@@', '\n'.join('/' + unit.relative_to(root).as_posix() for unit in units)),
            # rpm expands macros inside scriptlets too.
            ('@@LIFECYCLE@@', lifecycle.replace('%', '%%')),
        ):
            text = native.replace_exact(text, token, value)
        spec = temporary/'pxe-tools.spec'
        spec.write_text(text)
        subprocess.run(['rpmbuild', '-bb', '--define', f'_topdir {temporary/"rpmbuild"}', str(spec)],
                       check=True, stdout=subprocess.DEVNULL)
        built, = (temporary/'rpmbuild/RPMS').glob('*/*.rpm')
        return built
    return pack


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--version', default='0.0.1~local2')
    parser.add_argument('--architecture', choices=ARCHITECTURES, required=True)
    parser.add_argument('--rust-binary', type=Path, required=True)
    parser.add_argument('--rust-notices', type=Path)
    parser.add_argument('--windows-helper', type=Path, help='compiled Windows x64 WinPE helper')
    args = parser.parse_args()
    if '-' in args.version:
        parser.error('an RPM version cannot contain "-"')
    os.umask(0o022)
    native.build(args.destination, args.version, package_name='twt-deploy', architecture=args.architecture,
                 rust_binary=args.rust_binary, rust_guided=True, rust_notices=args.rust_notices,
                 windows_helper=args.windows_helper, pack=rpm_packer(args.version, args.architecture))
    print('Experimental RPM built:', args.destination)


if __name__ == '__main__':
    main()
