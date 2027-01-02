#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Verify startup update discovery without a package install or a registry connection."""

from contextlib import closing
import importlib.util
import hashlib
import io
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch
from urllib.error import HTTPError


ROOT = Path(__file__).resolve().parents[2]


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


docker = load("docker_update", "docker/worker/scripts/docker-update.py")
apt = load("apt_console_update", "packaging/native/apt-console-update.py")


class StartupUpdates(unittest.TestCase):
    def test_prefers_renamed_payloads_over_installed_transition_packages(self):
        names = {"pxe-tools": "1.0", "twt-deploy": "1.1",
                 "pxe-tools-ansible": "1.0", "twt-deploy-ansible": "1.1", apt.KEYRING_PACKAGE: "1.1"}
        def query(command, **_):
            return subprocess.CompletedProcess(command, 0, "installed\t" + names[command[-1]])
        with patch.object(apt.subprocess, "run", side_effect=query):
            self.assertEqual(apt.Apt.installed(), {"twt-deploy": "1.1", "twt-deploy-ansible": "1.1", apt.KEYRING_PACKAGE: "1.1"})

    def test_recovers_beta71_exchange_from_saved_plan(self):
        for complete in (False, True):
            with self.subTest(complete=complete), closing(sqlite3.connect(":memory:")) as db:
                approved = {"pxe-tools": "1.0", "pxe-tools-ansible": "1.0"}
                installed = {"twt-deploy": "1.0", "twt-deploy-ansible": "1.0"}
                if complete:
                    installed.update(approved)
                def query(command, **_):
                    version = installed.get(command[-1])
                    return subprocess.CompletedProcess(command, 0 if version else 1,
                                                       "installed\t" + version if version else "")
                db.execute("CREATE TABLE settings(key,value)")
                db.execute("INSERT INTO settings VALUES(?, ?)", (apt.KEY, json.dumps({
                    "phase": "installing", "candidates": approved
                })))
                db.commit()
                with patch.object(apt.subprocess, "run", side_effect=query):
                    apt.process(db, None, None, recover=True)
                state = apt.get_state(db)
                self.assertEqual(state["phase"], "installed" if complete else "failed")
                self.assertEqual(state["installed"], installed)

    def test_docker_offers_published_index_for_this_architecture(self):
        requests = []

        def registry(path, headers=None):
            requests.append(path)
            if path.startswith("/token?"):
                return {"token": "public-fixture-token"}, None
            self.assertEqual(headers["Authorization"], "Bearer public-fixture-token")
            if "/tags/list" in path:
                page = (["v0.1.0-beta99-amd64", "v0.1.0-beta9", "v0.1.0-beta10"]
                        if "&last=" not in path else ["v0.1.0-beta11", "v0.1.0-beta12"])
                return {"name": docker.IMAGE, "tags": page}, None if "&last=" in path else "next"
            if path.endswith("beta12"):
                raise HTTPError(path, 404, "removed", None, None)
            arch = "amd64" if path.endswith("beta10") else "arm64"
            return {"mediaType": docker.INDEX_TYPES[0],
                    "manifests": [{"platform": {"os": "linux", "architecture": arch}}]}, None

        self.assertEqual(docker.discover("v0.1.0-beta9", "amd64", registry), "v0.1.0-beta10")
        self.assertEqual(docker.discover("v0.1.0-beta9", "arm64", registry), "v0.1.0-beta11")
        self.assertFalse(any(path.endswith("beta99-amd64") for path in requests))

    def test_docker_stable_does_not_offer_betas(self):
        def registry(path, headers=None):
            if path.startswith("/token?"):
                return {"token": "fixture"}, None
            self.assertIn("/tags/list", path)
            return {"name": docker.IMAGE, "tags": ["v0.2.0-beta1", "v0.1.0"]}, None

        self.assertIsNone(docker.discover("v0.1.0", "amd64", registry))

    def test_apt_probe_reads_only_pxe_candidate_before_database_creation(self):
        fake = apt.Apt
        with (
            patch.object(apt, "official_source", return_value=("stable", ("arm64",), apt.KEYRING)),
            patch.object(apt, "Apt", autospec=True) as adapter,
            patch("builtins.print") as output,
        ):
            sources = []
            def open_source(source, lists, *, standalone):
                sources.append(source.read_text())
                return instance

            instance = adapter.return_value
            adapter.side_effect = open_source
            adapter.installed.return_value = {"pxe-tools": "0.1.0~beta55"}
            instance.candidates.return_value = {"pxe-tools": "0.1.0~beta56"}
            apt.probe_available()
            source, lists = adapter.call_args.args
            self.assertEqual(source.parent, lists.parent)
            self.assertIn("Suites: stable\n", sources[0])
            self.assertTrue(re.fullmatch(r"pxe-apt-startup-.+", lists.parent.name))
            self.assertEqual(adapter.call_args.kwargs, {"standalone": True})
            adapter.return_value.candidates.assert_called_once_with({"pxe-tools": "0.1.0~beta55"}, timeout=18)
            adapter.return_value.install.assert_not_called()
            self.assertIn("0.1.0~beta56", output.call_args.args[0])
        self.assertIs(apt.Apt, fake)

    def test_selected_channel_builds_a_source_from_trusted_constants(self):
        recognized = ("stable", ("arm64",), apt.CHANNEL_KEYRINGS["stable"])
        with (tempfile.TemporaryDirectory() as work, patch.object(apt, "official_source", return_value=recognized),
              patch.object(apt, "trusted_file", return_value=True) as trusted):
            root = Path(work)
            with self.assertRaises(ValueError):
                apt.configured_apt("stable test", root)
            self.assertFalse((root / "pxe-tools.sources").exists())
            apt.configured_apt("test", root)
            self.assertEqual((root / "pxe-tools.sources").read_text(),
                             f"Types: deb\nURIs: {apt.REPOSITORY}\nSuites: test\n"
                             f"Components: main\nArchitectures: arm64\nSigned-By: {apt.CHANNEL_KEYRINGS['test']}\n")
            trusted.return_value = False
            self.assertIsNone(apt.configured_apt("test", root))

    def test_apt_refuses_to_open_a_source_for_an_offer_from_the_other_channel(self):
        with sqlite3.connect(":memory:") as db:
            db.execute("CREATE TABLE settings(key,value)")
            db.execute("INSERT INTO settings VALUES(?, ?)", (apt.KEY, """
                {"phase":"install_queued", "channel":"stable", "candidate_channel":"test",
                 "candidates":{"pxe-tools":"0.1.0~beta72"}}
            """))
            db.commit()
            with patch.object(apt, "configured_apt") as source:
                apt.process(db, source, None)
            source.assert_not_called()
            self.assertEqual(apt.get_state(db)["phase"], "changed")
            self.assertEqual(apt.get_state(db)["candidates"], {})


