import importlib.util
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('collect_rust_notices', ROOT/'packaging/ci/collect-rust-notices.py')
notices = importlib.util.module_from_spec(spec)
spec.loader.exec_module(notices)


class LockedSource(unittest.TestCase):
    def test_registry_crate_keeps_its_archive_and_checksum(self):
        package = {'name': 'rsa', 'version': '0.10.0',
                   'source': 'registry+https://github.com/rust-lang/crates.io-index'}
        self.assertEqual(notices.locked_source(package, {('rsa', '0.10.0'): 'a' * 64}), {
            'sha256': 'a' * 64,
            'source': 'https://static.crates.io/crates/rsa/rsa-0.10.0.crate',
        })

    def test_git_dependency_is_pinned_by_its_revision(self):
        revision = 'b' * 40
        package = {'name': 'openidconnect', 'version': '4.1.0',
                   'source': f'git+https://github.com/ramosbugs/openidconnect-rs?rev={revision}#{revision}'}
        self.assertEqual(notices.locked_source(package, {}), {
            'revision': revision,
            'source': f'https://github.com/ramosbugs/openidconnect-rs/archive/{revision}.tar.gz',
        })


if __name__ == '__main__':
    unittest.main()
