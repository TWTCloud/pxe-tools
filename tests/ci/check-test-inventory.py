#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Fail when a test file is neither run by CI nor listed in tests/hors-ci.txt.

Console (vitest) and Rust tests are discovered by their runners and need no entry.
"""
from fnmatch import fnmatch
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[2]
EXCLUSIONS = 'tests/hors-ci.txt'
# A lone YAML list item is a path filter, not a command.
PATH_FILTER = re.compile(r'''^-\s+['"]?[^\s'"]+['"]?$''')


def commands(path):
    return '\n'.join(line for line in (raw.strip() for raw in (ROOT/path).read_text().splitlines())
                     if not line.startswith('#') and not PATH_FILTER.match(line))


def main():
    tests = sorted(path.relative_to(ROOT).as_posix()
                   for folder in ('tests', 'tools')
                   for path in (ROOT/folder).rglob('test_*')
                   if path.suffix in ('.py', '.sh', '.php', '.cjs', '.js', '.mjs'))
    runners = [path.relative_to(ROOT).as_posix() for path in sorted((ROOT/'.github/workflows').glob('*.yml'))]
    runners.append('tests/ci/run-application-tests.sh')
    run = set()
    # A shell test started by CI may start further tests: follow them.
    for runner in runners:
        text = commands(runner)
        patterns = re.findall(r'''unittest discover -s (\S+) -p ['"]([^'"]+)['"]''', text)
        for test in tests:
            folder, name = test.rsplit('/', 1)
            called = re.search(re.escape(test) + r'(?![\w.])', text) or any(
                folder == start and fnmatch(name, pattern) for start, pattern in patterns)
            if called and test not in run and test != runner:
                run.add(test)
                if test.endswith('.sh'):
                    runners.append(test)

    errors, listed = [], {}
    for number, line in enumerate((ROOT/EXCLUSIONS).read_text().splitlines(), 1):
        fields = line.split('#', 1)[0].split()
        if not fields:
            continue
        if len(fields) != 2 or fields[0] not in ('vm', 'perime', 'echec'):
            errors.append(f'{EXCLUSIONS}:{number} : attendu « vm|perime|echec chemin ».')
        elif fields[1] in listed:
            errors.append(f'{fields[1]} est inscrit deux fois.')
        else:
            listed[fields[1]] = fields[0]
    errors += [f'{test} n’est lancé par aucune CI : le brancher, ou l’inscrire dans {EXCLUSIONS}.'
               for test in tests if test not in run and test not in listed]
    errors += [f'{test} est inscrit dans {EXCLUSIONS} mais n’existe plus.'
               for test in listed if test not in tests]
    errors += [f'{test} est lancé par la CI : le retirer de {EXCLUSIONS}.'
               for test in listed if test in run]
    if errors:
        sys.exit('\n'.join(errors))
    counts = {kind: sum(value == kind for value in listed.values()) for kind in ('vm', 'perime', 'echec')}
    print(f'{len(tests)} fichiers de test : {len(run)} lancés par la CI, '
          f'{counts["vm"]} VM, {counts["perime"]} périmés, {counts["echec"]} en échec.')


if __name__ == '__main__':
    main()