OFFICIAL = f"Types: deb\nURIs: {apt.REPOSITORY}\nSuites: %s\nComponents: main\nArchitectures: amd64\nSigned-By: %s\n"
CORE = "0.1.0~beta71"
NEWER = "0.1.0~beta72"


CATALOGUE_TABLE = re.search(r"CREATE TABLE IF NOT EXISTS application_catalogue \(.*?\);",
                            (ROOT / "app/db/schema.sqlite.sql").read_text(), re.S)[0]
MODULE = ROOT / "modules/applications"


class SignedCatalogue(unittest.TestCase):
    """The catalogue read from a newer module package, which is never installed."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.archive = Path(directory.name) / "module.tar"
        popen = subprocess.Popen
        for target, name, value in (
            # Only the unpacking by dpkg is replaced: the archive content is read for real.
            (apt.subprocess, "Popen", lambda command, **options: popen(["/bin/cat", command[-1]], **options)),
            (apt, "APPLICATIONS", MODULE),
        ):
            patcher = patch.object(target, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.execute(CATALOGUE_TABLE)
        self.files = {str(path.relative_to(MODULE)): path.read_text()
                      for path in MODULE.rglob("*") if path.is_file() and "__pycache__" not in path.parts}

    def pack(self, files, links=()):
        prefix = "./" + str(MODULE.relative_to("/"))
        with tarfile.open(self.archive, "w") as archive:
            for name, text in files.items():
                entry = tarfile.TarInfo(f"{prefix}/{name}")
                data = text.encode()
                entry.size = len(data)
                archive.addfile(entry, io.BytesIO(data))
            for name in links:
                entry = tarfile.TarInfo(f"{prefix}/{name}")
                entry.type, entry.linkname = tarfile.SYMTYPE, "/etc/passwd"
                archive.addfile(entry)

    def refresh(self, version="0.1.0~beta99", failure=None):
        class Channel:
            @staticmethod
            def catalogue(_package, _version):
                if failure:
                    raise failure
                return apt.read_catalogue(self.archive)

        with patch("sys.stderr", io.StringIO()):
            apt.refresh_catalogue(self.db, Channel, {"twt-deploy-ansible": "0.1.0~beta77"},
                                  {"twt-deploy-ansible": version} if version else {})
        return self.db.execute("SELECT version,digest,files_json,refused_at IS NOT NULL FROM application_catalogue").fetchone()

    def test_only_catalogue_files_of_a_newer_module_are_kept(self):
        self.pack(self.files)
        version, digest, text, refused = self.refresh()
        self.assertEqual((version, refused), ("0.1.0~beta99", 0))
        self.assertEqual(digest, hashlib.sha256(text.encode()).hexdigest())
        files = json.loads(text)
        self.assertEqual(files, {name: text for name, text in self.files.items() if name.startswith("catalogue/")})
        self.assertNotIn("common/manage.py", files)
        # Once this module is installed, its own catalogue takes over.
        self.assertEqual(self.refresh(version=None), (None, None, None, 0))

    def test_an_adapter_for_a_newer_engine_waits_for_the_module(self):
        schema = json.loads(self.files["application.schema.json"])
        for contract in (None, schema["x-contract"] + 1):
            self.pack({**self.files, "application.schema.json": json.dumps({**schema, "x-contract": contract})})
            self.assertEqual(self.refresh(version=f"0.1.0~beta{contract or 98}"),
                             (f"0.1.0~beta{contract or 98}", None, None, 0))

    def test_a_refused_catalogue_leaves_the_previous_one_in_place(self):
        self.pack(self.files)
        before = self.refresh(version="0.1.0~beta98")[:3]
        manifest = "catalogue/umami/application.json"
        unpinned = json.loads(self.files[manifest])
        unpinned["images"]["db"] = "postgres:latest"
        wrong = {
            "unexpected file": ({**self.files, "catalogue/umami/hooks/run.sh": "id"}, ()),
            "symbolic link": (self.files, ("catalogue/umami/support/lien",)),
            "image without digest": ({**self.files, manifest: json.dumps(unpinned)}, ()),
            "another application": ({**self.files, manifest: self.files["catalogue/gitea/application.json"]}, ()),
            "unreadable adapter": ({**self.files, "catalogue/umami/adapter.py": "def ("}, ()),
            "missing adapter": ({name: text for name, text in self.files.items() if name != "catalogue/umami/adapter.py"}, ()),
        }
        for reason, (files, links) in wrong.items():
            with self.subTest(reason=reason):
                self.pack(files, links)
                self.assertEqual(self.refresh(), (*before, 1))
        with self.subTest(reason="signature or digest refused by APT"):
            self.pack(self.files)
            self.assertEqual(self.refresh(failure=subprocess.CalledProcessError(100, ["apt-get"])), (*before, 1))
        self.assertEqual(self.refresh()[3], 0)


class SourceChannel(unittest.TestCase):
    """The suite of the server's own APT source, against the channel saved by the console."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.source, self.list_source = root / "pxe-tools.sources", root / "pxe-tools.list"
        self.keyring, self.legacy_keyring = root / "keyring.gpg", root / "legacy.gpg"
        self.keyring.touch()
        for name, value in {
            "SOURCE": self.source, "LIST_SOURCE": self.list_source,
            "KEYRING": self.keyring, "LEGACY_KEYRING": self.legacy_keyring,
            # Only the ownership check needs root.
            "trusted_file": lambda path: bool(path.lstat()),
            "system_updates": dict,
        }.items():
            patcher = patch.object(apt, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.queried = []
        self.installed = {apt.CORE: CORE}
        self.offers = {"stable": {}, "test": {apt.CORE: NEWER}}
        self.installs = []

    def write(self, suite):
        self.source.write_text(OFFICIAL % (suite, self.keyring))

    def process(self, state, settings=()):
        """Run one queued operation; APT itself is the only part replaced."""
        test = self

        class FakeApt:
            def __init__(self, channel):
                self.channel = channel

            def installed(self, **_):
                return test.installed

            def candidates(self, installed, **_):
                return test.offers[self.channel]

            def catalogue(self, package, version):
                return None

            def module_candidate(self, package):
                return None

            def install(self, candidates, report, **_):
                test.installs.append(candidates)
                raise RuntimeError("stop before APT")

        def select(channel):
            self.queried.append(channel)
            with tempfile.TemporaryDirectory() as work:
                return FakeApt(channel) if apt.configured_apt(channel, Path(work)) else None

        with closing(sqlite3.connect(":memory:")) as db, patch.object(apt.Apt, "installed", return_value=self.installed):
            db.executescript("CREATE TABLE settings(key,value); CREATE TABLE users(id);" + CATALOGUE_TABLE)
            db.executemany("INSERT INTO settings VALUES(?, ?)", [(apt.KEY, json.dumps(state)), *dict(settings).items()])
            db.commit()
            apt.process(db, select, lambda _: [])
            return apt.get_state(db)

    def test_new_server_on_test_shows_and_checks_test(self):
        self.write("test")
        state = self.process({"phase": "queued"})
        self.assertEqual((state["channel"], state["phase"]), ("test", "available"))
        self.assertEqual(self.queried, ["test"])
        self.assertEqual(state["candidates"], {apt.CORE: NEWER})

    def test_default_stable_already_saved_follows_a_test_source(self):
        self.write("test")
        state = self.process({"phase": "queued", "channel": "stable", "candidate_channel": "stable"})
        self.assertEqual(state["channel"], "test")
        self.assertEqual(self.queried, ["test"])

    def test_stable_server_stays_on_stable(self):
        self.write("stable")
        state = self.process({"phase": "queued"})
        self.assertEqual((state.get("channel", "stable"), state["phase"]), ("stable", "up_to_date"))
        self.assertEqual(self.queried, ["stable"])

    def test_console_choice_of_test_survives_a_stable_source(self):
        self.write("stable")
        before = self.source.read_bytes()
        state = self.process({"phase": "queued", "channel": "test", "candidate_channel": "test"})
        self.assertEqual(state["channel"], "test")
        self.assertEqual(self.process({**state, "phase": "queued"})["channel"], "test")
        self.assertEqual(self.queried, ["test", "test"])
        self.assertEqual(self.source.read_bytes(), before)

    def test_console_return_to_stable_survives_a_test_source(self):
        self.write("test")
        state = self.process({"phase": "queued"})
        state = self.process({**state, "phase": "queued", "channel": "stable"})
        self.assertEqual((state["channel"], state["phase"]), ("stable", "up_to_date"))
        self.assertEqual(self.queried, ["test", "stable"])

    def test_source_edited_later_is_the_latest_decision(self):
        self.write("test")
        state = self.process({"phase": "queued"})
        self.write("stable")
        state = self.process({**state, "phase": "queued"})
        self.assertEqual(state["channel"], "stable")
        self.write("test")
        self.assertEqual(self.process({**state, "phase": "queued"})["channel"], "test")

    def test_unreadable_source_never_returns_to_stable(self):
        for content in (None, OFFICIAL % ("stable test", self.keyring), OFFICIAL % ("stable", self.keyring) + "Trusted: yes\n"):
            with self.subTest(content=content):
                self.source.unlink(missing_ok=True)
                if content:
                    self.source.write_text(content)
                state = self.process({"phase": "queued", "channel": "test", "source_channel": "test"})
                self.assertEqual((state["channel"], state["source_channel"], state["phase"]),
                                 ("test", "test", "unavailable"))

    def test_offer_approved_on_the_former_channel_is_not_installed(self):
        self.write("test")
        self.offers["stable"] = self.offers["test"]
        state = self.process({"phase": "install_queued", "channel": "stable", "candidate_channel": "stable",
                              "candidates": {apt.CORE: NEWER}})
        self.assertEqual((state["phase"], state["channel"], state["candidates"]), ("changed", "test", {}))
        self.assertEqual(self.installs, [])

    def test_ansible_module_comes_from_the_source_channel(self):
        self.write("test")
        self.process({"phase": "install_queued", "install_module": True})
        self.assertEqual(self.queried, ["test"])

    def test_button_checks_and_uses_the_approved_renamed_packages(self):
        self.write("stable")
        self.installed = {"twt-deploy": CORE, "twt-deploy-ansible": CORE}
        self.offers["stable"] = {name: NEWER for name in self.installed}
        offer = self.process({"phase": "queued"})
        self.assertEqual(offer["phase"], "available")
        self.assertEqual(offer["candidates"], self.offers["stable"])
        self.process(dict(offer, phase="install_queued"))
        self.assertEqual(self.installs, [self.offers["stable"]])

    def test_first_update_offered_from_test_is_installed_from_test(self):
        self.write("test")
        flags = {"rust_setup_pending": "1", "admin_created": "0", "wizard_completed": "0", "pxe_enabled": "off"}
        offer = {"phase": "install_queued", "initial_setup": True, "candidates": {apt.CORE: NEWER}}
        for channel, installs in (("test", [{apt.CORE: NEWER}]), ("stable", [])):
            with self.subTest(offered_on=channel):
                self.installs.clear()
                state = {**offer, "channel": channel, "candidate_channel": channel, "source_channel": channel}
                self.process(state, flags)
                self.assertEqual(self.installs, installs)

    def test_every_recognized_source_gives_its_suite(self):
        for suite in apt.CHANNELS:
            self.write(suite)
            self.assertEqual(apt.source_channel(), suite)
            self.source.unlink()
            self.list_source.write_text(f"deb [arch=amd64 signed-by={self.keyring}] {apt.REPOSITORY} {suite} main\n")
            self.assertEqual(apt.source_channel(), suite)
            self.legacy_keyring.touch()
            self.list_source.write_text(f"deb [signed-by={self.legacy_keyring}] {apt.REPOSITORY}/ {suite} main\n")
            self.assertEqual(apt.source_channel(), suite)
            self.list_source.write_text(f"deb [trusted=yes] {apt.REPOSITORY}/ {suite} main\n")
            self.assertIsNone(apt.source_channel())
            self.list_source.unlink()

    def test_startup_probe_reads_the_source_channel(self):
        self.write("test")
        with patch.object(apt, "Apt", autospec=True) as adapter, patch("builtins.print") as output:
            sources = []
            adapter.side_effect = lambda source, *_, **__: sources.append(source.read_text()) or adapter.return_value
            adapter.installed.return_value = {apt.CORE: CORE}
            adapter.return_value.candidates.return_value = {apt.CORE: NEWER}
            apt.probe_available()
        self.assertIn("Suites: test\n", sources[0])
        self.assertEqual(json.loads(output.call_args.args[0]),
                         {"installed": CORE, "candidate": NEWER, "channel": "test"})


if __name__ == "__main__":
    unittest.main()
