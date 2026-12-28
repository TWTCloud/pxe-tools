"""Real file-transport bootstrap, partial seed, restart and protected local history."""
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

app_dir = os.environ.get("PXE_TEST_APP_DIR")
APP = Path(app_dir) if app_dir else Path(__file__).resolve().parents[2] / "app"
BINARY = os.environ.get("PXE_TEST_RUST_BINARY")
FIXTURE_HASH = "$6$fixture$" + "A" * 86
DEBIAN_MODEL = {
    "name": "123", "distro": "debian", "variant": "debian", "codename": "trixie",
    "admin_user_login": "fixture", "admin_user_fullname": "Fixture",
    "admin_user_pwhash": FIXTURE_HASH,
}
sys.path.insert(0, str(APP))

import worker


class PartialSeed(unittest.TestCase):
    def setUp(self):
        if not BINARY:
            self.assertFalse(os.path.lexists("/etc/pxe-tools/db.conf"),
                             "The PHP fixture requires no installed database configuration")

    def test_create_only_requires_text_name(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            database = root / "fixture.sqlite"
            config = root / "db.conf"
            config.write_text(json.dumps({"driver": "sqlite", "path": str(database)}))
            php_env = {**os.environ, "PXE_DB_DRIVER": "sqlite", "PXE_DB_PATH": str(database)}

            def ingest(payload, create_only=False):
                if BINARY:
                    request = {"preset": payload, "repository_profile": "", "allowed_roles": []}
                    if create_only:
                        request["create_only"] = True
                    command = [BINARY, "--import-preset", config]
                else:
                    request = payload
                    command = ["php", str(APP / "cli/preset-import.php"), "--stdin"]
                    if create_only:
                        command.append("--create-only")
                return subprocess.run(command, input=json.dumps(request), env=php_env,
                                      capture_output=True, text=True, timeout=30)

            def action(result):
                self.assertEqual(result.returncode, 0, result.stderr)
                return json.loads(result.stdout)["action"]

            with closing(sqlite3.connect(database)) as db:
                db.executescript((APP / "db/schema.sqlite.sql").read_text())
                self.assertEqual(action(ingest(DEBIAN_MODEL)), "created")
                original = db.execute("SELECT * FROM presets").fetchall()
                for name in (123, None, [], {}, True):
                    with self.subTest(name=name):
                        rejected = ingest(dict(DEBIAN_MODEL, name=name), create_only=True)
                        self.assertNotEqual(rejected.returncode, 0)
                        self.assertIn("nom du modèle doit être textuel", rejected.stderr)
                        self.assertEqual(db.execute("SELECT * FROM presets").fetchall(), original)
                edited = dict(DEBIAN_MODEL, name=" 123 ", description="new description")
                self.assertEqual(action(ingest(edited, create_only=True)), "preserved")
                self.assertEqual(db.execute("SELECT * FROM presets").fetchall(), original)
                self.assertEqual(action(ingest(edited)), "updated")
                self.assertEqual(db.execute("SELECT id,name,description FROM presets").fetchall(),
                                 [(original[0][0], "123", "new description")])

    def test_resume(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            writer, origin, clone = (root / name for name in ("author", "origin.git", "clone"))
            gitconfig = root / "gitconfig"
            # Git checks the owner of a repository opened by its path, unlike a real remote one.
            gitconfig.write_text(f"[safe]\n\tdirectory = {origin}\n")
            # In the image, another account owns the checkout.
            root.chmod(0o755)
            real_run = subprocess.run

            def git(directory, *args):
                return real_run(["git", "-C", directory, *args], check=True, capture_output=True)

            def commit():
                git(writer, "add", ".")
                git(writer, "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                    "-c", "commit.gpgsign=false", "commit", "-qm", "fixture")

            writer.mkdir()
            git(writer, "init", "-qb", "main")
            folder = writer / ("presets" if BINARY else "host_vars")
            folder.mkdir()
            if BINARY:
                (writer / "play.yml").write_text("[]")
                (writer / "pxe-tools.json").write_text(json.dumps({
                    "schema_version": 1, "name": "fixture", "presets_path": "presets",
                    "paths": ["presets", "play.yml"], "playbooks": {"fixture": "play.yml"},
                }))
            first = dict(DEBIAN_MODEL, name="alpha")
            second = dict(first, name="beta", admin_user_login="")
            for model in (first, second):
                (folder / (model["name"] + ".json")).write_text(json.dumps(model))
            commit()
            git(root, "clone", "--bare", str(writer), str(origin))
            dbfile, config = root / "fixture.sqlite", root / "db.conf"
            config.write_text(json.dumps({"driver":"sqlite", "path":str(dbfile)}))
            with closing(sqlite3.connect(dbfile)) as db:
                db.executescript((APP / "db/schema.sqlite.sql").read_text())
                if BINARY:
                    db.execute("INSERT INTO settings(key,value) VALUES('ansible_repo_profile','pxe-tools.json')")
                db.executemany("INSERT OR REPLACE INTO settings(key,value) VALUES(?,?)", [
                    ("ansible_repo_url", str(origin)), ("ansible_repo_branch", "main"),
                    ("preset_git_enabled", "on"), ("ansible_enabled", "on"),
                ])
                mac = "02:00:00:00:10:01"
                mid = db.execute("INSERT INTO machines(mac,hostname) VALUES(?,'history')",(mac,)).lastrowid
                aid = db.execute("INSERT INTO actions(machine_id,type,status,token) VALUES(?,'install_only','success','fixture')",(mid,)).lastrowid
                db.execute("INSERT INTO machine_events(machine_id,action_id,message) VALUES(?,?,'history')",(mid,aid))
                db.execute("INSERT INTO installations(machine_id,action_id,install_status) VALUES(?,?,'success')",(mid,aid))
                db.execute("INSERT INTO boot_sessions(machine_id,action_id,mac,default_menu,token) VALUES(?,?,?,'local','fixture')",(mid,aid,mac))
                db.commit()

                def history():
                    return [db.execute("SELECT * FROM "+table+" ORDER BY id").fetchall()
                            for table in ("machines","actions","machine_events","installations","boot_sessions")]

                def local_only(cmd, *args, **kwargs):
                    if cmd == ["/usr/lib/pxe-tools/pxe-tools-server","--import-preset","/etc/pxe-tools/db.conf"]:
                        cmd = [BINARY,"--import-preset",config]
                    elif cmd == [sys.executable, worker._WORKSPACE_HELPER]:
                        self.assertEqual(json.loads(kwargs["input"])["workdir"], str(clone))
                    elif cmd[0] != "php" and (cmd[0] != "git" or "push" in cmd):
                        raise AssertionError(f"Unexpected process: {cmd[0]}")
                    return real_run(cmd, *args, **kwargs)

                def queue_seed():
                    if BINARY:
                        worker.rust_worker_step("startup", str(config), str(dbfile))
                    else:
                        worker.bootstrap_ansible_workspace()

                def run_pending():
                    row = db.execute("SELECT id,job_type FROM init_jobs WHERE status='pending'").fetchone()
                    self.assertIsNotNone(row)
                    if BINARY:
                        worker.rust_worker_step("job", str(config), str(dbfile), str(row[0]))
                    else:
                        worker.run_bootstrap_job(dict(id=row[0], job_type=row[1]))
                    return db.execute("SELECT status,message FROM init_jobs WHERE id=?", (row[0],)).fetchone()

                def run_seed():
                    queue_seed()
                    return run_pending()

                original = history()
                env = {
                    "GIT_ALLOW_PROTOCOL": "file", "GIT_CONFIG_GLOBAL": str(gitconfig), "GIT_CONFIG_NOSYSTEM": "1",
                    "PXE_RUST_GUIDED": "1" if BINARY else "0", "PXE_GIT_SSH_KEY": "",
                    "PXE_DB_DRIVER": "sqlite", "PXE_DB_PATH": str(dbfile),
                }
                with patch.dict(os.environ, env), patch.object(worker, "DB_PATH", str(dbfile)), \
                     patch.object(worker, "WORKDIR", str(clone)), patch.object(worker.subprocess, "run", local_only):
                    self.assertFalse(clone.exists())
                    status, message = run_seed()
                    self.assertEqual(status,"failed",message)
                    self.assertIn("1 créé(s)",message)
                    self.assertIn("1 échec(s)",message)
                    self.assertTrue((clone/".git").is_dir())
                    self.assertEqual(db.execute("SELECT value FROM settings WHERE key='presets_seeded'").fetchone(),("pending",))
                    db.execute("UPDATE presets SET description='local edit after first import' WHERE name='alpha'")
                    db.commit()
                    local = db.execute("SELECT * FROM presets WHERE name='alpha'").fetchone()
                    # A pull scheduled before the next startup must use
                    # create-only mode while the marker is still pending.
                    (folder / "alpha.json").write_text(json.dumps(dict(first, name=" alpha ")))
                    (folder / "beta.json").write_text(json.dumps(dict(first, name=123)))
                    commit()
                    git(origin, "fetch", str(writer), "refs/heads/main:refs/heads/main")
                    db.execute("INSERT INTO init_jobs(job_type,status) VALUES('preset:pull_github','pending')")
                    db.commit()
                    status, message = run_pending()
                    self.assertEqual(status, "failed", message)
                    self.assertIn("1 déjà présent(s) conservé(s)", message)
                    self.assertEqual(db.execute("SELECT name FROM presets").fetchall(), [("alpha",)])
                    self.assertEqual(db.execute("SELECT value FROM settings WHERE key='presets_seeded'").fetchone(),
                                     ("pending",))

                    second["admin_user_login"] = first["admin_user_login"]
                    (folder / "beta.json").write_text(json.dumps(second))
                    commit()
                    git(origin, "fetch", str(writer), "refs/heads/main:refs/heads/main")
                    status, message = run_seed()
                    self.assertEqual(status,"success",message)
                    self.assertIn("1 créé(s)",message)
                    self.assertIn("1 déjà présent(s) conservé(s)",message)
                    self.assertEqual(db.execute("SELECT value FROM settings WHERE key='presets_seeded'").fetchone(),("1",))
                    self.assertEqual(db.execute("SELECT * FROM presets WHERE name='alpha'").fetchone(),local)
                    self.assertEqual(db.execute("SELECT name FROM presets ORDER BY name").fetchall(),[("alpha",),("beta",)])
                    self.assertEqual(history(),original)
                    queue_seed()
                    self.assertEqual(db.execute("SELECT count(*) FROM init_jobs").fetchone(), (3,))
                    # A routine synchronization must still see the local edit
                    # when the repository name contains surrounding spaces.
                    (folder / "beta.json").write_text(json.dumps(dict(second, description="remote edit")))
                    commit()
                    git(origin, "fetch", str(writer), "refs/heads/main:refs/heads/main")
                    db.execute("INSERT INTO init_jobs(job_type,status) VALUES('preset:pull_github','pending')")
                    db.commit()
                    status, message = run_pending()
                    self.assertEqual(status, "success", message)
                    self.assertEqual(db.execute("SELECT description FROM presets WHERE name='beta'").fetchone(),
                                     ("remote edit",))
                    self.assertEqual(db.execute("SELECT * FROM presets WHERE name='alpha'").fetchone(), local)

                    # A populated database with no prior seed must never start a recovery.
                    db.execute("DELETE FROM settings WHERE key='presets_seeded'")
                    db.commit()
                    queue_seed()
                    self.assertEqual(db.execute("SELECT count(*) FROM init_jobs").fetchone(), (4,))
                    self.assertEqual(history(),original)


if __name__ == "__main__":
    unittest.main()
