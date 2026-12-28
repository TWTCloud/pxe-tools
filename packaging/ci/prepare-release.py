#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Préparer localement les fichiers de la prochaine PR de version APT."""

import argparse
from datetime import datetime
from email.utils import format_datetime
from pathlib import Path
import re
import runpy
import stat
import subprocess
import tempfile
import textwrap


VERSION_FILE = Path('packaging/ci/release-version.txt')
CHANGELOG_DIR = Path('packaging/changelogs')
BETA = re.compile(r'0\.1\.0~beta([1-9][0-9]{0,30})')
MERGE = re.compile(r'Merge pull request #([1-9][0-9]*) from .+')
SQUASH = re.compile(r'(.+) \(#([1-9][0-9]*)\)')
RELEASE_FILES = {str(VERSION_FILE), 'packaging/ci/release-manifest.json'}
MODULE_PREFIXES = ('modules/ansible/', 'packaging/native/ansible-')
MODULE_FILES = {
    'packaging/native/build-local-ansible-package.py',
    'packaging/native/ownership-provenance.py',
    'packaging/native/upgrade-lifecycle.py',
}


def git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ['git', '-C', str(root), *args], capture_output=True, encoding='utf-8', errors='replace'
    )
    if result.returncode:
        raise ValueError(result.stderr.strip() or f'Git a échoué ({args[0]}).')
    return result.stdout


def beta_number(version: str) -> int:
    match = BETA.fullmatch(version)
    if not match:
        raise ValueError('La version doit appartenir à la série APT 0.1.0~betaN.')
    return int(match[1])


def release_boundary(root: Path, head: str, current: int) -> tuple[str, str]:
    tags = git(root, 'tag', '--merged', head, '--list', 'v0.1.0-beta*', '--sort=-version:refname')
    for tag in tags.splitlines():
        version = tag[1:].replace('-', '~')
        if not BETA.fullmatch(version):
            continue
        ref = f'refs/tags/{tag}'
        if git(root, 'show', f'{ref}:{VERSION_FILE}').strip() != version:
            raise ValueError(f'La version suivie au tag {tag} est incohérente.')
        if beta_number(version) > current:
            raise ValueError(f'La version suivie précède le tag local {tag}.')
        # Legacy tags may point at the reviewed PR head. Use the first
        # first-parent commit that contains it as the release boundary.
        tag_commit = git(root, 'rev-parse', '--verify', f'{ref}^{{commit}}').strip()
        if tag_commit in git(root, 'rev-list', '--first-parent', head).splitlines():
            return tag, tag_commit
        integrated = git(root, 'rev-list', '--first-parent', '--ancestry-path',
                         '--reverse', f'{ref}..{head}').splitlines()
        if not integrated:
            raise ValueError(f'Intégration de {tag} introuvable sur la branche de départ.')
        return tag, integrated[0]
    raise ValueError('Aucun tag APT accessible depuis HEAD. Vérifiez les tags locaux et la branche de départ.')


def merged_notes(root: Path, start: str, head: str) -> tuple[list[str], list[str]]:
    history = git(root, 'log', '--first-parent', '--reverse', '-z',
                  '--format=%H%x00%P%x00%s%x00%b', f'{start}..{head}')
    fields = history.removesuffix('\0').split('\0') if history else []
    core, module = [], []
    seen = set()
    for offset in range(0, len(fields), 4):
        commit, parents, subject, body = fields[offset:offset + 4]
        merge = MERGE.fullmatch(subject)
        squash = SQUASH.fullmatch(subject)
        if merge:
            number = merge[1]
            title = next((line for line in body.splitlines() if line.strip()), subject)
        elif squash:
            title, number = squash.groups()
        else:
            continue
        if number in seen:
            continue
        changed = git(root, 'diff', '--name-only', '-z', parents.split()[0], commit)
        paths = changed.rstrip('\0').split('\0') if changed else []
        if not any(path not in RELEASE_FILES and not path.startswith(f'{CHANGELOG_DIR}/') for path in paths):
            continue
        seen.add(number)
        line = f'{" ".join(title.split())} (#{number})'
        core.append(line)
        if any(path in MODULE_FILES or path.startswith(MODULE_PREFIXES) for path in paths):
            module.append(line)
    return core, module


