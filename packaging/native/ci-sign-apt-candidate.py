#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare a locally signed APT candidate with an isolated CI subkey.

Never publishes an artifact or grants distribution rights. The caller supplies
the channel’s signing key and passphrase in its environment. The main secret
key must not be present in the supplied key material.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
import importlib.util
import os
from pathlib import Path
import re
import runpy
import subprocess
import tempfile


def run(args: list[str], *, data: bytes | None = None, operation: str | None = None) -> bytes:
    result = subprocess.run(args, input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode:
        label = operation if operation is not None else Path(args[0]).name
        raise RuntimeError(f'{label} failed (exit {result.returncode}); details suppressed')
    return result.stdout


def sign_test(snapshot: Path, home: Path, signing: str, password_file: Path) -> Path:
    module_spec = importlib.util.spec_from_file_location('apt_test_snapshot',
                                                         Path(__file__).with_name('apt-test-snapshot.py'))
    if module_spec is None or module_spec.loader is None:
        raise RuntimeError('Test snapshot builder unavailable')
    builder = importlib.util.module_from_spec(module_spec)
    module_spec.loader.exec_module(builder)
    files = builder.static.inventory(snapshot, 'test')
    release_dir = snapshot / builder.DIST
    if any((release_dir / name).exists() for name in ('InRelease', 'Release.gpg')):
        raise ValueError('Test signer requires an unsigned snapshot')
    builder.static.validate_release(snapshot, files, 'test')
    builder.builder.sign_release(release_dir, home, signing, password_file)
    return release_dir / 'InRelease'


def sign_stable(args, home: Path, signing: str, password_file: Path) -> Path:
    builder = Path(__file__).with_name('build-apt-release-candidate.py')
    build_args = ['python3', str(builder), str(args.package), str(args.destination),
                  '--gnupg-home', str(home), '--fingerprint', signing,
                  '--valid-days', str(args.valid_days), '--passphrase-file', str(password_file)]
    for option, value in (
            ('--previous', args.previous),
            ('--previous-keyring', args.previous_keyring),
            ('--previous-primary-fingerprint', args.previous_primary_fingerprint),
            ('--previous-signing-fingerprint', args.previous_signing_fingerprint),
            ('--channel-manifest', args.channel_manifest),
            ('--channel-changelogs', args.channel_changelogs)):
        if value is not None:
            build_args += [option, str(value)]
    if args.keyring_package:
        build_args += ['--keyring-package', *args.keyring_package]
    for path, digest in args.transition_package or ():
        build_args += ['--transition-package', path, digest]
    if (args.ansible_package is None) != (args.approved_ansible_sha256 is None):
        raise ValueError('the module and its approved SHA256 must be supplied together')
    if args.ansible_package is not None:
        build_args += ['--ansible-package', str(args.ansible_package),
                       '--approved-ansible-sha256', args.approved_ansible_sha256]
    if (args.arm64_package is None) != (args.approved_arm64_sha256 is None):
        raise ValueError('the arm64 package and its approved SHA256 must be supplied together')
    if args.arm64_package is not None:
        build_args += ['--arm64-package', str(args.arm64_package),
                       '--approved-arm64-sha256', args.approved_arm64_sha256]
    provenance = (args.source_commit, args.build_run_id, args.approved_package_sha256)
    if any(value is not None for value in provenance):
        if not all(value is not None for value in provenance):
            raise ValueError('complete build provenance is required')
        build_args += ['--source-commit', args.source_commit, '--build-run-id', args.build_run_id,
                       '--approved-package-sha256', args.approved_package_sha256]
    run(build_args)
    return args.destination / 'dists/stable/InRelease'


def gpg_command(home: Path) -> list[str]:
    return ['gpg', '--homedir', str(home), '--batch', '--no-tty']


@contextmanager
def signing_home(primary: str, signing: str, suite: str = 'stable'):
    """Yield a temporary keyring holding only the protected subkey, and its passphrase file."""
    if not all(re.fullmatch(r'(?:[0-9A-F]{40}|[0-9A-F]{64})', x) for x in (primary, signing)):
        raise ValueError('complete primary and subkey fingerprints are required')
    if primary == signing:
        raise ValueError('the signing subkey must differ from the primary')
    prefix = 'APT_TEST_SIGNING' if suite == 'test' else 'APT_SIGNING'
    armored = os.environ.pop(f'{prefix}_KEY', None)
    passphrase = os.environ.pop(f'{prefix}_PASSPHRASE', None)
    if not armored or not passphrase or '\n' in passphrase or '\r' in passphrase or '\0' in passphrase:
        raise ValueError('protected signing subkey and single-line passphrase are required')
    if len(armored) > 131072 or not armored.startswith('-----BEGIN PGP PRIVATE KEY BLOCK-----'):
        raise ValueError('an ASCII-armored secret subkey is required')
    with tempfile.TemporaryDirectory(prefix='pxe-ci-sign-') as temp:
        root = Path(temp)
        home = root / 'gnupg'
        home.mkdir(mode=0o700)
        password_file = root / 'passphrase'
        fd = os.open(password_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        with os.fdopen(fd, 'w', encoding='utf-8') as f:
            f.write(passphrase + '\n')
        del passphrase
        common = gpg_command(home)
        try:
            run(common + ['--pinentry-mode', 'loopback', '--passphrase-file', str(password_file), '--import'],
                data=armored.encode('ascii'), operation='gpg signing subkey import')
            del armored
            def records(operation: str, *options: str) -> list[list[str]]:
                output = run(common + ['--with-colons', '--with-fingerprint', '--with-subkey-fingerprint', *options],
                             operation=operation)
                return [line.split(':') for line in output.decode('utf-8').splitlines()]

            secret_rows = records('gpg expected secret key inventory', '--list-secret-keys', primary)
            main = [x for x in secret_rows if x[0] == 'sec']
            subs = [x for x in secret_rows if x[0] == 'ssb']
            secret_fprs = [x[9].upper() for x in secret_rows if x[0] == 'fpr']
            if (len(main) != 1 or len(main[0]) <= 14 or main[0][14] != '#'
                    or len(subs) != 1 or secret_fprs != [primary, signing]
                    or 's' not in subs[0][11].lower()):
                raise ValueError('CI keyring must contain only the selected signing subkey, without the primary secret')
            public_rows = records('gpg expected public key inventory', '--list-keys', primary)
            if [x[9].upper() for x in public_rows if x[0] == 'fpr'] != [primary, signing]:
                raise ValueError('CI keyring contains an unexpected public key or subkey')
            # Only one primary key may be present; do not accept an unrelated
            # key hidden in the imported secret bundle.
            all_public = records('gpg full public key inventory', '--list-keys')
            if len([x for x in all_public if x[0] == 'pub']) != 1:
                raise ValueError('CI keyring must contain exactly one primary key')
            yield home, password_file
        finally:
            subprocess.run(['gpgconf', '--homedir', str(home), '--kill', 'gpg-agent'],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('package', type=Path, nargs='?')
    parser.add_argument('destination', type=Path, nargs='?')
    parser.add_argument('--test-snapshot', type=Path)
    parser.add_argument('--primary-fingerprint')
    parser.add_argument('--signing-fingerprint')
    parser.add_argument('--valid-days', type=int, default=7)
    parser.add_argument('--previous', type=Path, help='previous signed snapshot to retain')
    parser.add_argument('--previous-keyring', type=Path, help='public keyring for the previous snapshot')
    parser.add_argument('--previous-primary-fingerprint', help='pinned primary for the previous snapshot')
    parser.add_argument('--previous-signing-fingerprint', help='pinned signer for the previous snapshot')
    parser.add_argument('--public-key-output', type=Path, help='new path for the exported public key only')
    parser.add_argument('--source-commit')
    parser.add_argument('--build-run-id')
    parser.add_argument('--approved-package-sha256')
    parser.add_argument('--arm64-package', type=Path)
    parser.add_argument('--approved-arm64-sha256')
    parser.add_argument('--ansible-package', type=Path)
    parser.add_argument('--approved-ansible-sha256')
    parser.add_argument('--keyring-package', nargs=2, metavar=('DEB', 'SHA256'))
    parser.add_argument('--transition-package', nargs=2, action='append', metavar=('DEB', 'SHA256'),
                        help='approved transition package, in amd64, arm64, all order')
    parser.add_argument('--channel-manifest', type=Path)
    parser.add_argument('--channel-changelogs', type=Path)
    args = parser.parse_args()
    if args.test_snapshot is None:
        if args.package is None or args.destination is None:
            parser.error('Stable signing requires a package and a destination')
    elif any(value is not None for value in (
            args.package, args.destination, args.previous, args.previous_keyring,
            args.previous_primary_fingerprint, args.previous_signing_fingerprint,
            args.source_commit, args.build_run_id, args.approved_package_sha256,
            args.arm64_package, args.approved_arm64_sha256, args.ansible_package,
            args.approved_ansible_sha256, args.channel_manifest, args.channel_changelogs, args.transition_package, args.keyring_package)):
        parser.error('Test signing takes an unsigned Test snapshot instead of Stable arguments')
    suite = 'test' if args.test_snapshot is not None else 'stable'
    if (args.primary_fingerprint is None) != (args.signing_fingerprint is None):
        parser.error('both fingerprints are required when overriding the channel')
    keyring = None
    if args.primary_fingerprint is None:
        proof = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'ci/apt-proof.py'))
        keyring, primary, signing = proof['channel_keys'](suite)
        if args.previous is not None:
            (args.previous_keyring, args.previous_primary_fingerprint,
             args.previous_signing_fingerprint) = proof['verify_signature'](
                keyring, args.previous / 'dists/stable/InRelease', None, primary, previous=True)
    else:
        primary, signing = args.primary_fingerprint.upper(), args.signing_fingerprint.upper()
    with signing_home(primary, signing, suite) as (home, password_file):
        if args.test_snapshot is None:
            release = sign_stable(args, home, signing, password_file)
        else:
            release = sign_test(args.test_snapshot, home, signing, password_file)
        status = run([*gpg_command(home), '--status-fd', '1', '--verify', str(release)],
                     operation='gpg final APT signature verification').decode('utf-8')
        signatures = [line.split() for line in status.splitlines() if line.startswith('[GNUPG:] VALIDSIG ')]
        if len(signatures) != 1 or signatures[0][2] != signing or signatures[0][-1] != primary:
            raise RuntimeError('signed metadata does not match the expected primary and subkey')
        if keyring is not None:
            proof['verify_signature'](keyring, release, signing, primary)
        if args.public_key_output is not None:
            output = args.public_key_output
            if not output.is_absolute() or not output.parent.is_dir() or output.parent.is_symlink():
                raise ValueError('public key output must be an absolute path in an existing directory')
            public = run([*gpg_command(home), '--export', primary], operation='gpg public key export')
            if not public:
                raise ValueError('public key export is empty')
            descriptor = os.open(output, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
            with os.fdopen(descriptor, 'wb') as key_file:
                key_file.write(public)
    print('Signed APT candidate verified locally with the selected CI subkey; no publication performed.')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, RuntimeError, UnicodeError) as exc:
        raise SystemExit(str(exc))
