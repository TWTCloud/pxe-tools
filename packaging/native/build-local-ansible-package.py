#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the optional native Ansible package for local testing or release."""
import argparse
import importlib.util
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
_inventory_spec = importlib.util.spec_from_file_location('pxe_source_inventory', ROOT/'packaging/native/source_inventory.py')
if _inventory_spec is None or _inventory_spec.loader is None:
    raise RuntimeError('Package source inventory unavailable')
source_inventory = importlib.util.module_from_spec(_inventory_spec)
_inventory_spec.loader.exec_module(source_inventory)
CONTROL = '''Package: {package_name}
Version: {version}
Architecture: all
Maintainer: {maintainer}
Depends: {base_package} (>= {minimum_base}), {base_package} (<< {maximum_base}), ansible-core, openssh-client, passwd, systemd
Section: admin
Priority: optional
Description: optional Ansible integration for PXE Tools
 Uses the distribution Ansible Core package through the existing worker.
 Does not enable, start or restart a service; instance data is preserved.
'''
PREINST = '''#!/bin/sh
set -eu
if [ "$1" = install ] || [ "$1" = upgrade ]; then
    python3 - check-removal <<'PXE_UPGRADE_LIFECYCLE'
@@PXE_UPGRADE_LIFECYCLE@@
PXE_UPGRADE_LIFECYCLE
fi
if getent passwd pxe-tools-ansible >/dev/null; then
    uid=$(id -u pxe-tools-ansible); gid=$(id -g pxe-tools-ansible)
    dedicated=$(getent group pxe-tools-ansible | cut -d: -f3)
    [ "$uid" != 0 ] && [ "$gid" != 0 ] && [ -n "$dedicated" ] && [ "$gid" = "$dedicated" ] && [ "$(id -G pxe-tools-ansible)" = "$gid" ] || {
        echo 'Existing Ansible account has unexpected groups; it was preserved.' >&2; exit 1; }
fi
if [ "$1" = install ] && { [ -e /usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf ] || [ -L /usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf ]; }; then
    echo 'Existing worker configuration preserved; installation refused.' >&2; exit 1
fi
if [ "$1" = upgrade ] && [ -d /run/systemd/system ] && systemctl is-active --quiet pxe-tools-worker.service; then
    echo 'Stop the PXE Tools worker before upgrading the optional module.' >&2; exit 1
fi
'''
POSTINST = '''#!/bin/sh
set -eu
if [ "$1" = configure ]; then
    python3 /usr/lib/pxe-tools-ansible/ownership-provenance.py configure-ansible
    if [ -d /run/systemd/system ]; then systemctl daemon-reload; fi
fi
'''

PRERM = '''#!/bin/sh
set -eu
if [ "$1" = remove ] && [ -d /run/systemd/system ] && systemctl is-active --quiet pxe-tools-worker.service; then
    echo 'PXE Tools: the worker is still running, so the Ansible module was not removed.' >&2
    echo 'Let the current tasks finish, then run: sudo systemctl stop pxe-tools-worker.service' >&2
    exit 1
fi
'''
POSTRM = '''#!/bin/sh
set -eu
if [ -d /run/systemd/system ]; then systemctl daemon-reload || true; fi
if [ "$1" = purge ]; then echo 'Ansible workspace, home and account were kept.' >&2; fi
'''


def build(destination: Path, version: str = '0.0.1~local1', *, package_name: str = 'pxe-tools-ansible-local-test') -> None:
    if package_name not in ('pxe-tools-ansible-local-test', 'pxe-tools-ansible'):
        raise ValueError('Unsupported package name')
    production = package_name == 'pxe-tools-ansible'
    base_package = 'pxe-tools' if production else 'pxe-tools-local-test'
    minimum_base, maximum_base = ('0.1.0~beta1', '0.2~') if production else ('0.0.1~local2', '0.1~')
    maintainer = 'PXE Tools <security@pxetools.com>' if production else 'PXE Tools local test <maintainers@example.invalid>'
    if not destination.is_absolute() or not destination.parent.is_dir():
        raise ValueError('Use a new absolute path in an existing directory')
    if destination.exists() or destination.is_symlink():
        raise FileExistsError('Refusing to overwrite an existing package')
    if not re.fullmatch(r'[0-9][A-Za-z0-9.+~\-]{0,40}', version):
        raise ValueError('Invalid package version')
    tracked = source_inventory.tracked_files(ROOT)
    dropin=source_inventory.checked_file(ROOT, ROOT/'packaging/native/ansible-worker.conf', tracked)
    ownership=source_inventory.checked_file(ROOT, ROOT/'packaging/native/ownership-provenance.py', tracked)
    lifecycle=source_inventory.checked_file(ROOT, ROOT/'packaging/native/upgrade-lifecycle.py', tracked).read_text()
    with tempfile.TemporaryDirectory(prefix='pxe-native-ansible-package-') as temporary:
        root=Path(temporary)/'root'; control=root/'DEBIAN'; control.mkdir(parents=True)
        (control/'control').write_text(CONTROL.format(version=version, package_name=package_name, maintainer=maintainer, base_package=base_package, minimum_base=minimum_base, maximum_base=maximum_base))
        for name,text in [('preinst',PREINST),('postinst',POSTINST),('prerm',PRERM),('postrm',POSTRM)]:
            path=control/name; path.write_text(text.replace('@@PXE_UPGRADE_LIFECYCLE@@', lifecycle)); path.chmod(0o755)
        helper=root/'usr/lib/pxe-tools-ansible/ownership-provenance.py'
        helper.parent.mkdir(parents=True); shutil.copyfile(ownership,helper)
        target=root/'usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf'
        target.parent.mkdir(parents=True); shutil.copyfile(dropin,target)
        doc = root / 'usr/share/doc' / package_name
        doc.mkdir(parents=True)
        (doc / 'copyright').write_text('Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n'
                                       'Upstream-Name: PXE Tools\n'
                                       'Source: https://github.com/TWTCloud/pxe-tools\n\n'
                                       'Files: *\nCopyright: 2026 TWT Cloud\nLicense: AGPL-3.0-only\n'
                                       f' See LICENSE and LICENSE_ADDITIONAL_TERMS in /usr/share/doc/{base_package}.\n')
        # Staging may inherit the caller's umask; never alter the checkout.
        for path in (root, *root.rglob('*')):
            if path.is_symlink() or not (path.is_dir() or path.is_file()):
                raise ValueError('Unsupported staged package item')
            mode = stat.S_IMODE(path.stat().st_mode)
            path.chmod(0o755 if path.is_dir() or mode & 0o111 else 0o644)
        archive=Path(temporary)/'package.deb'
        subprocess.run(['dpkg-deb','--build','--root-owner-group',str(root),str(archive)],check=True,stdout=subprocess.DEVNULL)
        with destination.open('xb') as output, archive.open('rb') as source: shutil.copyfileobj(source,output)


if __name__ == '__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination',type=Path)
    parser.add_argument('--version',default='0.0.1~local1')
    parser.add_argument('--release', action='store_true', help='build the pxe-tools-ansible release package')
    args=parser.parse_args(); build(args.destination,args.version,package_name='pxe-tools-ansible' if args.release else 'pxe-tools-ansible-local-test')
    print('Optional package built:',args.destination)