def changelog(package: str, version: str, notes: list[str], date: str) -> str:
    lines = [textwrap.fill(note, width=78, initial_indent='  * ', subsequent_indent='    ',
                           break_long_words=False, break_on_hyphens=False) for note in notes]
    return (f'{package} ({version}) stable; urgency=medium\n\n' + '\n'.join(lines)
            + f'\n\n -- PXE Tools <security@pxetools.com>  {date}\n')


def write_drafts(root: Path, original: str, files: dict[Path, str]) -> None:
    version_path = root / VERSION_FILE
    notes = [root / path for path in files if path != VERSION_FILE]
    for path in (version_path, *notes):
        if path.parent.resolve() != path.parent or not path.parent.is_dir() or path.is_symlink():
            raise ValueError(f'Chemin de préparation inattendu pour {path.relative_to(root)}.')
    if any(path.exists() for path in notes):
        raise ValueError('Un changelog de la prochaine version existe déjà.')
    if (git(root, 'status', '--porcelain=v1', '-z', '--', *(str(path) for path in files))
            or version_path.read_text(encoding='utf-8') != original):
        raise ValueError('Les fichiers de version comportent déjà des modifications locales.')
    created = []
    try:
        # Reserve new changelog paths first. Replace the version only after
        # both files have been written completely.
        for path in notes:
            with path.open('x', encoding='utf-8') as file:
                created.append(path)
                file.write(files[path.relative_to(root)])
        with tempfile.TemporaryDirectory(prefix='.prepare-release-', dir=version_path.parent) as temp:
            staged = Path(temp) / version_path.name
            staged.write_text(files[VERSION_FILE], encoding='utf-8')
            staged.chmod(stat.S_IMODE(version_path.stat().st_mode))
            if version_path.is_symlink() or version_path.read_text(encoding='utf-8') != original:
                raise ValueError('Le numéro de version a changé pendant la préparation.')
            staged.replace(version_path)
    except BaseException:
        for path in created:
            path.unlink()
        raise


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true', help='écrire la version et les brouillons')
    args = parser.parse_args()
    root = Path(git(Path.cwd(), 'rev-parse', '--show-toplevel').strip()).resolve()
    if git(root, 'rev-parse', '--is-shallow-repository').strip() == 'true':
        raise ValueError('La préparation exige un historique Git complet et les tags APT locaux.')
    head = git(root, 'rev-parse', '--verify', 'HEAD').strip()
    original = git(root, 'show', f'{head}:{VERSION_FILE}')
    current = beta_number(original.strip())
    version = f'0.1.0~beta{current + 1}'
    runpy.run_path(str(Path(__file__).with_name('apt-proof.py')))['require_distinct_keys'](
        root / 'packaging/ci/keys')
    if git(root, 'tag', '--list', f'v{version.replace("~", "-")}'):
        raise ValueError(f'Un tag local utilise déjà la version {version}.')
    tag, start = release_boundary(root, head, current)
    core, module = merged_notes(root, start, head)
    date = format_datetime(datetime.now().astimezone())
    files = {VERSION_FILE: f'{version}\n'}
    exchange = beta_number(Path(__file__).with_name('apt-exchange-version.txt').read_text().strip())
    names = [('pxe-tools', core or ['Préparer cette version du socle.']),
             ('pxe-tools-ansible', module or [f'Aligner le module facultatif sur le socle {version}.'])]
    if beta_number(version) >= exchange:
        names = [(name.replace('pxe-tools', 'twt-deploy'), notes) for name, notes in names] + [
            ('pxe-tools', ['Assurer l’échange vers le paquet twt-deploy.']),
            ('pxe-tools-ansible', ['Assurer l’échange vers le paquet twt-deploy-ansible.']),
        ]
    for package, notes in names:
        files[CHANGELOG_DIR / f'{package}_{version}_changelog'] = changelog(package, version, notes, date)
    print(f'Version {version} · PR recensées depuis {tag}')
    if args.write:
        write_drafts(root, original, files)
        for path in files:
            print(path)
    else:
        for path, content in files.items():
            print(f'\n{path}\n{content}', end='')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError) as exc:
        raise SystemExit(str(exc))
