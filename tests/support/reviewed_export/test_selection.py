"""No push, server, sockets or Ansible. Run with python3 -B .../test_selection.py."""
from concurrent.futures import ThreadPoolExecutor
from html.parser import HTMLParser
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from candidate import FIELDS, PATH, PLAY, PROFILE
from selection import Budget, DEPS, GIT_ENV, Refused, Selection, selector


class Form(HTMLParser):
    def __init__(self):
        super().__init__()
        self.disabled = None

    def handle_starttag(self, tag, attrs):
        if tag == "button":
            self.disabled = "disabled" in dict(attrs)


class Fixture:
    def __init__(self, path, source):
        self.bare = path
        self.root = path.with_suffix("")
        self.root.mkdir()
        self.command("init", "--quiet", "-b", "main")
        if source != "dependencies":
            model = dict.fromkeys(FIELDS, "fixture")
            model.update(name="Recette fictive", distro="debian", ansible_role="base")
            self.write(PATH, model)
            self.write(PROFILE, {"playbooks": {"base": PLAY}, "source": source})
        if source != "Infra":
            for entry, content in zip(DEPS, (
                {"roles": ["base"]}, {"dependencies": ["smartd"]},
                {"marker": "base-A"}, {"marker": "smartd-A"}, {"ansible.posix": "2.2.0"},
            ), strict=True):
                self.write(entry, content)
        self.head = self.commit()

    def command(self, *args):
        return subprocess.check_output(["git", "-C", str(self.root), *args], env=GIT_ENV).decode().strip()

    def write(self, name, data):
        file = self.root / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(json.dumps(data))

    def commit(self):
        self.command("add", ".")
        self.command("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                     "commit", "-qm", "Synthetic selection")
        # A local bare clone supplies the branch; fixture updates use a fresh clone only.
        if self.bare.exists():
            self.bare.rename(self.bare.with_name(self.bare.name + "-old-" + self.command("rev-parse", "HEAD")[:12]))
        self.command("clone", "--quiet", "--bare", ".", str(self.bare))
        return self.command("rev-parse", "HEAD")


class Contract(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.sqlite = self.root / "fixture.sqlite"

    def fixtures(self, split=False):
        config = Fixture(self.root / "config.git", "Infra" if split else "Config")
        infra = Fixture(self.root / "infra.git", "dependencies") if split else None
        return Selection(self.sqlite, self.root, config.bare, infra.bare if infra else None), config, infra

    @staticmethod
    def rendered(view):
        page = selector(view)
        parser = Form()
        parser.feed(page)
        return page, parser.disabled

    def test_config_stable_then_worker_ignores_branch_movement(self):
        selection, config, _ = self.fixtures()
        view = selection.open()
        page, disabled = self.rendered(view)
        self.assertIn(config.head, page)
        self.assertFalse(disabled)
        self.assertEqual(len(view["snapshot"]["files"]), 7)
        outcome, job = selection.confirm(view["id"])
        self.assertEqual(outcome, "validé")
        config.write(DEPS[2], {"marker": "base-B"})
        moved = config.commit()
        self.assertNotEqual(config.head, moved)
        with patch.object(Budget, "git", side_effect=AssertionError("Worker must not read Git")):
            result = selection.run(job)
            self.assertEqual(selection.run(job), result)
        self.assertEqual(result["markers"], ["base-A", "smartd-A"])
        self.assertEqual(result["revisions"]["Config"]["commit"], config.head)

    def test_changed_branch_invalidates_and_requires_reload(self):
        selection, config, _ = self.fixtures()
        old = selection.open()
        config.write(DEPS[2], {"marker": "base-B"})
        moved = config.commit()
        self.assertEqual(selection.confirm(old["id"]), ("relire", None))
        self.assertEqual(selection.confirm(old["id"]), ("relire", None))
        new = selection.open()
        self.assertIn(moved, selector(new))
        status, job = selection.confirm(new["id"])
        self.assertEqual(status, "validé")
        self.assertEqual(selection.run(job)["markers"], ["base-B", "smartd-A"])

    def test_unavailable_shows_dated_copy_disabled_and_refuses_post(self):
        selection, config, _ = self.fixtures()
        current = selection.open()
        config.bare.rename(self.root / "paused")
        stale = selection.open()
        page, disabled = self.rendered(stale)
        self.assertTrue(disabled)
        self.assertIn("copie datée", page)
        self.assertIn(current["seen"], page)
        self.assertIn(config.head, page)
        self.assertEqual(selection.confirm(current["id"]), ("indisponible", None))
        self.assertEqual(Selection(self.root / "cold.sqlite", self.root, config.bare).open()["state"], "indisponible")
        with selection.db() as db:
            self.assertEqual(db.execute("SELECT count(*) FROM jobs").fetchone()[0], 0)

    def test_infra_revision_changes_independently_and_two_commits_pin_execution(self):
        selection, config, infra = self.fixtures(split=True)
        old = selection.open()
        self.assertIn(config.head, selector(old))
        self.assertIn(infra.head, selector(old))
        infra.write(DEPS[2], {"marker": "base-B"})
        changed_infra = infra.commit()
        self.assertEqual(selection.confirm(old["id"]), ("relire", None))
        new = selection.open()
        self.assertEqual(new["snapshot"]["revisions"]["Config"]["commit"], config.head)
        self.assertEqual(new["snapshot"]["revisions"]["Infra"]["commit"], changed_infra)
        _, job = selection.confirm(new["id"])
        config.bare.rename(self.root / "config-offline")
        infra.bare.rename(self.root / "infra-offline")
        outcome = selection.run(job)
        self.assertEqual(set(outcome["revisions"]), {"Config", "Infra"})
        self.assertEqual(outcome["revisions"]["Infra"]["commit"], changed_infra)
        self.assertEqual(outcome["markers"], ["base-B", "smartd-A"])

    def test_local_mode_never_uses_git(self):
        selection = Selection(self.sqlite, self.root)
        with patch.object(Budget, "git", side_effect=AssertionError("Local mode must not read Git")):
            view = selection.open()
            self.assertIn("Modèle local fictif", selector(view))
            status, job = selection.confirm(view["id"])
            self.assertEqual(status, "validé")
            self.assertEqual(selection.run(job), {"revisions": {}, "markers": ["local"]})

    def test_bound_and_concurrent_confirmations(self):
        selection, _, _ = self.fixtures()
        view = selection.open()
        with patch("selection.subprocess.run", side_effect=subprocess.TimeoutExpired("git", 2)) as run:
            self.assertEqual(selection.open()["state"], "copie datée")
            self.assertEqual(selection.confirm(view["id"]), ("indisponible", None))
            self.assertTrue(all(0 < call.kwargs["timeout"] <= 2 for call in run.call_args_list))
        with ThreadPoolExecutor(2) as pool:
            outcomes = list(pool.map(selection.confirm, [view["id"]] * 2))
        self.assertEqual(outcomes[0], outcomes[1])
        self.assertEqual(outcomes[0][0], "validé")
        with selection.db() as db:
            self.assertEqual(db.execute("SELECT count(*) FROM jobs").fetchone()[0], 1)

    def test_move_during_confirmation_and_malformed_closure(self):
        selection, config, _ = self.fixtures()
        view = selection.open()
        head = Budget.head
        reads = 0

        def change_on_final_read(budget, origin):
            nonlocal reads
            reads += 1
            if reads == 2:
                config.write(DEPS[2], {"marker": "base-B"})
                config.commit()
            return head(budget, origin)

        with patch.object(Budget, "head", change_on_final_read):
            self.assertEqual(selection.confirm(view["id"]), ("relire", None))
        config.write(DEPS[1], {"dependencies": ["elsewhere"]})
        config.commit()
        self.assertEqual(selection.open()["state"], "à relire")
        with self.assertRaises(Refused):
            selection.run(1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
