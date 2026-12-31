#!/usr/bin/env python3
"""Build the native PXE Tools package without publishing it.

The local-test package is for isolated fixtures. A fresh installation starts
administration but keeps PXE inactive until the network is confirmed; removal
and purge preserve instance data.
"""
import argparse
import hashlib
import importlib.util
import json
import os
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
_runtime_spec = importlib.util.spec_from_file_location('pxe_rust_runtime', ROOT/'server/packaging/stage-runtime.py')
if _runtime_spec is None or _runtime_spec.loader is None:
    raise RuntimeError('Rust runtime staging unavailable')
rust_runtime = importlib.util.module_from_spec(_runtime_spec)
_runtime_spec.loader.exec_module(rust_runtime)
GRUB_DEPENDENCIES = {
    'amd64': 'grub-efi-amd64-bin, grub-efi-amd64-signed',
    'arm64': 'grub-efi-arm64-bin',
}
PHP_DEPENDENCIES = (
    'php-cli | php8.4-cli | php8.3-cli | php8.2-cli, '
    'php-curl | php8.4-curl | php8.3-curl | php8.2-curl, '
    'php-fpm | php8.4-fpm | php8.3-fpm | php8.2-fpm, '
    'php-sqlite3 | php8.4-sqlite3 | php8.3-sqlite3 | php8.2-sqlite3, '
)
CONTROL = '''Package: {package_name}
Version: {version}
Architecture: {architecture}
Maintainer: {maintainer}
Pre-Depends: python3 (>= 3.11)
Depends: {keyring_dependency}adduser, ca-certificates, cpio, curl, debian-archive-keyring, {guided_dependencies}dnsmasq-base, gettext-base, git, gpgv, {grub_dependencies}, iproute2, ipxe, mokutil, {nginx_dependency}openssh-client, openssl, {php_dependencies}pxelinux, python3-jinja2, python3-nacl, sbsigntool, {shim_dependency}sqlite3, sshpass, syslinux-common, syslinux-efi, systemd, tzdata, util-linux, wget, xorriso, xz-utils, 7zip | p7zip-full
Suggests: nfs-kernel-server
Section: admin
Priority: optional
Description: {description}
 {details}
 {startup}
'''
PREINST = '''#!/bin/sh
set -eu
if [ "$1" = install ] || [ "$1" = upgrade ]; then
    python3 - check-removal <<'PXE_UPGRADE_LIFECYCLE'
@@PXE_UPGRADE_LIFECYCLE@@
PXE_UPGRADE_LIFECYCLE
fi
if [ "$1" = install ]; then
    if [ -e /usr/lib/pxe-tools ] || [ -L /usr/lib/pxe-tools ] || \
       [ -e /opt/pxe-tools ] || [ -L /opt/pxe-tools ]; then
        # Scan both roots before removing any narrowly recognised caches.
        python3 - /usr/lib/pxe-tools /opt/pxe-tools <<'PXE_CACHE_CLEANUP'
@@PXE_CACHE_CLEANUP@@
PXE_CACHE_CLEANUP
    fi
fi
if [ "$1" = upgrade ] && [ -d /run/systemd/system ]; then
    python3 - prepare '@@PXE_PACKAGE_VERSION@@' <<'PXE_UPGRADE_LIFECYCLE'
@@PXE_UPGRADE_LIFECYCLE@@
PXE_UPGRADE_LIFECYCLE
fi
'''
MONITOR_MAINTENANCE = '''legacy_monitor=pxe-tools-rust-monitor.service
monitor=pxe-tools-monitor.service

disable_monitor() {
    if systemctl --root="${DPKG_ROOT:-/}" --quiet disable "$1" 2>/dev/null; then
        return 0
    fi
    # systemd 255 returns 1 for an empty list, including in an offline root.
    if { files=$(systemctl --root="${DPKG_ROOT:-/}" --no-legend --no-pager list-unit-files 2>&1) ||
         { [ "$?" -eq 1 ] && [ -z "$files" ]; }; } &&
       ! printf '%s\\n' "$files" | grep -q "^$1[[:space:]]"; then
        return 0
    fi
    echo "TWT Deploy : impossible de désactiver $1. Vérifiez ce service, puis relancez l’opération." >&2
    return 1
}

prune_activation_links() {
    # systemctl disable can leave dangling links for missing or masked units.
    python3 - "${DPKG_ROOT:-/}" "$@" <<'PXE_ACTIVATION_LINKS'
from contextlib import ExitStack
import os
from pathlib import Path
import posixpath
import stat
import sys

root = Path(sys.argv[1])
units = sys.argv[2:]
flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW


def trusted_directory(parent, name, opened):
    directory = os.open(name, flags, dir_fd=parent)
    opened.callback(os.close, directory)
    info = os.fstat(directory)
    if info.st_uid != 0 or info.st_mode & 0o022:
        raise OSError('untrusted activation directory: ' + name)
    return directory


for scope in ('etc', 'run'):
    prefix = f'/{scope}/systemd/system'
    try:
        with ExitStack() as opened:
            parent = trusted_directory(None, root, opened)
            for part in (scope, 'systemd', 'system'):
                parent = trusted_directory(parent, part, opened)
            for name in sorted(os.listdir(parent)):
                if not name.endswith(('.wants', '.requires', '.upholds')):
                    continue
                try:
                    with ExitStack() as dependency:
                        directory = trusted_directory(parent, name, dependency)
                        for unit in units:
                            try:
                                info = os.stat(unit, dir_fd=directory, follow_symlinks=False)
                                if not stat.S_ISLNK(info.st_mode) or info.st_uid != 0:
                                    continue
                                target = os.readlink(unit, dir_fd=directory)
                                destination = posixpath.normpath(posixpath.join(prefix, name, target))
                                if destination in (f'/usr/lib/systemd/system/{unit}', f'/lib/systemd/system/{unit}'):
                                    if not os.path.lexists(root / destination.lstrip('/')):
                                        try:
                                            os.unlink(unit, dir_fd=directory)
                                        except FileNotFoundError:
                                            pass
                                        except OSError as error:
                                            sys.exit(f'TWT Deploy : impossible de retirer le lien '
                                                     f'{prefix}/{name}/{unit} : {error}')
                            except FileNotFoundError:
                                pass
                except OSError as error:
                    print(f'PXE Tools: cannot check activation directory {prefix}/{name}: {error}', file=sys.stderr)
    except FileNotFoundError:
        pass
    except OSError as error:
        print(f'PXE Tools: cannot check activation directory {prefix}: {error}', file=sys.stderr)
PXE_ACTIVATION_LINKS
}

prune_runtime() {
    directory="/run/$1"
    shift
    if [ -d "$directory" ] && [ ! -L "$directory" ]; then
        for file in "$@"; do rm -f -- "$directory/$file"; done
        rmdir -- "$directory" 2>/dev/null || true
    fi
}
'''
PRERM = '''#!/bin/sh
set -eu
''' + MONITOR_MAINTENANCE + '''
if [ "$1" = remove ] && [ -d /run/systemd/system ]; then
    systemctl stop pxe-tools.target pxe-tools-admin.target
    for unit in pxe-tools-apt-update.service pxe-tools-worker.service pxe-tools-dnsmasq-tail.service pxe-tools-nginx.service pxe-tools-pxe-http.service "$monitor" "$legacy_monitor" pxe-tools-php.service pxe-tools-dnsmasq.service pxe-tools-init.service; do
        if systemctl is-active --quiet "$unit"; then systemctl stop "$unit"; fi
    done
    # Stop an activating share too, while ExecStopPost can still run the cleanup.
    systemctl stop pxe-tools-nfs.service
fi
if [ "$1" = remove ] && [ "${DPKG_ROOT:-/}" = / ]; then
    python3 -I /usr/lib/pxe-tools/app/remote_hosts.py purge
fi
'''
POSTINST = '''#!/bin/sh
set -eu
''' + MONITOR_MAINTENANCE + '''
if [ "$1" = configure ]; then
    # An interrupted removal must be resolved before nginx or services change.
    python3 /usr/lib/pxe-tools/native/upgrade-lifecycle.py begin-configure
    trap 'status=$?; if [ "$status" -ne 0 ] && [ -f /var/lib/pxe-tools-native/upgrade/state.json ]; then
        echo "Certains services peuvent être arrêtés. Après correction, exécutez sudo dpkg --configure -a, puis sudo apt-get --fix-broken install." >&2
        echo "Some services may be stopped. After correcting the error, run sudo dpkg --configure -a, then sudo apt-get --fix-broken install." >&2
    fi' 0
    systemd-sysusers ${DPKG_ROOT:+--root="$DPKG_ROOT"} --inline \\
        'u pxe-tools-remote - "PXE Tools remote SSH" /nonexistent /usr/sbin/nologin'
fi
if [ "$1" = configure ] && [ -n "${2:-}" ]; then
    if [ -d /run/systemd/system ]; then
        if systemctl is-active --quiet "$legacy_monitor"; then systemctl stop "$legacy_monitor"; fi
        if systemctl is-failed --quiet "$legacy_monitor"; then systemctl reset-failed "$legacy_monitor"; fi
    fi
    disable_monitor "$legacy_monitor"
    prune_activation_links "$legacy_monitor"
    if [ "${DPKG_ROOT:-/}" = / ]; then
        prune_runtime "${legacy_monitor%.service}" http.sock
        prune_runtime pxe-tools-rust-guided cert.pem key.pem setup-code
    fi
fi
if [ "$1" = configure ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload
    # firewalld ignores a new service until it reloads.
    if firewall-cmd --quiet --state 2>/dev/null && ! firewall-cmd --get-services | grep -qw pxe-tools-nfs; then
        firewall-cmd --quiet --reload
    fi
    recovered=$(python3 /usr/lib/pxe-tools/native/ownership-provenance.py recover-initialization)
    [ "$recovered" = recovered ] || [ "$recovered" = unchanged ] || { echo 'Invalid initialization recovery result.' >&2; exit 1; }
    if [ "$recovered" = unchanged ]; then
        python3 /usr/lib/pxe-tools/native/ownership-provenance.py check-base
    fi
    # Dependencies are configured before us and may have started stock nginx.
    # Preserve any preexisting/custom service unless ownership is proven.
    python3 /usr/lib/pxe-tools/native/reconcile-stock.py --configure
    # The incoming code is now installed. The preinst snapshot precedes all
    # init/schema work; failed configure retains its journal for a safe retry.
    python3 /usr/lib/pxe-tools/native/upgrade-lifecycle.py configure
    if grep -qx 'PXE_RUST_DIRECT_HTTP=1' /usr/lib/pxe-tools/native/default.env; then
        # Old watchers could start these compatibility units on Rust installs.
        # Clear cached failures of the removed units while preserving local overrides.
        for unit in pxe-tools-php.service pxe-tools-nginx.service; do
            if systemctl is-failed --quiet "$unit" &&
               [ -z "$(systemctl show --property=FragmentPath --value "$unit")" ] &&
               [ -z "$(systemctl show --property=DropInPaths --value "$unit")" ]; then
                systemctl reset-failed "$unit" || true
            fi
        done
    fi
    # Existing instance data may contain queued jobs or an enabled DHCP setup.
    # Leave its startup under the administrator's control.
    if [ "$recovered" = recovered ]; then
        if systemctl enable pxe-tools-admin.target; then
            systemctl start pxe-tools-admin.target || echo 'PXE Tools: inspect administration service status.' >&2
        else
            echo 'PXE Tools: could not enable administration; inspect systemd status.' >&2
        fi
        python3 /usr/lib/pxe-tools/native/ownership-provenance.py finish-base
    elif [ -z "${2:-}" ] && [ ! -e /var/lib/pxe-tools ] && [ ! -L /var/lib/pxe-tools ] \
       && [ ! -e /etc/pxe-tools ] && [ ! -L /etc/pxe-tools ]; then
        # Only truly new native installations receive the protected TFTP root.
        # Existing paths are never overwritten or silently migrated.
        # Keep creation descriptors pinned across init, even on filesystems
        # without birthtime or trusted xattr support.
        python3 /usr/lib/pxe-tools/native/configure-secure-tftp.py --initialize-instance
    fi
fi
'''
POSTRM = '''#!/bin/sh
set -eu
''' + MONITOR_MAINTENANCE + '''
if [ "$1" = remove ] || [ "$1" = purge ]; then
    if command -v systemctl >/dev/null 2>&1; then
        disable_monitor "$legacy_monitor"
        disable_monitor "$monitor"
        disable_monitor pxe-tools-nfs.service
    fi
    if [ "${DPKG_ROOT:-/}" = / ]; then
        prune_runtime "${legacy_monitor%.service}" http.sock
        prune_runtime "${monitor%.service}" http.sock
        prune_runtime pxe-tools-rust-guided cert.pem key.pem setup-code
        prune_runtime pxe-tools-guided cert.pem key.pem setup-code
    fi
    if command -v python3 >/dev/null 2>&1; then
        prune_activation_links "$legacy_monitor" "$monitor" pxe-tools-nfs.service pxe-tools.target pxe-tools-admin.target
    else
        echo 'PXE Tools: Python is unavailable. Check the PXE activation links in /etc/systemd/system.' >&2
    fi
fi
if [ "${DPKG_ROOT:-/}" = / ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
if { [ "$1" = abort-upgrade ] || [ "$1" = abort-install ]; } && [ -d /run/systemd/system ]; then
    python3 - abort <<'PXE_UPGRADE_LIFECYCLE'
@@PXE_UPGRADE_LIFECYCLE@@
PXE_UPGRADE_LIFECYCLE
fi
if [ "$1" = purge ]; then echo 'PXE Tools: instance data, native runtime and configuration were kept.' >&2; fi
'''


