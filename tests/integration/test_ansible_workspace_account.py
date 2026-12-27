#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""The Ansible checkout is read and changed by the account that owns it."""

from contextlib import closing
import json
import os
from pathlib import Path
import pwd
import select
import shlex
import socket
import sqlite3
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "app"))
import worker

RELATIVE = "presets/recette.json"
REAL_RUN = subprocess.run
REAL_POPEN = subprocess.Popen
WATCHED = {"root": None, "writes": []}


def watch(event, arguments):
    """Python opens for writing, creates, renames and removes through these events."""
    if WATCHED["root"] is None or event not in {"open", "os.mkdir", "os.remove", "os.rename", "os.chmod", "os.chown"}:
        return
    if event == "open" and not (arguments[2] or 0) & (os.O_WRONLY | os.O_RDWR):
        return
    if str(arguments[0]).startswith(WATCHED["root"]):
        WATCHED["writes"].append((event, arguments[0]))


sys.addaudithook(watch)


def git(directory, *args):
    return REAL_RUN(["git", "-c", "safe.directory=*", "-c", "user.name=Fixture",
                     "-c", "user.email=fixture@example.invalid", "-C", str(directory), *args],
                    check=True, capture_output=True).stdout


class WorkspaceAccount(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="pxe-workspace-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.root.chmod(0o755)
        seed = self.root / "seed"
        (seed / "playbooks").mkdir(parents=True)
        (seed / "presets").mkdir()
        (seed / "playbooks/base.yml").write_text("---\n[]\n")
        (seed / "outside.txt").write_text("outside the profile\n")
        (seed / RELATIVE).write_text(json.dumps({"name": "Recette", "description": "initial"}))
        (seed / "profile.json").write_text(json.dumps({
            "schema_version": 1, "name": "Fixture", "paths": ["presets", "playbooks"],
            "presets_path": "presets", "playbooks": {"base": "playbooks/base.yml"},
        }))
        git(self.root, "init", "-q", "-b", "main", str(seed))
        git(seed, "add", ".")
        git(seed, "commit", "-qm", "Fixture")
        self.origin = self.root / "origin.git"
        git(self.root, "clone", "-q", "--bare", str(seed), str(self.origin))
        git(self.origin, "config", "uploadpack.allowFilter", "true")
        self.checkout = self.root / "account/checkout"
        self.checkout.parent.mkdir()
        self.database = self.root / "fixture.sqlite"
        with self.connect() as db, db:
            db.executescript((ROOT / "app/db/schema.sqlite.sql").read_text())
            db.executemany("INSERT OR REPLACE INTO settings(key,value) VALUES (?,?)", [
                ("ansible_repo_url", str(self.origin)), ("ansible_repo_branch", "main"),
                ("ansible_repo_profile", "profile.json"), ("preset_git_enabled", "on"),
                ("ansible_enabled", "on"), ("presets_seeded", "1"),
            ])
            self.preset = db.execute(
                "INSERT INTO presets(name,description,distro,codename,admin_user_login,admin_user_pwhash) "
                "VALUES ('Recette','modifié','debian','trixie','fixture',?)", ("$6$fixture$" + "a" * 86,)).lastrowid
        for patcher in (
            patch.object(worker, "DB_PATH", str(self.database)),
            patch.object(worker, "WORKDIR", str(self.checkout)),
            patch.dict(os.environ, {
                "GIT_ALLOW_PROTOCOL": "file:ssh", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
                "PXE_DB_DRIVER": "sqlite", "PXE_DB_PATH": str(self.database), "PXE_RUST_GUIDED": "1",
                "PXE_GIT_SSH_KEY": "",
            }),
        ):
            patcher.start()
            self.addCleanup(patcher.stop)

    def connect(self):
        return closing(sqlite3.connect(self.database))

    def setting(self, key, value):
        with self.connect() as db, db:
            db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES (?,?)", (key, value))

    def job(self, handler, kind):
        with self.connect() as db, db:
            job = db.execute("INSERT INTO init_jobs(job_type) VALUES (?)", (kind,)).lastrowid
        handler({"id": job, "job_type": kind})
        with self.connect() as db:
            return db.execute("SELECT status,message,log FROM init_jobs WHERE id=?", (job,)).fetchone()

    def exercise(self):
        """Clone, status, publication, update and removal: everything done in the checkout."""
        worker.bootstrap_ansible_workspace()
        self.assertTrue((self.checkout / ".git").is_dir())
        self.assertEqual(worker._repository_playbook("base"), "playbooks/base.yml")
        result = self.job(worker.run_preset_push_github, f"preset:push_github:{self.preset}")
        self.assertEqual(result[0], "success", result)
        self.assertEqual(json.loads(git(self.origin, "show", "main:" + RELATIVE))["description"], "modifié")
        self.assertEqual(self.job(worker.run_ansible_repo_pull_job, "ansible:repo_pull")[0], "success")
        result = self.job(worker.run_preset_delete_github, "preset:delete_github:recette")
        self.assertEqual(result[0], "success", result)
        self.assertEqual(git(self.origin, "ls-tree", "-r", "main", "--", "presets"), b"")

    def test_account_runs_every_command(self):
        """Without root: the identity requested for each process, and no write by the worker itself."""
        account = {"user": 4242, "group": 4242, "extra_groups": []}
        foreign = []

        def spawn(real):
            def call(command, *args, **options):
                asked = {key: options.pop(key, None) for key in account}
                about = [str(part) for part in command] + [str(options.get("cwd")), str(options.get("input"))]
                if any(str(self.checkout) in part for part in about) and asked != account:
                    foreign.append(command[:6])
                return real(command, *args, **options)
            return call

        WATCHED.update(root=str(self.checkout), writes=[])
        self.addCleanup(WATCHED.update, root=None)
        with patch.object(worker.os, "geteuid", return_value=0), \
                patch.object(worker.pwd, "getpwnam", return_value=SimpleNamespace(
                    pw_uid=4242, pw_gid=4242, pw_dir=str(self.root))), \
                patch.object(worker.grp, "getgrnam", return_value=SimpleNamespace(gr_gid=4242)), \
                patch.object(worker.os, "getgrouplist", return_value=[4242]), \
                patch.object(worker.os, "fchown"), patch.object(worker.os, "chown"), \
                patch.object(worker, "_mount_points", return_value=set()), patch.object(worker, "_require_owner"), \
                patch.object(worker.subprocess, "run", spawn(REAL_RUN)):
            self.exercise()
        self.assertEqual(foreign, [])
        self.assertEqual(WATCHED["writes"], [])

    @unittest.skipUnless(os.geteuid() == 0, "needs root to use a second account")
    def test_checkout_belongs_to_the_account(self):
        """An installation cloned by root is handed over, then stays with its account."""
        try:
            account = pwd.getpwnam("ansible")
        except KeyError:
            REAL_RUN(["useradd", "--system", "--user-group", "--no-create-home", "ansible"], check=True)
            # The next tests of this container expect no such account.
            self.addCleanup(REAL_RUN, ["userdel", "ansible"], check=True)
            account = pwd.getpwnam("ansible")
        os.chown(self.checkout.parent, account.pw_uid, account.pw_gid)
        kept = self.root / "kept"
        kept.write_text("root\n")
        git(self.root, "clone", "-q", "--no-hardlinks", str(self.origin), str(self.checkout))
        # Git checks the owner of a repository opened by its path, unlike a real remote one.
        configuration = self.root / "gitconfig"
        configuration.write_text(f"[safe]\n\tdirectory = {self.origin}\n")
        os.environ["GIT_CONFIG_GLOBAL"] = str(configuration)
        (self.checkout / "local-link").symlink_to(kept)
        os.link(kept, self.checkout / "local-file")
        private = self.checkout / "local-private"
        private.write_text("root\n")
        private.chmod(0o600)
        result = self.job(worker.run_ansible_repo_pull_job, "ansible:repo_pull")
        self.assertEqual(result[0], "failed")
        self.assertIn("local-private", str(result))
        private.chmod(0o640)
        self.assertEqual(private.stat().st_uid, 0)
        os.chown(private, 0, account.pw_gid)
        self.exercise()
        others = {path.name for path in self.checkout.rglob("*") if path.lstat().st_uid != account.pw_uid}
        self.assertEqual(others, {"local-link", "local-file", "local-private"})
        self.assertEqual((kept.stat().st_uid, kept.read_text()), (0, "root\n"))

    def test_ssh_access_stays_with_the_worker(self):
        """The account reads the configured repository without receiving the deployment key."""
        calls = self.root / "calls"
        (self.root / "bin").mkdir()
        transport = self.root / "bin/ssh"
        transport.write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> {shlex.quote(str(calls))}\n'
                             'for last; do :; done\nexec sh -c "$last"\n')
        transport.chmod(0o755)
        url = f"ssh://git@git.example.invalid:2222{self.origin}"
        self.setting("ansible_repo_url", url)
        with patch.object(worker, "_git_ssh_cmd", return_value=shlex.quote(str(transport))), \
                patch.dict(os.environ, {"PXE_GIT_SSH_KEY": str(transport)}):
            environments = []

            def run(command, *args, **options):
                if str(self.checkout) in str(options.get("input")):
                    environments.append(options["env"])
                return REAL_RUN(command, *args, **options)

            with patch.object(worker.subprocess, "run", run):
                self.exercise()
            self.assertTrue(environments)
            for environment in environments:
                self.assertNotIn("PXE_GIT_SSH_KEY", environment)
                self.assertNotIn(str(transport), environment.values())
            self.assertIn("-p 2222 git@git.example.invalid", calls.read_text())

            other = self.root / "other.git"
            git(self.root, "clone", "-q", "--bare", str(self.origin), str(other))
            before = calls.read_text()
            git(self.checkout, "remote", "set-url", "origin", f"ssh://git@git.example.invalid:2222{other}")
            with self.assertRaises(ValueError):
                worker._workspace("pull", branch="main", profile_path="profile.json")
            self.assertEqual(calls.read_text(), before)

    def test_silent_operation_is_abandoned(self):
        worker.bootstrap_ansible_workspace()
        silent = self.root / "silent.py"
        silent.write_text("import time\ntime.sleep(60)\n")
        with patch.object(worker, "_WORKSPACE_HELPER", str(silent)), patch.object(worker, "_WORKSPACE_DELAY", 0.5), \
                self.assertRaisesRegex(ValueError, "à temps"):
            worker._workspace("head")

    def test_ssh_access_survives_silent_connections_and_ends_with_the_operation(self):
        url = "ssh://git@git.example.invalid/fixture.git"
        with patch.object(worker, "_git_ssh_cmd", return_value="sh -c 'exec sleep 60'"):
            with worker._ssh_access(url, {}) as access, patch.dict(os.environ, access):
                silent = []
                for _ in range(8):
                    connection = socket.socket(socket.AF_UNIX)
                    self.addCleanup(connection.close)
                    connection.connect(access["PXE_GIT_SSH_SOCKET"])
                    silent.append(connection)
                asked = REAL_POPEN([sys.executable, worker._WORKSPACE_HELPER, "--ssh", "git@git.example.invalid",
                                    "git-upload-pack '/fixture.git'"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
                self.addCleanup(asked.communicate)
                self.addCleanup(asked.kill)
                self.assertEqual(select.select([asked.stdout], [], [], 7), ([], [], []))
                self.assertIsNone(asked.poll())
            # The transport was running: only the end of the operation could stop it.
            self.assertNotEqual(asked.wait(5), 128)

    def test_checkout_of_a_third_account_is_explained(self):
        worker.bootstrap_ansible_workspace()
        account = SimpleNamespace(pw_uid=os.getuid() + 1, pw_gid=os.getgid(), pw_dir=str(self.root))
        with patch.object(worker.os, "geteuid", return_value=0), \
                patch.object(worker, "ansible_execution_identity", return_value=(account.pw_uid, account.pw_gid, {})), \
                patch.object(worker, "_hand_over_workspace"), \
                patch.object(worker.pwd, "getpwnam", return_value=account), \
                self.assertRaisesRegex(ValueError, "chown -R"):
            worker._workspace("pull", branch="main", profile_path="profile.json")

    def test_publication_token_is_not_an_argument(self):
        self.setting("github_push_token", "sealed")
        commands = []

        def run(command, *args, **options):
            commands.append((command, options.get("env") or {}))
            if "remote.origin.url" in command:
                command = [*command[:-1], str(self.origin)]
            if "push" in command:
                return subprocess.CompletedProcess(command, 0, "", "")
            return REAL_RUN(command, *args, **options)

        worker.bootstrap_ansible_workspace()
        git(self.checkout, "commit", "--allow-empty", "-qm", "Local")
        git(self.checkout, "remote", "set-url", "origin", "git@github.com:owner/repo.git")
        self.setting("ansible_repo_url", "git@github.com:owner/repo.git")
        with patch.dict(sys.modules, {"crypto": SimpleNamespace(decrypt=lambda _: "clear-token")}), \
                patch.object(worker.subprocess, "run", run):
            worker._push_preset_repository([])
        pushed = [(command, env) for command, env in commands if "push" in command]
        self.assertEqual(len(pushed), 1)
        self.assertIn("https://github.com/owner/repo.git", pushed[0][0])
        self.assertEqual(pushed[0][1]["PXE_GIT_PUSH_TOKEN"], "clear-token")
        for command, _ in commands:
            self.assertNotIn("clear-token", " ".join(map(str, command)))


if __name__ == "__main__":
    unittest.main()
