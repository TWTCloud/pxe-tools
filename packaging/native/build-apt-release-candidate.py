#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Stage a signed APT release candidate locally; does not publish or create keys.

The package must be named pxe-tools, reviewed and suitable for release. This
utility does not establish package provenance, grant redistribution rights,
select a production signer or publish the generated snapshot.
"""
from __future__ import annotations

import argparse
import importlib.util
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('package', type=Path, help='absolute path to a reviewed pxe-tools .deb')
    parser.add_argument('destination', type=Path, help='new absolute local snapshot directory')
    parser.add_argument('--gnupg-home', type=Path, help='explicit GnuPG home')
    parser.add_argument('--fingerprint', help='full fingerprint of the chosen signing key')
    parser.add_argument('--unsigned', action='store_true', help='stage test metadata without signing')
    parser.add_argument('--passphrase-file', type=Path, help='private file containing the signing passphrase')
    parser.add_argument('--previous', type=Path, help='previous signed snapshot whose immutable objects must be retained')
    parser.add_argument('--previous-keyring', type=Path, help='public keyring for the previous snapshot')
    parser.add_argument('--previous-primary-fingerprint', help='pinned primary for the previous snapshot')
    parser.add_argument('--previous-signing-fingerprint', help='pinned signer for the previous snapshot')
    parser.add_argument('--valid-days', type=int, default=7, help='snapshot validity, 1 to 31 days')
    parser.add_argument('--source-commit')
    parser.add_argument('--build-run-id')
    parser.add_argument('--approved-package-sha256')
    parser.add_argument('--arm64-package', type=Path, help='approved arm64 core package')
    parser.add_argument('--approved-arm64-sha256', help='approved arm64 core SHA256')
    parser.add_argument('--ansible-package', type=Path, help='approved optional Ansible module')
    parser.add_argument('--approved-ansible-sha256', help='approved optional module SHA256')
    parser.add_argument('--keyring-package', nargs=2, metavar=('DEB', 'SHA256'))
    parser.add_argument('--transition-package', nargs=2, action='append', metavar=('DEB', 'SHA256'),
                        help='approved transition package, in amd64, arm64, all order')
    parser.add_argument('--channel-manifest', type=Path, help='verified promoted Test channel manifest')
    parser.add_argument('--channel-changelogs', type=Path, help='two verified changelogs for the numbered version')
    args = parser.parse_args()
    path = Path(__file__).with_name('build-local-apt-repository.py')
    spec = importlib.util.spec_from_file_location('pxe_apt_builder', path)
    if spec is None or spec.loader is None:
        raise RuntimeError('APT snapshot builder unavailable')
    builder = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(builder)
    builder.build(args.package, args.destination, args.gnupg_home, args.fingerprint,
                  args.valid_days, args.ansible_package, release_candidate=True, passphrase_file=args.passphrase_file, previous=args.previous,
                  source_commit=args.source_commit, build_run_id=args.build_run_id,
                  approved_package_sha256=args.approved_package_sha256,
                  arm64_package=args.arm64_package, approved_arm64_sha256=args.approved_arm64_sha256,
                  approved_ansible_sha256=args.approved_ansible_sha256,
                  previous_keyring=args.previous_keyring,
                  previous_primary_fingerprint=args.previous_primary_fingerprint,
                  previous_signing_fingerprint=args.previous_signing_fingerprint,
                  channel_manifest=args.channel_manifest, channel_changelogs=args.channel_changelogs,
                  unsigned=args.unsigned,
                  keyring_package=(Path(args.keyring_package[0]), args.keyring_package[1]) if args.keyring_package else None,
                  transition_packages=tuple((Path(path), sha) for path, sha in args.transition_package or ()))
    print('Built local APT release candidate:', args.destination)


if __name__ == '__main__':
    main()
