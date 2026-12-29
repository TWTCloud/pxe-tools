#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Sign Enterprise Linux packages and index them as a signed DNF repository.

Never publishes. The index and packages use the APT subkey for their channel.
A kept package is already signed for that channel; its bytes are indexed unchanged.
"""
import argparse
import hashlib
import importlib.util
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile

_spec = importlib.util.spec_from_file_location(
    'ci_signer', Path(__file__).resolve().parents[1]/'native/ci-sign-apt-candidate.py')
if _spec is None or _spec.loader is None:
    raise RuntimeError('CI signer unavailable')
signer = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(signer)

ARCHITECTURES = {'x86_64', 'aarch64'}


def run(*command: str | Path) -> str:
    return subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout.decode()


def architectures(packages: list[Path]) -> dict[Path, str]:
    found = {}
    for package in packages:
        name, found[package] = run('rpm', '-qp', '--nosignature', '--qf', '%{NAME} %{ARCH}', package).split()
        if name != 'twt-deploy' or found[package] not in ARCHITECTURES:
            raise ValueError(f'unexpected package: {package.name}')
    return found


def build(output: Path, channel: str, new: list[Path], kept: list[Path], primary: str, signing: str, keyring: Path | None) -> None:
    with signer.signing_home(primary, signing, channel) as (home, password_file), \
            tempfile.TemporaryDirectory(prefix='.pxe-dnf-', dir=output.parent) as temporary:
        gpg = signer.gpg_command(home)
        unlock = ['--pinentry-mode', 'loopback', '--passphrase-file', str(password_file)]
        incoming = Path(temporary)/'incoming'
        incoming.mkdir()
        signed = [Path(shutil.copy(package, incoming)) for package in new]
        for package in signed:
            run('rpmsign', '--define', f'_gpg_path {home}', '--define', f'_gpg_name {signing}!',
                '--define', f'_gpg_sign_cmd_extra_args {" ".join(["--batch", "--no-tty", *unlock])}',
                '--resign', package)
        if signed and set(architectures(signed).values()) != ARCHITECTURES:
            raise ValueError('a new version needs one package for each architecture')

        public = Path(temporary)/'public.asc'
        export = gpg if keyring is None else [*gpg, '--no-default-keyring', '--keyring', str(keyring)]
        public.write_text(run(*export, '--armor', '--export', primary))
        rpmkeys = ['rpmkeys', '--dbpath', Path(temporary)/'rpmdb']
        run(*rpmkeys, '--import', public)
        stage = Path(temporary)/'repository'
        for package, architecture in architectures([*signed, *kept]).items():
            # rpmkeys also exits with an error for a signature by an unknown key.
            checked = subprocess.run([*rpmkeys, '--checksig', package], check=False, stdout=subprocess.PIPE)
            if checked.stdout.decode() != f'{package}: digests signatures OK\n':
                raise ValueError(f'package is not signed by the expected key: {package.name}')
            with package.open('rb') as stream:
                checksum = hashlib.file_digest(stream, 'sha256').hexdigest()
            target = stage/architecture/'Packages'/f'twt-deploy-{checksum}.rpm'
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(package, target)

        for architecture in sorted(ARCHITECTURES):
            # gzip, because the publication checks read the index with the standard library.
            run('createrepo_c', '--quiet', '--no-database', '--general-compress-type', 'gz',
                '--repo', channel, stage/architecture)
            run(*gpg, *unlock, '--local-user', f'{signing}!', '--armor', '--detach-sign',
                stage/architecture/'repodata/repomd.xml')
        os.rename(stage, output)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path, help='new directory')
    parser.add_argument('--channel', choices=('test', 'stable'), required=True)
    parser.add_argument('--sign', type=Path, help='directory of unsigned packages to add')
    parser.add_argument('--keep', type=Path, help='directory of already signed packages to keep')
    parser.add_argument('--primary-fingerprint')
    parser.add_argument('--signing-fingerprint')
    args = parser.parse_args()
    if args.output.exists():
        parser.error('the output already exists')
    os.umask(0o022)
    new, kept = (sorted(folder.glob('*.rpm')) if folder else [] for folder in (args.sign, args.keep))
    if (args.primary_fingerprint is None) != (args.signing_fingerprint is None):
        parser.error('both fingerprints are required when overriding the channel')
    if args.primary_fingerprint is None:
        proof = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'ci/apt-proof.py'))
        keyring, primary, signing = proof['channel_keys'](args.channel)
    else:
        keyring, primary, signing = None, args.primary_fingerprint, args.signing_fingerprint
    build(args.output.absolute(), args.channel, new, kept, primary, signing, keyring)
    print('Signed DNF repository built locally; no publication performed.')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        raise SystemExit(str(exc))
