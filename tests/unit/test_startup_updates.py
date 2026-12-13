#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Verify startup update discovery without a package install or a registry connection."""

import importlib.util
from pathlib import Path
import re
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
            patch.object(apt, "official_source", return_value=True),
            patch.object(apt, "Apt", autospec=True) as adapter,
            patch("builtins.print") as output,
        ):
            adapter.installed.return_value = {"pxe-tools": "0.1.0~beta55"}
            adapter.return_value.candidates.return_value = {"pxe-tools": "0.1.0~beta56"}
            apt.probe_available()
            source, lists = adapter.call_args.args
            self.assertEqual(source, apt.SOURCE)
            self.assertTrue(re.fullmatch(r"pxe-apt-startup-.+", lists.parent.name))
            self.assertEqual(adapter.call_args.kwargs, {"standalone": True})
            adapter.return_value.candidates.assert_called_once_with({"pxe-tools": "0.1.0~beta55"}, timeout=18)
            adapter.return_value.install.assert_not_called()
            self.assertIn("0.1.0~beta56", output.call_args.args[0])
        self.assertIs(apt.Apt, fake)


if __name__ == "__main__":
    unittest.main()
