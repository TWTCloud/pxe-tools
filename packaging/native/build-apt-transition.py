#!/usr/bin/env python3
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


if __name__ == '__main__':
    os.umask(0o022)
    parser = argparse.ArgumentParser(description='Build a Debian transition package')
    parser.add_argument('destination', type=Path)
    parser.add_argument('--version', required=True)
    parser.add_argument('--package', required=True, choices=('pxe-tools', 'pxe-tools-ansible'))
    parser.add_argument('--architecture', default='all', choices=('all', 'amd64', 'arm64'))
    args = parser.parse_args()
    if (args.package == 'pxe-tools') == (args.architecture == 'all'):
        parser.error('the core transition is built for amd64 and arm64, the module for all')
    subprocess.run(['dpkg', '--validate-version', args.version], check=True)
    cutoff = (Path(__file__).resolve().parents[1] / 'ci/apt-exchange-version.txt').read_text().strip()
    subprocess.run(['dpkg', '--compare-versions', args.version, 'ge', cutoff], check=True)
    subprocess.run(['dpkg', '--compare-versions', args.version, 'lt', '0.2~'], check=True)
    replacement = args.package.replace('pxe-tools', 'twt-deploy')
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary) / 'root'
        control = root / 'DEBIAN'
        control.mkdir(parents=True, mode=0o755)
        (control / 'control').write_text(
            f'Package: {args.package}\nVersion: {args.version}\nArchitecture: {args.architecture}\n'
            f'Maintainer: TWT Deploy <security@pxetools.com>\nPre-Depends: {replacement} (>= {args.version})\n'
            f'Section: oldlibs\nPriority: optional\nDescription: transition package for {replacement}\n')
        doc = root / 'usr/share/doc' / args.package
        doc.mkdir(parents=True)
        (doc / 'README').write_text(f'Utilisez {replacement} pour les nouvelles installations.\n'
                                   f'Use {replacement} for new installations.\n')
        archive = Path(temporary) / 'transition.deb'
        subprocess.run(['dpkg-deb', '--build', '--root-owner-group', str(root), str(archive)], check=True)
        with args.destination.open('xb') as output, archive.open('rb') as source:
            shutil.copyfileobj(source, output)