def copy_tree(source: Path, destination: Path, tracked: set[str], *, exclude: tuple[str, ...] = ()) -> None:
    patterns = shutil.ignore_patterns('.DS_Store', '__pycache__', '*.pyc', *exclude)
    for item in [source, *source.rglob('*')]:
        if any(part in patterns('', [part]) for part in item.relative_to(source).parts):
            continue
        if item.is_symlink() or not (item.is_file() or item.is_dir()):
            raise ValueError('Unsupported source item: ' + str(item.relative_to(ROOT)))
        if item.is_file():
            source_inventory.checked_file(ROOT, item, tracked)
    shutil.copytree(source, destination, ignore=patterns)


def replace_exact(text: str, old: str, new: str) -> str:
    if old not in text:
        raise ValueError('Expected runtime configuration fragment not found')
    return text.replace(old, new)


def native_php_routes(config: str) -> str:
    config = replace_exact(config, '/app/public', '/usr/lib/pxe-tools/app/public')
    config = replace_exact(config, '/run/php/php8.4-fpm.sock', '/run/pxe-tools-php/fpm.sock')
    return replace_exact(config, 'include fastcgi_params;', 'include /etc/nginx/fastcgi_params;')


def configure_guided_units(units: Path) -> None:
    for name, php, guided in (
        ('pxe-tools-worker.service', 'pxe-tools-nginx.service', 'pxe-tools-init.service'),
        ('pxe-tools-dnsmasq-tail.service', 'pxe-tools-nginx.service', 'pxe-tools-pxe-http.service'),
        ('pxe-tools.target', 'pxe-tools-php.service pxe-tools-nginx.service ', ''),
        ('pxe-tools-admin.target', 'pxe-tools-nginx.service pxe-tools-worker.service',
         'pxe-tools-pxe-http.service pxe-tools-worker.service'),
    ):
        path = units/name
        path.write_text(replace_exact(path.read_text(), php, guided))


