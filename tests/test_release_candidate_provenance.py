# SPDX-License-Identifier: AGPL-3.0-only
import copy
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packaging/ci'))
from verify_candidate import WORKFLOWS, verify_candidate


class CandidateProvenanceTest(unittest.TestCase):
    repository = 'TWTCloud/twt-deploy'

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        original = Path.cwd()
        os.chdir(temporary.name)
        self.addCleanup(os.chdir, original)
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.name', 'Fixture')
        self.git('config', 'user.email', 'fixture@example.invalid')
        self.git('commit', '-qm', 'Base', '--allow-empty')
        self.base = self.git('rev-parse', 'HEAD')
        self.git('switch', '-qc', 'release')
        self.commit_file('version', 'Tested release')
        self.source = self.git('rev-parse', 'HEAD')
        self.git('switch', '-q', 'main')
        self.git('merge', '-q', '--no-ff', '-m', 'Merge release PR', self.source)
        self.merge = self.git('rev-parse', 'HEAD')
        self.commit_file('manifest', 'Approve candidate')
        self.tip = self.git('rev-parse', 'HEAD')
        repo = {'full_name': self.repository}
        self.pull = {
            'number': 23, 'merged': True, 'merge_commit_sha': self.merge,
            'base': {'ref': 'main', 'repo': repo},
            'head': {'ref': 'release', 'sha': self.source, 'repo': repo},
        }
        self.run = {
            'id': 801, 'event': 'pull_request', 'run_attempt': 1,
            'status': 'completed', 'conclusion': 'success', 'head_sha': self.source,
            'head_branch': 'release', 'repository': repo, 'head_repository': repo,
        }

    def git(self, *args):
        return subprocess.check_output(['git', *args], text=True).strip()

    def commit_file(self, name, content):
        Path(name).write_text(content)
        self.git('add', name)
        self.git('commit', '-qm', f'Add {name}')

    def verify(self, kind, *, pull=None, run=None, drop_job=None, bad_marker=False, tip=None):
        workflow, marker_job, required_jobs = WORKFLOWS[kind]
        build = {'path': f'.github/workflows/{workflow}', **self.run, **(run or {})}
        jobs = [{'name': name, 'conclusion': 'success'} for name in required_jobs if name != drop_job]
        for job in jobs:
            if job['name'] == marker_job:
                job['steps'] = [{'name': 'Verify pull request candidate',
                                 'conclusion': 'skipped' if bad_marker else 'success'}]
        verify_candidate(kind, self.repository, self.source, tip or self.tip, 23, '801',
                         self.pull if pull is None else pull, build, {'jobs': jobs})

    def test_promotes_apt_and_docker_from_an_identical_merge(self):
        self.verify('apt')
        self.verify('docker')

    def test_refuses_open_external_or_unrelated_pull_request(self):
        for field, value in [('merged', False), ('number', 24)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.verify('apt', pull={**self.pull, field: value})
        external = copy.deepcopy(self.pull)
        external['head']['repo'] = {'full_name': 'external/pxe-tools'}
        with self.assertRaisesRegex(ValueError, 'same-repository'):
            self.verify('docker', pull=external)

    def test_refuses_squash_merge_and_merge_outside_protected_main(self):
        self.git('switch', '-qc', 'squash', self.base)
        self.git('merge', '--squash', self.source)
        self.git('commit', '-qm', 'Squash release')
        squash = self.git('rev-parse', 'HEAD')
        with self.assertRaisesRegex(ValueError, 'preserved'):
            self.verify('apt', tip=squash, pull={**self.pull, 'merge_commit_sha': squash})
        with self.assertRaisesRegex(ValueError, 'protected main'):
            self.verify('apt', tip=self.base)

    def test_refuses_merge_with_added_content(self):
        self.git('switch', '-qc', 'advanced', self.base)
        self.commit_file('unreviewed-for-release', 'Base advanced')
        self.git('merge', '-q', '--no-ff', '-m', 'Merge with newer base', self.source)
        merge = self.git('rev-parse', 'HEAD')
        with self.assertRaisesRegex(ValueError, 'tree differs'):
            self.verify('apt', tip=merge, pull={**self.pull, 'merge_commit_sha': merge})

    def test_refuses_wrong_run_or_missing_checks(self):
        for fields in ({'id': 802}, {'event': 'workflow_dispatch'}, {'run_attempt': 2},
                       {'head_sha': self.base}, {'conclusion': 'failure'}, {'path': '.github/workflows/other.yml'}):
            with self.subTest(fields=fields), self.assertRaisesRegex(ValueError, 'candidate run'):
                self.verify('apt', run=fields)
        with self.assertRaisesRegex(ValueError, 'Missing successful'):
            self.verify('docker', drop_job='build (arm64, ubuntu-24.04-arm)')
        with self.assertRaisesRegex(ValueError, 'did not verify'):
            self.verify('apt', bad_marker=True)


if __name__ == '__main__':
    unittest.main()
