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

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "rust/target/debug/pxe-tools-rust"
FIXTURE_HASH = "$6$fixture$" + "A" * 86
sys.path.insert(0, str(ROOT / "app"))

import worker


class PartialSeed(unittest.TestCase):
    def test_create_only_requires_text_name(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            database = root / "fixture.sqlite"
            config = root / "db.conf"
            config.write_text(json.dumps({"driver": "sqlite", "path": str(database)}))
            model = dict(name="123", distro="ubuntu", variant="netboot", version_full="24.04",
                         admin_user_login="fixture", admin_user_pwhash=FIXTURE_HASH)

            def ingest(payload, create_only=False):
                request = {"preset": payload, "repository_profile": "", "allowed_roles": []}
                if create_only:
                    request["create_only"] = True
                return subprocess.run([BINARY, "--import-preset", config], input=json.dumps(request),
                                      capture_output=True, text=True)

            with closing(sqlite3.connect(database)) as db:
                db.executescript((ROOT / "app/db/schema.sqlite.sql").read_text())
                self.assertEqual(json.loads(ingest(model).stdout)["action"], "created")
                original = db.execute("SELECT * FROM presets").fetchall()
                payload = dict(model, name=123, description="new description")
                rejected = ingest(payload, create_only=True)
                self.assertNotEqual(rejected.returncode, 0)
                self.assertIn("nom du modèle doit être textuel", rejected.stderr)
                self.assertEqual(db.execute("SELECT * FROM presets").fetchall(), original)
                self.assertEqual(json.loads(ingest(payload).stdout)["action"], "updated")
                self.assertEqual(db.execute("SELECT name,description FROM presets").fetchall(),
                                 [("123", "new description")])

    def test_resume(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            writer, origin, clone = (root / name for name in ("author", "origin.git", "clone"))
            real_run = subprocess.run

            def git(directory, *args):
                return real_run(["git", "-C", directory, *args], check=True, capture_output=True)

            def commit():
                git(writer, "add", ".")
                git(writer, "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                    "-c", "commit.gpgsign=false", "commit", "-qm", "fixture")

            writer.mkdir()
            git(writer, "init", "-qb", "main")
            (writer / "presets").mkdir()
            (writer / "play.yml").write_text("[]")
            (writer / "pxe-tools.json").write_text(json.dumps({
                "schema_version":1,"name":"fixture","presets_path":"presets",
                "paths":["presets","play.yml"],"playbooks":{"fixture":"play.yml"}}))
            first = dict(name="alpha", distro="ubuntu", variant="netboot", version_full="24.04",
                         admin_user_login="fixture", admin_user_pwhash=FIXTURE_HASH)
            second = dict(first, name="beta", admin_user_pwhash="invalid-fixture")
            for model in (first, second):
                (writer / "presets" / (model["name"] + ".json")).write_text(json.dumps(model))
            commit()
            git(root, "clone", "--bare", str(writer), str(origin))
            dbfile, config = root / "fixture.sqlite", root / "db.conf"
            config.write_text(json.dumps({"driver":"sqlite", "path":str(dbfile)}))
            with closing(sqlite3.connect(dbfile)) as db:
                db.executescript((ROOT / "app/db/schema.sqlite.sql").read_text())
                db.execute("INSERT INTO settings(key,value) VALUES('ansible_repo_profile','pxe-tools.json')")
                db.executemany("INSERT OR REPLACE INTO settings(key,value) VALUES(?,?)", [
                    ("ansible_repo_url",str(origin)),("ansible_repo_branch","main"),("preset_git_enabled","on")])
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
                    if cmd == ["/usr/lib/pxe-tools/pxe-tools-rust","--import-preset","/etc/pxe-tools/db.conf"]:
                        cmd = [BINARY,"--import-preset",config]
                    elif cmd[0] != "git" or "push" in cmd:
                        raise AssertionError("unexpected process")
                    return real_run(cmd,*args,**kwargs)

                def run_seed():
                    worker.bootstrap_ansible_workspace()
                    row = db.execute("SELECT id,job_type FROM init_jobs WHERE status='pending'").fetchone()
                    self.assertIsNotNone(row)
                    worker.run_preset_pull_github(dict(id=row[0],job_type=row[1]))
                    return db.execute("SELECT status,message FROM init_jobs WHERE id=?", (row[0],)).fetchone()

                original = history()
                with patch.dict(os.environ, {"GIT_ALLOW_PROTOCOL":"file","PXE_RUST_GUIDED":"1",
                                             "PXE_GIT_SSH_KEY":""}), patch.object(worker,"DB_PATH",str(dbfile)), \
                     patch.object(worker,"WORKDIR",str(clone)), patch.object(worker.subprocess,"run",local_only):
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
                    second["admin_user_pwhash"] = FIXTURE_HASH
                    (writer/"presets/beta.json").write_text(json.dumps(second))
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
                    worker.bootstrap_ansible_workspace()
                    self.assertEqual(db.execute("SELECT count(*) FROM init_jobs").fetchone(),(2,))
                    # A populated database with no prior seed must never start a recovery.
                    db.execute("DELETE FROM settings WHERE key='presets_seeded'")
                    db.commit()
                    worker.bootstrap_ansible_workspace()
                    self.assertEqual(db.execute("SELECT count(*) FROM init_jobs").fetchone(),(2,))
                    self.assertEqual(history(),original)


if __name__ == "__main__":
    unittest.main()
