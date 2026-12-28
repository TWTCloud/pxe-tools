#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""The visual comparison starts where the pull request left its base, not at the base's current tip."""

import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest


WORKFLOW = Path(__file__).resolve().parents[2] / '.github/workflows/console-visual-ci.yml'
STEP = '      - name: Find where the pull request left its base'


def step_script():
    """Return the shell block of the workflow step, so the test runs what the CI runs."""
    lines = WORKFLOW.read_text().splitlines()
    after = lines[lines.index(STEP) + 1:]
    block = []
    for line in after[after.index('        run: |') + 1:]:
        if line.strip() and not line.startswith(' ' * 10):
            break
        block.append(line)
    return textwrap.dedent('\n'.join(block))


class ComparedBaseTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name)
        subprocess.run(['git', 'init', '-q', '-b', 'main', str(self.work / 'head')], check=True)
        self.start = self.commit('start')

    def git(self, *arguments):
        return subprocess.run(
            ['git', '-C', str(self.work / 'head'), '-c', 'user.name=Fixture',
             '-c', 'user.email=fixture@example.invalid', '-c', 'commit.gpgsign=false', *arguments],
            check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, message):
        self.git('commit', '-q', '--allow-empty', '-m', message)
        return self.git('rev-parse', 'HEAD')

    def compared_base(self, base_tip, head):
        exported = self.work / 'github-env'
        subprocess.run(['bash', '-eo', 'pipefail', '-c', step_script()], cwd=self.work, check=True,
                       env={**os.environ, 'BASE_TIP': base_tip, 'HEAD_SHA': head,
                            'GITHUB_ENV': str(exported)})
        return exported.read_text()

    def test_main_that_moved_after_the_branch_started(self):
        self.git('switch', '-q', '-c', 'feature')
        head = self.commit('screen change')
        self.git('switch', '-q', 'main')
        tip = self.commit('another screen merged meanwhile')
        self.assertEqual(self.compared_base(tip, head), f'BASE_SHA={self.start}\n')

    def test_stacked_pull_request_keeps_its_own_base(self):
        self.git('switch', '-q', '-c', 'parent')
        fork = self.commit('parent work')
        self.git('switch', '-q', '-c', 'child')
        head = self.commit('child work')
        self.git('switch', '-q', 'parent')
        tip = self.commit('parent moved')
        self.assertEqual(self.compared_base(tip, head), f'BASE_SHA={fork}\n')

    def test_unknown_base_stops_the_comparison(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.compared_base('0' * 40, self.start)


if __name__ == '__main__':
    unittest.main()
