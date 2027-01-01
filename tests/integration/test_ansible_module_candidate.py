#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the optional package and exercise a real isolated Ansible Vault run."""
from hashlib import sha256
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
VERSION = (ROOT / 'packaging/ci/release-version.txt').read_text().strip()


def run(args, *, env=None, cwd=None):
    return subprocess.run(args, check=True, capture_output=True, text=True, env=env, cwd=cwd).stdout


def main():
    with tempfile.TemporaryDirectory(prefix='pxe-ansible-ci-') as temporary:
        root = Path(temporary)
        package = root / 'module.deb'
        builder = ROOT / 'packaging/native/build-local-ansible-package.py'
        run(['python3', str(builder), str(package), '--release', '--version', VERSION])
        for field, expected in [('Package', 'twt-deploy-ansible'), ('Version', VERSION), ('Architecture', 'all')]:
            assert run(['dpkg-deb', '-f', str(package), field]).strip() == expected
        depends = run(['dpkg-deb', '-f', str(package), 'Depends'])
        for dependency in (f'twt-deploy (>= {VERSION})', 'twt-deploy (<< 0.2~)', 'ansible-core'):
            assert dependency in depends
        contents = run(['dpkg-deb', '-c', str(package)])
        assert './usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf' in contents
        assert run(['dpkg-deb', '-f', package, 'Conflicts']).strip() == 'pxe-tools-applications'
        unpacked = root / 'unpacked'
        run(['dpkg-deb', '-x', package, unpacked])
        payload = unpacked / 'usr/share/pxe-tools/applications'
        manifest = ROOT / 'modules/applications/files.sha256'
        expected = {name: digest for digest, name in
                    (line.split('  ', 1) for line in manifest.read_text().splitlines())}
        actual = {file.relative_to(payload).as_posix(): sha256(file.read_bytes()).hexdigest()
                  for file in payload.rglob('*') if file.is_file()}
        assert actual == expected
        assert all(line.split()[1] == 'root/root' for line in contents.splitlines()
                   if './usr/share/pxe-tools/applications' in line)
        duplicate = subprocess.run(['python3', str(builder), str(package), '--release', '--version', VERSION],
                                   capture_output=True)
        assert duplicate.returncode != 0

        # Exercise pre-install checks without creating or changing host accounts.
        control = root / 'control'
        run(['dpkg-deb', '-e', str(package), str(control)])
        fakebin = root / 'fakebin'
        fakebin.mkdir()
        (fakebin / 'getent').write_text("""#!/bin/sh
case "$1" in
  passwd) echo 'pxe-tools-ansible:x:1234:1234::/var/lib/pxe-tools-ansible/home:/usr/sbin/nologin';;
  group) echo "pxe-tools-ansible:x:${TEST_GROUP_GID}:";;
esac
""")
        (fakebin / 'id').write_text('#!/bin/sh\ncase "$1" in -u|-g) echo 1234;; -G) echo "$TEST_GROUPS";; esac\n')
        for item in fakebin.iterdir():
            item.chmod(0o755)
        for group_gid, groups in [('1234', '1234 27'), ('4567', '1234')]:
            check_env = {'PATH': str(fakebin) + ':/usr/bin:/bin', 'TEST_GROUP_GID': group_gid, 'TEST_GROUPS': groups}
            rejected = subprocess.run([str(control / 'preinst'), 'install'], env=check_env, capture_output=True, text=True)
            assert rejected.returncode != 0 and 'unexpected groups' in rejected.stderr

        vault = root / 'vault.yml'
        password = root / 'password'
        playbook = root / 'playbook.yml'
        result = root / 'result'
        password.write_text('fixture-only-password\n')
        password.chmod(0o600)
        vault.write_text('fixture_secret: fixture-value\n')
        playbook.write_text('''- hosts: localhost
  gather_facts: false
  vars_files: [vault.yml]
  tasks:
    - ansible.builtin.assert:
        that: fixture_secret == "fixture-value"
    - ansible.builtin.copy:
        content: completed
        dest: RESULT_PATH
        mode: "0600"
'''.replace('RESULT_PATH', str(result)))
        env = {'HOME': str(root), 'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8',
               'ANSIBLE_LOCAL_TEMP': str(root / 'ansible-tmp'), 'PYTHONNOUSERSITE': '1'}
        run(['/usr/bin/ansible-vault', 'encrypt', str(vault), '--vault-password-file', str(password)], env=env, cwd=root)
        assert vault.read_text().startswith('$ANSIBLE_VAULT;')
        run(['/usr/bin/ansible-playbook', '-i', 'localhost,', '-c', 'local', str(playbook),
             '--vault-password-file', str(password)], env=env, cwd=root)
        assert result.read_text() == 'completed'
    print('Optional package metadata and isolated Vault playbook verified.')


if __name__ == '__main__':
    main()
