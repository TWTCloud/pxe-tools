#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Verify startup update discovery without a package install or a registry connection."""

import importlib.util
from pathlib import Path
import re
import sqlite3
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
            patch.object(apt, "official_architectures", return_value=("arm64",)),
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
        with tempfile.TemporaryDirectory() as work, patch.object(apt, "official_architectures", return_value=("arm64",)):
            root = Path(work)
            with self.assertRaises(ValueError):
                apt.configured_apt("stable test", root)
            self.assertFalse((root / "pxe-tools.sources").exists())
            apt.configured_apt("test", root)
            self.assertEqual((root / "pxe-tools.sources").read_text(),
                             f"Types: deb\nURIs: {apt.REPOSITORY}\nSuites: test\n"
                             f"Components: main\nArchitectures: arm64\nSigned-By: {apt.KEYRING}\n")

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


if __name__ == "__main__":
    unittest.main()