def build(destination: Path, version: str, *, package_name: str = 'pxe-tools-local-test',
          architecture: str = 'amd64',
          maintainer: str = 'PXE Tools local test <maintainers@example.invalid>',
          rust_binary: Path | None = None, rust_guided: bool = False,
          rust_notices: Path | None = None, windows_helper: Path | None = None,
          upgrade_fixture: bool = False, pack=None) -> None:
    """Stage the payload and write it as a Debian package, or hand it to pack(root, temporary)."""
    if package_name not in ('pxe-tools-local-test', 'pxe-tools', 'twt-deploy'):
        raise ValueError('unsupported package name')
    exchange = package_name == 'twt-deploy' and pack is None
    if architecture not in GRUB_DEPENDENCIES:
        raise ValueError('supported package architectures are amd64 and arm64')
    if rust_guided and rust_binary is None:
        raise ValueError('The guided variant requires a Rust binary')
    # A real dpkg upgrade requires the original package name. Reserve a
    # dedicated candidate version and keep this mode out of the release CLI.
    if upgrade_fixture and (package_name != 'pxe-tools' or not rust_guided or version != '0.1.0~rust1'):
        raise ValueError('Use the dedicated Rust upgrade fixture version and package name')
    if rust_binary is not None:
        if package_name in ('pxe-tools', 'twt-deploy') and not rust_guided:
            raise ValueError('The named Rust candidate must serve PXE directly without PHP or Nginx')
        if rust_binary.is_symlink() or not rust_binary.is_file():
            raise ValueError('Use a regular file for the Rust binary')
        with rust_binary.open('rb') as binary:
            header = binary.read(64)
        machine = {'amd64': 62, 'arm64': 183}[architecture]
        if (len(header) != 64 or header[:7] != b'\x7fELF\x02\x01\x01'
                or int.from_bytes(header[18:20], 'little') != machine):
            raise ValueError('The Rust binary must be a Linux ELF for the package architecture')
    if windows_helper is not None:
        if (not rust_guided or windows_helper.is_symlink() or not windows_helper.is_file()
                or not 64 <= windows_helper.stat().st_size <= 512 * 1024):
            raise ValueError('Use the compiled Windows x64 helper with the guided package')
        with windows_helper.open('rb') as helper:
            header = helper.read(64)
            helper.seek(int.from_bytes(header[60:64], 'little'))
            signature = helper.read(6)
        if not header.startswith(b'MZ') or signature != b'PE\0\0\x64\x86':
            raise ValueError('The helper must be a Windows x64 PE executable')
    if not re.fullmatch(r'[^<>\r\n]{1,100} <[A-Za-z0-9._+\-]+@[A-Za-z0-9.\-]+>', maintainer):
        raise ValueError('maintainer must be a single name and email address')
    if not destination.is_absolute() or not destination.parent.is_dir():
        raise ValueError('Use a new absolute path in an existing directory')
    if destination.exists() or destination.is_symlink():
        raise FileExistsError('Refusing to overwrite an existing package')
    if not re.fullmatch(r'[0-9][A-Za-z0-9.+~\-]{0,40}', version):
        raise ValueError('Invalid package version')
    if exchange:
        cutoff = (ROOT/'packaging/ci/apt-exchange-version.txt').read_text().strip()
        subprocess.run(['dpkg', '--compare-versions', version, 'ge', cutoff], check=True)
        subprocess.run(['dpkg', '--compare-versions', version, 'lt', '0.2~'], check=True)
    tracked = source_inventory.tracked_files(ROOT)
    checked = lambda path: source_inventory.checked_file(ROOT, path, tracked)
    with tempfile.TemporaryDirectory(prefix='pxe-native-package-') as temporary:
        root = Path(temporary)/'root'; control = root/'DEBIAN'; control.mkdir(parents=True)
        description, details = (('PXE network installation management',
                                 'Web administration and PXE services for Debian installations.')
                                if package_name in ('pxe-tools', 'twt-deploy') and not upgrade_fixture else
                                ('experimental local test of PXE Tools',
                                 'This package is intended for isolated test environments.'))
        (control/'control').write_text(CONTROL.format(
            version=version, package_name=package_name, architecture=architecture,
            grub_dependencies=GRUB_DEPENDENCIES[architecture],
            keyring_dependency=f'twt-deploy-archive-keyring (>= {version}), ' if package_name == 'twt-deploy' else '',
            guided_dependencies='default-dbus-system-bus | dbus-system-bus, wimtools, ' if rust_guided else '',
            nginx_dependency='' if rust_guided else 'nginx, ',
            php_dependencies='' if rust_guided else PHP_DEPENDENCIES,
            shim_dependency='shim-signed, ' if architecture == 'amd64' else '',
            startup=('The Rust variant starts its initial administration on the loopback interface.'
                     if rust_guided else 'On a fresh system the administration interface starts without enabling PXE.'),
            maintainer=maintainer, description=description, details=details))
        if exchange:
            with (control/'control').open('a') as fields:
                fields.write(f'Breaks: pxe-tools (<< {cutoff})\n'
                             f'Replaces: pxe-tools (<< {cutoff})\n')
            protection = root/'etc/apt/apt.conf.d/01twt-deploy'
            protection.parent.mkdir(parents=True)
            protection.write_text('APT::NeverAutoRemove { "^twt-deploy$"; "^twt-deploy-ansible$"; };\n')
            (control/'conffiles').write_text('/etc/apt/apt.conf.d/01twt-deploy\n')
        cleanup = checked(ROOT/'packaging/native/prune-package-cache.py').read_text()
        lifecycle = checked(ROOT/'packaging/native/upgrade-lifecycle.py').read_text()
        preinst = PREINST.replace('@@PXE_CACHE_CLEANUP@@', cleanup)
        postinst = POSTINST
        if exchange:
            preinst = '''#!/bin/sh
set -eu
case "$1" in install|upgrade)
    python3 - check-package twt-deploy pxe-tools '@@PXE_PACKAGE_VERSION@@' "$1" <<'PXE_UPGRADE_LIFECYCLE'
PACKAGE_PAYLOAD = @@PAYLOAD@@
@@PXE_UPGRADE_LIFECYCLE@@
PXE_UPGRADE_LIFECYCLE
esac
'''
            # On the exchange dpkg does not pass an old version to postinst.
            postinst = postinst.replace('[ -n "${2:-}" ]',
                                       '{ [ -n "${2:-}" ] || [ -f /var/lib/pxe-tools-native/upgrade/state.json ]; }', 1)
        if rust_guided:
            postinst = replace_exact(postinst, '    python3 /usr/lib/pxe-tools/native/reconcile-stock.py --configure\n', '')
        for name, text in [('preinst',preinst),('postinst',postinst),('prerm',PRERM),('postrm',POSTRM)]:
            text = text.replace('@@PXE_UPGRADE_LIFECYCLE@@', lifecycle).replace('@@PXE_PACKAGE_VERSION@@', version)
            p=control/name; p.write_text(text.replace('pxe-tools-local-test', package_name)); p.chmod(0o755)
        app = root/'usr/lib/pxe-tools/app'
        runtime = root/'opt/pxe-tools'
        if rust_guided:
            def copy_runtime_tree(source, target, *, exclude):
                copy_tree(source, target, tracked, exclude=exclude)

            rust_runtime.stage(ROOT, app, runtime, copy_tree=copy_runtime_tree,
                               copy_file=lambda source, target: shutil.copy2(checked(source), target))
        else:
            copy_tree(ROOT/'app', app, tracked)
            (app/'src/native-build-version.txt').write_text(version + '\n', encoding='utf-8')
            copy_tree(ROOT/'docker/worker/scripts', runtime/'scripts', tracked)
            copy_tree(ROOT/'docker/worker/templates', runtime/'templates', tracked)
            copy_tree(ROOT/'docker/pxe-tools/init', runtime/'init', tracked)
        copy_tree(ROOT/'docker/pxe-tools/static-bin', root/'usr/lib/pxe-tools/static-bin', tracked)
        copy_tree(ROOT/'docker/pxe-tools/keyrings', root/'usr/lib/pxe-tools/keyrings', tracked)
        # Carry the selected core licence and the currently verified upstream
        # notices. Other components still require provenance and legal review.
        docs=root/'usr/share/doc'/package_name; docs.mkdir(parents=True)
        for name in ('LICENSE', 'LICENSE_ADDITIONAL_TERMS', 'THIRD-PARTY.md'):
            shutil.copy2(checked(ROOT/name), docs/name)
        copy_tree(ROOT/'third_party/licenses', docs/'licenses', tracked)
        if rust_notices is not None:
            if rust_binary is None or not (rust_notices/'crates.json').is_file():
                raise ValueError('Rust notices require a binary and the crate source inventory')
            shutil.copytree(rust_notices, docs/'rust')
        native=root/'usr/lib/pxe-tools/native'; native.mkdir(parents=True)
        legacy_native = () if rust_guided else ('start-php-fpm.sh', 'php-fpm.conf', 'nginx.conf', 'pxe-nginx.conf',
                                                'render-pxe-http.py')
        for name in ('default.env','init.sh','start-worker.py','configure-secure-tftp.py','upgrade-lifecycle.py',
                     'reconcile-nginx.py','ownership-provenance.py','uninstall-apt.py', *legacy_native):
            shutil.copy2(checked(ROOT/'packaging/native'/name), native/name)
        if rust_guided:
            init = native/'init.sh'
            init.write_text(replace_exact(init.read_text(), 'php-init', 'sqlite-init'))
            environment = native/'default.env'
            environment.write_text(''.join(line for line in environment.read_text().splitlines(keepends=True)
                                           if not line.startswith('PXE_NGINX_')))
        if not rust_guided:
            shutil.copy2(checked(ROOT/'tests/support/legacy-appliance/reconcile-stock.py'), native)
            worker = native/'start-worker.py'
            worker.write_text(replace_exact(
                worker.read_text(),
                "    environment['PXE_RUST_GUIDED'] = '1'\n"
                "    os.execve(RUST_WORKER, [RUST_WORKER, '--work-guided', '/etc/pxe-tools/db.conf', WORKER], environment)",
                "    os.execve('/usr/bin/python3', ['/usr/bin/python3', WORKER], environment)",
            ))
        copy_tree(ROOT/'packaging/native/keyrings', native/'keyrings', tracked)
        units=root/'usr/lib/systemd/system'; units.mkdir(parents=True)
        for unit in (sorted((ROOT/'packaging/native').glob('pxe-tools.*'))
                     + sorted((ROOT/'packaging/native').glob('pxe-tools-*.service'))
                     + sorted((ROOT/'packaging/native').glob('pxe-tools-*.target'))):
            if rust_guided and unit.name in ('pxe-tools-php.service', 'pxe-tools-nginx.service'):
                continue
            shutil.copy2(checked(unit), units/unit.name)
        firewall = root/'usr/lib/firewalld/services/pxe-tools-nfs.xml'
        firewall.parent.mkdir(parents=True)
        shutil.copyfile(checked(ROOT/'packaging/native/pxe-tools-nfs.firewalld.xml'), firewall)
        rust_assets = ROOT/'server/packaging'
        if rust_binary is not None:
            binary = root/'usr/lib/pxe-tools/pxe-tools-server'
            shutil.copyfile(rust_binary, binary)
            binary.chmod(0o755)
        if rust_guided:
            shutil.copy2(checked(rust_assets/'pxe-tools-pxe-http.service'), units)
            shutil.copy2(checked(rust_assets/'pxe-tools-apt-update.service'), units)
            shutil.copy2(checked(ROOT/'packaging/native/apt-console-update.py'), native)
            command = root/'usr/bin/pxe-tools'
            command.parent.mkdir(parents=True)
            shutil.copyfile(checked(ROOT/'packaging/native/pxe-tools.py'), command)
            command.chmod(0o755)
            launcher = root/'usr/lib/pxe-tools/start-guided.sh'
            shutil.copyfile(checked(rust_assets/'start-guided.sh'), launcher)
            launcher.chmod(0o755)
            configure_guided_units(units)
            with (native/'default.env').open('a') as environment:
                environment.write('PXE_RUST_GUIDED=1\nPXE_RUST_DIRECT_HTTP=1\n')
                environment.write(f'PXE_APT_CONSOLE_UPDATES=1\nPXE_APT_PACKAGE_VERSION={version}\n')
                environment.write(f'PXE_SOURCE_COMMIT={source_inventory.source_commit(ROOT)}\n')
        else:
            templates=root/'opt/pxe-tools/nginx'; templates.mkdir(parents=True)
            php_routes = checked(ROOT/'docker/pxe-tools/nginx/pxe-php.conf').read_text()
            (templates/'pxe-routes.conf').write_text(native_php_routes(php_routes))
        if rust_binary is not None:
            shutil.copy2(checked(rust_assets/'pxe-tools-monitor.service'), units)
            drop_in = units/'pxe-tools-pxe-http.service.d'
            drop_in.mkdir()
            shutil.copy2(checked(rust_assets/'50-monitor.conf'), drop_in/'50-monitor.conf')
        if rust_binary is not None and not rust_guided:
            routing = templates/'monitor.d'
            routing.mkdir()
            (routing/'monitor.conf').write_text(native_php_routes(checked(rust_assets/'monitor.conf').read_text()))
        if not rust_guided:
            for name in ('admin-http-serve.conf.tmpl','admin-http-redirect.conf.tmpl','admin-https.conf.tmpl'):
                data=checked(ROOT/'docker/pxe-tools/nginx'/name).read_text()
                data=data.replace('/app/public','/usr/lib/pxe-tools/app/public')
                data=data.replace('/run/php/php8.4-fpm.sock','/run/pxe-tools-php/fpm.sock')
                data=data.replace('/var/log/nginx/','/var/lib/pxe-tools-native/log/')
                data=data.replace('include fastcgi_params;', 'include /etc/nginx/fastcgi_params;')
                if name == 'admin-https.conf.tmpl':
                    data = replace_exact(data, '/var/lib/pxe-tools/tls/', '/var/lib/pxe-tools-native/tls/')
                (templates/name).write_text(data)
            pxe=checked(ROOT/'docker/pxe-tools/nginx/pxe.conf').read_text()
            pxe=replace_exact(pxe,'listen 80 default_server;', 'listen @@PXE_IPV4@@:80 default_server;\n    listen 127.0.0.1:80;')
            pxe=replace_exact(pxe,'    listen [::]:80 default_server;\n', '')
            pxe=replace_exact(pxe,'    root /srv/http;', '    root @@HTTP_ROOT@@;')
            pxe=pxe.replace('/var/log/nginx/','/var/lib/pxe-tools-native/log/')
            (native/'pxe.conf').write_text(pxe)
        dns=root/'opt/pxe-tools/dnsmasq'; dns.mkdir(parents=True)
        text=checked(ROOT/'docker/dnsmasq/pxe.conf.tmpl').read_text()
        text=replace_exact(text,'dhcp-script=/usr/local/bin/dhcp-hook.sh','dhcp-script=/opt/pxe-tools/native/dhcp-hook.sh')
        (dns/'pxe.conf.tmpl').write_text(text)
        helpers=root/'opt/pxe-tools/native'; helpers.mkdir(parents=True)
        for name in ('dhcp-hook.sh','dnsmasq-tail.sh'):
            shutil.copy2(checked(ROOT/'docker/dnsmasq'/name), helpers/name)
        for folder in (root/'opt/pxe-tools/scripts',root/'opt/pxe-tools/init',helpers):
            for path in folder.glob('*.sh'): path.chmod(0o755)
        for path in (root/'usr/lib/pxe-tools/static-bin').iterdir():
            if path.is_file() and path.suffix != '.md': path.chmod(0o755)
        if windows_helper is not None:
            staged_helper = root/'usr/lib/pxe-tools/static-bin/pxe-winpe.exe'
            shutil.copyfile(windows_helper, staged_helper)
            staged_helper.chmod(0o644)
        # Normalize only the staging tree, not the checkout. copytree and
        # copy2 preserve source modes regardless of the builder's umask.
        for path in (root, *root.rglob('*')):
            if path.is_symlink() or not (path.is_dir() or path.is_file()):
                raise ValueError('Unsupported staged package item')
            mode = stat.S_IMODE(path.stat().st_mode)
            path.chmod(0o755 if path.is_dir() or mode & 0o111 else 0o644)
        if rust_binary is not None:
            # The only intentional symlink in the payload. Keep it relative for dpkg roots.
            binary.with_name('pxe-tools-rust').symlink_to(binary.name)
        if package_name == 'twt-deploy':
            (root/'usr/bin/twt-deploy').symlink_to('pxe-tools')
        if exchange:
            paths = []
            for path in sorted(root.rglob('*')):
                if path.is_relative_to(control):
                    continue
                if path.is_symlink():
                    metadata = 'link:' + os.readlink(path)
                elif path.is_dir():
                    metadata = None
                else:
                    with path.open('rb') as stream:
                        metadata = hashlib.file_digest(stream, 'sha256').hexdigest()
                paths.append(('/' + path.relative_to(root).as_posix(), metadata))
            preinst_path = control/'preinst'
            preinst_path.write_text(preinst_path.read_text().replace('@@PAYLOAD@@', repr(json.dumps(paths))))
        if pack is None:
            archive=Path(temporary)/'package.deb'
            subprocess.run(['dpkg-deb','--build','--root-owner-group',str(root),str(archive)],check=True,stdout=subprocess.DEVNULL)
        else:
            archive = pack(root, Path(temporary))
        # Exclusive open prevents destroying a previously produced artifact.
        with destination.open('xb') as output, archive.open('rb') as source:
            shutil.copyfileobj(source,output)


if __name__ == '__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination',type=Path)
    parser.add_argument('--version',default='0.0.1~local2')
    parser.add_argument('--architecture', choices=GRUB_DEPENDENCIES, default='amd64')
    parser.add_argument('--rust-binary', type=Path, required=True, help='path to the native Rust binary')
    parser.add_argument('--windows-helper', type=Path, help='compiled Windows x64 WinPE helper')
    args=parser.parse_args()
    build(args.destination, args.version, architecture=args.architecture, rust_binary=args.rust_binary,
          rust_guided=True, windows_helper=args.windows_helper)
    print('Experimental local package built:',args.destination)
