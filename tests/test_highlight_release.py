"""Exercise release promotion and stale or tampered metadata guards."""
import base64
import importlib.util
import json
from pathlib import Path
import unittest

path = Path(__file__).resolve().parents[1] / 'packaging/ci/highlight-release.py'
spec = importlib.util.spec_from_file_location('highlight_release', path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class HighlightReleaseTest(unittest.TestCase):
    def setUp(self):
        self.manifest = {'version': '0.1.0~beta56', 'release_tag': 'v0.1.0-beta56',
                         'package_asset': 'test.deb', 'package_sha256': 'a' * 64}
        self.contents = {'encoding': 'base64', 'sha': 'abc',
                         'content': base64.b64encode(json.dumps(self.manifest).encode()).decode()}
        self.release = {'id': 42, 'tag_name': self.manifest['release_tag'], 'draft': False,
                        'prerelease': True, 'published_at': 'now',
                        'assets': [{'name': 'test.deb', 'state': 'uploaded', 'digest': 'sha256:' + 'a' * 64}]}
        self.calls = []

    def request(self, endpoint, *args):
        self.calls.append((endpoint, args))
        if '/contents/' in endpoint:
            return self.contents
        if '/releases/tags/' in endpoint:
            return self.release
        if endpoint.endswith('/releases/42'):
            self.release.update(name=self.manifest['release_tag'], prerelease=False)
            return self.release
        if endpoint.endswith('/releases/latest'):
            return self.release
        raise AssertionError(endpoint)

    def test_promotes_only_approved_release_and_names_it_after_tag(self):
        module.highlight(self.manifest, 'owner/repo', self.request)
        self.assertIn(('-f', 'name=v0.1.0-beta56', '-F', 'prerelease=false', '-f', 'make_latest=true'),
                      [args[2:] for _, args in self.calls if args])

    def test_changed_manifest_or_asset_cannot_promote(self):
        self.manifest['version'] = '0.1.0~beta57'
        self.manifest['release_tag'] = 'v0.1.0-beta57'
        with self.assertRaisesRegex(ValueError, 'manifest'):
            module.highlight(self.manifest, 'owner/repo', self.request)
        self.manifest['version'] = '0.1.0~beta56'
        self.manifest['release_tag'] = 'v0.1.0-beta56'
        self.release['assets'][0]['digest'] = 'sha256:' + 'b' * 64
        with self.assertRaisesRegex(ValueError, 'asset'):
            module.highlight(self.manifest, 'owner/repo', self.request)
        self.assertFalse(any(args for _, args in self.calls))

    def test_technical_tag_and_draft_are_rejected(self):
        self.manifest['release_tag'] = 'sources-2026-11-12'
        with self.assertRaisesRegex(ValueError, 'tag'):
            module.highlight(self.manifest, 'owner/repo', self.request)
        self.manifest['release_tag'] = 'v0.1.0-beta56'
        self.release['draft'] = True
        with self.assertRaisesRegex(ValueError, 'published'):
            module.highlight(self.manifest, 'owner/repo', self.request)

    def test_manifest_changed_during_verification_is_rejected(self):
        count = 0
        def changed_request(endpoint, *args):
            nonlocal count
            result = self.request(endpoint, *args)
            if '/contents/' in endpoint:
                count += 1
                if count == 2:
                    return {**result, 'sha': 'new'}
            return result
        with self.assertRaisesRegex(ValueError, 'changed during'):
            module.highlight(self.manifest, 'owner/repo', changed_request)
        self.assertFalse(any(args for _, args in self.calls))


if __name__ == '__main__':
    unittest.main()
