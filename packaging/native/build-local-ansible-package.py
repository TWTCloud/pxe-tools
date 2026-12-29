#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the optional native Ansible package for local testing or release."""
import argparse
import importlib.util
import hashlib
import json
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
DROP_IN = '/usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf'
APPLICATIONS = 'modules/applications'
APPLICATIONS_PAYLOAD = 'usr/share/pxe-tools/applications'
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


def stage_applications(root: Path, tracked: set[str]) -> None:
    manifest = f'{APPLICATIONS}/files.sha256'
    expected = {name for name in tracked if name.startswith(f'{APPLICATIONS}/') and name != manifest}
    for line in source_inventory.checked_file(ROOT, ROOT / manifest, tracked).read_text().splitlines():
        digest, name = line.split('  ', 1)
        source = f'{APPLICATIONS}/{name}'
        if source not in expected:
            raise ValueError(f'Unexpected application package input: {name}')
        expected.remove(source)
        contents = source_inventory.checked_file(ROOT, ROOT / source, tracked).read_bytes()
        if hashlib.sha256(contents).hexdigest() != digest:
            raise ValueError(f'Application package input changed: {name}')
        target = root / APPLICATIONS_PAYLOAD / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(contents)
    if expected or not (root / APPLICATIONS_PAYLOAD / 'applications.yml').is_file():
        raise ValueError('Application package inputs differ from the tracked file list')


def build(destination: Path, version: str = '0.0.1~local1', *, package_name: str = 'pxe-tools-ansible-local-test') -> None:
    if package_name not in ('pxe-tools-ansible-local-test', 'pxe-tools-ansible', 'twt-deploy-ansible'):
        raise ValueError('Unsupported package name')
    exchange = package_name == 'twt-deploy-ansible'
    production = package_name != 'pxe-tools-ansible-local-test'
    base_package = 'twt-deploy' if exchange else 'pxe-tools' if production else 'pxe-tools-local-test'
    minimum_base, maximum_base = ('0.1.0~beta1', '0.2~') if production else ('0.0.1~local2', '0.1~')
    if exchange:
        minimum_base = version
    maintainer = 'PXE Tools <security@pxetools.com>' if production else 'PXE Tools local test <maintainers@example.invalid>'
    if not destination.is_absolute() or not destination.parent.is_dir():
        raise ValueError('Use a new absolute path in an existing directory')
    if destination.exists() or destination.is_symlink():
        raise FileExistsError('Refusing to overwrite an existing package')
    if not re.fullmatch(r'[0-9][A-Za-z0-9.+~\-]{0,40}', version):
        raise ValueError('Invalid package version')
    if exchange:
        cutoff = (ROOT/'packaging/ci/apt-exchange-version.txt').read_text().strip()
        subprocess.run(['dpkg', '--compare-versions', version, 'ge', cutoff], check=True)
        subprocess.run(['dpkg', '--compare-versions', version, 'lt', maximum_base], check=True)
    tracked = source_inventory.tracked_files(ROOT)
    dropin=source_inventory.checked_file(ROOT, ROOT/'packaging/native/ansible-worker.conf', tracked)
    ownership=source_inventory.checked_file(ROOT, ROOT/'packaging/native/ownership-provenance.py', tracked)
    lifecycle=source_inventory.checked_file(ROOT, ROOT/'packaging/native/upgrade-lifecycle.py', tracked).read_text()
    with tempfile.TemporaryDirectory(prefix='pxe-native-ansible-package-') as temporary:
        root=Path(temporary)/'root'; control=root/'DEBIAN'; control.mkdir(parents=True)
        (control/'control').write_text(CONTROL.format(version=version, package_name=package_name, maintainer=maintainer, base_package=base_package, minimum_base=minimum_base, maximum_base=maximum_base))
        if package_name != 'pxe-tools-ansible':
            stage_applications(root, tracked)
            with (control/'control').open('a') as fields:
                fields.write('Conflicts: pxe-tools-applications\n')
        preinst = PREINST
        if exchange:
            with (control/'control').open('a') as fields:
                fields.write(f'Pre-Depends: python3 (>= 3.11)\n'
                             f'Breaks: pxe-tools-ansible (<< {cutoff})\n'
                             f'Replaces: pxe-tools-ansible (<< {cutoff})\n')
            preinst = '#!/bin/sh\nset -eu\n' + PREINST[PREINST.index('if getent'):PREINST.index('if [ "$1" = install ] && {')] + '''
if [ "$1" = install ] || [ "$1" = upgrade ]; then
    identical=
    if [ ! -L '@@DROP_IN@@' ] && printf '%s  %s\\n' '@@DROP_IN_HASH@@' '@@DROP_IN@@' | sha256sum --check --status; then
        identical=yes
    fi
    python3 - check-package twt-deploy-ansible pxe-tools-ansible '@@EXCHANGE_VERSION@@' "$identical" <<'PXE_UPGRADE_LIFECYCLE'
PACKAGE_PAYLOAD = @@PAYLOAD@@
@@PXE_UPGRADE_LIFECYCLE@@
PXE_UPGRADE_LIFECYCLE
fi
''' + PREINST[PREINST.index('if [ "$1" = upgrade ]'):].replace('[ "$1" = upgrade ]', '[ "$1" = upgrade ] && [ -z "${identical:-}" ]', 1)
        helper=root/'usr/lib/pxe-tools-ansible/ownership-provenance.py'
        helper.parent.mkdir(parents=True); shutil.copyfile(ownership,helper)
        target=root/DROP_IN.lstrip('/')
        target.parent.mkdir(parents=True); shutil.copyfile(dropin,target)
        doc = root / 'usr/share/doc' / package_name
        doc.mkdir(parents=True)
        (doc / 'copyright').write_text('Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n'
                                       'Upstream-Name: PXE Tools\n'
                                       'Source: https://github.com/TWTCloud/twt-deploy\n\n'
                                       'Files: *\nCopyright: 2026 TWT Cloud\nLicense: AGPL-3.0-only\n'
                                       f' See LICENSE and LICENSE_ADDITIONAL_TERMS in /usr/share/doc/{base_package}.\n')
        paths = [('/' + path.relative_to(root).as_posix(),
                  None if path.is_dir() else hashlib.sha256(path.read_bytes()).hexdigest())
                 for path in sorted(root.rglob('*')) if not path.is_relative_to(control)]
        for name, script in [('preinst', preinst), ('postinst', POSTINST), ('prerm', PRERM), ('postrm', POSTRM)]:
            script = (script.replace('@@PXE_UPGRADE_LIFECYCLE@@', lifecycle)
                      .replace('@@EXCHANGE_VERSION@@', version).replace('@@PAYLOAD@@', repr(json.dumps(paths)))
                      .replace('@@DROP_IN@@', DROP_IN).replace('@@DROP_IN_HASH@@', hashlib.sha256(dropin.read_bytes()).hexdigest()))
            path = control/name
            path.write_text(script)
            path.chmod(0o755)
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
    names = parser.add_mutually_exclusive_group()
    names.add_argument('--release', action='store_const', dest='package', const='twt-deploy-ansible',
                       help='build the twt-deploy-ansible release package')
    names.add_argument('--legacy-fixture', action='store_const', dest='package', const='pxe-tools-ansible',
                       help='build the module for a legacy core test fixture')
    parser.set_defaults(package='pxe-tools-ansible-local-test')
    args = parser.parse_args()
    build(args.destination, args.version, package_name=args.package)
    print('Optional package built:',args.destination)
