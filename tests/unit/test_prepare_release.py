#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the local version preparation on synthetic Git histories."""

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / 'packaging/ci/prepare-release.py'
TRACKED_VERSION = Path('packaging/ci/release-version.txt')
CHANGELOGS = Path('packaging/changelogs')
NEXT = '0.1.0~beta10'
CORE = CHANGELOGS / f'pxe-tools_{NEXT}_changelog'
MODULE = CHANGELOGS / f'pxe-tools-ansible_{NEXT}_changelog'


class PrepareReleaseTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.git('init', '-b', 'main')
        for index, suite in enumerate(('stable', 'test'), 1):
            self.put(Path(f'packaging/ci/keys/{suite}/primary.txt'), 'A' * 40 + '\n')
            self.put(Path(f'packaging/ci/keys/{suite}/signing.txt'), str(index) * 40 + '\n')
        self.git('config', 'user.name', 'Fixture')
        self.git('config', 'user.email', 'fixture@example.invalid')
        self.put(TRACKED_VERSION, '0.1.0~beta8\n')
        self.put(CHANGELOGS / 'pxe-tools_0.1.0~beta8_changelog', 'Fixture\n')
        self.commit('Initial fixture')
        self.git('tag', 'v0.1.0-beta8')
        self.git('switch', '-c', 'release-candidate')
        self.put(TRACKED_VERSION, '0.1.0~beta9\n')
        self.commit('Prepare tagged release')
        self.git('tag', '-a', 'v0.1.0-beta9', '-m', 'Legacy fixture tag')
        self.git('switch', 'main')
        self.git('merge', '--no-ff', 'release-candidate', '-m',
                 'Merge pull request #9 from fixture/release-candidate', '-m', 'Tagged version')

    def git(self, *args):
        return subprocess.check_output(
            ['git', '-c', 'core.hooksPath=/dev/null', '-c', 'commit.gpgsign=false',
             '-c', 'tag.gpgSign=false', *args], cwd=self.root, text=True, stderr=subprocess.PIPE
        )

    def put(self, relpath, content):
        path = self.root / relpath
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding='utf-8')

    def commit(self, title):
        self.git('add', '.')
        self.git('commit', '-m', title)

    def cli(self, *args, check=True):
        return subprocess.run(
            [sys.executable, SCRIPT, *args], cwd=self.root,
            capture_output=True, encoding='utf-8', check=check
        )

    def add_reviewed_changes(self):
        self.put('app/example', 'Core fixture\n')
        self.commit('Afficher les appareils reçus (#10)')
        self.git('tag', 'v0.11.0')
        self.git('switch', '-c', 'module')
        self.put('modules/ansible/example', 'Module fixture\n')
        self.commit('Internal implementation title')
        self.git('switch', 'main')
        self.git('merge', '--no-ff', 'module', '-m', 'Merge pull request #11 from fixture/module',
                 '-m', 'Mettre à jour le module')
        self.put('packaging/ci/release-manifest.json', '{}\n')
        self.commit('Mise à jour de la preuve APT (#12)')

    def test_preview_uses_legacy_release_boundary_and_reviewed_pr_titles(self):
        self.add_reviewed_changes()
        self.git('switch', '--orphan', 'unrelated')
        self.put(TRACKED_VERSION, '0.1.0~beta99\n')
        self.commit('Unreachable fixture')
        self.git('tag', 'v0.1.0-beta99')
        self.git('switch', 'main')
        output = self.cli().stdout
        self.assertIn(f'Version {NEXT} · PR recensées depuis v0.1.0-beta9', output)
        core = f'{CORE}\npxe-tools ({NEXT}) stable; urgency=medium'
        module = f'{MODULE}\npxe-tools-ansible ({NEXT}) stable; urgency=medium'
        self.assertIn(core, output)
        self.assertIn(module, output)
        core_notes, module_notes = output.split(module, 1)
        self.assertIn('Afficher les appareils reçus (#10)', core_notes)
        self.assertIn('Mettre à jour le module (#11)', core_notes)
        self.assertNotIn('Afficher les appareils reçus', module_notes)
        self.assertIn('Mettre à jour le module (#11)', module_notes)
        self.assertNotIn('Tagged version', output)
        self.assertNotIn('Mise à jour de la preuve APT', output)
        self.assertFalse((self.root / CORE).exists())
        self.assertEqual(self.git('status', '--porcelain'), '')

    def test_tag_on_main_is_used_as_the_exact_boundary(self):
        self.git('tag', 'v0.1.0-beta9-main')
        self.git('tag', '-d', 'v0.1.0-beta9')
        self.git('tag', 'v0.1.0-beta9')
        self.add_reviewed_changes()
        preview = self.cli().stdout
        self.assertIn('Afficher les appareils reçus (#10)', preview)
        self.assertNotIn('Tagged version', preview)

    def test_write_only_changes_three_release_files(self):
        self.add_reviewed_changes()
        previous_head = self.git('rev-parse', 'HEAD')
        self.cli('--write')
        self.assertEqual((self.root / TRACKED_VERSION).read_text(), f'{NEXT}\n')
        self.assertIn(f'pxe-tools ({NEXT}) stable; urgency=medium', (self.root / CORE).read_text())
        self.assertIn('Mettre à jour le module (#11)', (self.root / MODULE).read_text())
        self.assertEqual(self.git('rev-parse', 'HEAD'), previous_head)
        self.assertCountEqual(
            [line[3:] for line in self.git('status', '--porcelain').splitlines()],
            [str(TRACKED_VERSION), str(CORE), str(MODULE)]
        )

    def test_refuses_a_release_if_both_channels_use_the_same_signing_key(self):
        self.put(Path('packaging/ci/keys/test/signing.txt'), '1' * 40 + '\n')
        result = self.cli('--write', check=False)
        self.assertEqual(result.returncode, 1)
        self.assertIn('Stable et Test utilisent encore la même sous-clé de signature', result.stderr)
        self.assertFalse((self.root / CORE).exists())

    def test_numbered_twt_release_prepares_the_product_and_exchange_notes(self):
        self.put(TRACKED_VERSION, '0.1.0~beta74\n')
        self.commit('Prepare renamed release')
        self.git('tag', 'v0.1.0-beta74')
        output = self.cli().stdout
        for name in ('twt-deploy', 'twt-deploy-ansible', 'pxe-tools', 'pxe-tools-ansible'):
            self.assertIn(f'{name}_0.1.0~beta75_changelog\n{name} (0.1.0~beta75)', output)

    def test_existing_changelog_is_untouched(self):
        self.put(MODULE, 'Keep these edits\n')
        result = self.cli('--write', check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('existe déjà', result.stderr)
        self.assertEqual((self.root / MODULE).read_text(), 'Keep these edits\n')
        self.assertEqual((self.root / TRACKED_VERSION).read_text(), '0.1.0~beta9\n')
        self.assertFalse((self.root / CORE).exists())

    def test_dirty_version_is_untouched(self):
        self.put(TRACKED_VERSION, '0.1.0~beta11\n')
        result = self.cli('--write', check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('modifications locales', result.stderr)
        self.assertEqual((self.root / TRACKED_VERSION).read_text(), '0.1.0~beta11\n')
        self.assertFalse((self.root / CORE).exists())

    def test_unavailable_tag_and_inconsistent_tag_fail_closed(self):
        self.git('tag', '-d', 'v0.1.0-beta8', 'v0.1.0-beta9')
        result = self.cli(check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Aucun tag APT accessible', result.stderr)
        self.git('tag', 'v0.1.0-beta8')
        result = self.cli(check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('est incohérente', result.stderr)


if __name__ == '__main__':
    unittest.main()
