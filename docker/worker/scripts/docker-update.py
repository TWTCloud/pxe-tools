#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Discover a published multi-architecture PXE Tools image without Docker access."""

import json
import platform
import re
import sys
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, Request, build_opener

REGISTRY = "https://ghcr.io"
IMAGE = "twtcloud/twt-deploy"
INDEX_TYPES = ("application/vnd.oci.image.index.v1+json",
               "application/vnd.docker.distribution.manifest.list.v2+json")
VERSION = re.compile(r"v(0|[1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})(?:-beta([1-9][0-9]{0,5}))?")


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def version(tag):
    match = VERSION.fullmatch(tag)
    if not match:
        return None
    major, minor, patch, beta = match.groups()
    return int(major), int(minor), int(patch), beta is None, int(beta or 0)


def fetch(path, headers=None):
    request = Request(REGISTRY + path, headers=headers or {})
    with build_opener(NoRedirect()).open(request, timeout=5) as response:
        data = response.read(256 * 1024 + 1)
        if len(data) > 256 * 1024:
            raise ValueError("Registry metadata too large")
        return json.loads(data), response.headers.get("Link")


def discover(current, arch, read=fetch):
    installed = version(current)
    if installed is None or arch not in ("amd64", "arm64"):
        raise ValueError("Unknown installed image")
    query = urlencode({"service": "ghcr.io", "scope": f"repository:{IMAGE}:pull"})
    access, _ = read("/token?" + query)
    token = access["token"]
    if not isinstance(token, str) or not re.fullmatch(r"[A-Za-z0-9._+/=~-]{1,4096}", token):
        raise ValueError("Invalid registry token")
    authenticated = {"Authorization": f"Bearer {token}"}
    available = {}
    after = ""
    for _ in range(10):
        options = {"n": "100", **({"last": after} if after else {})}
        page, more = read(f"/v2/{IMAGE}/tags/list?" + urlencode(options), authenticated)
        tags = page.get("tags")
        if page.get("name") != IMAGE or not isinstance(tags, list):
            raise ValueError("Invalid registry tag list")
        for tag in tags:
            value = version(tag) if isinstance(tag, str) else None
            if value is not None and value > installed and (not installed[3] or value[3]):
                available[tag] = value
        if not more:
            break
        if not tags or not isinstance(tags[-1], str) or tags[-1] == after:
            raise ValueError("Registry pagination did not advance")
        after = tags[-1]
    else:
        raise ValueError("Registry pagination limit exceeded")
    for tag in sorted(available, key=available.get, reverse=True):
        try:
            index, _ = read(f"/v2/{IMAGE}/manifests/{tag}",
                            {**authenticated, "Accept": ", ".join(INDEX_TYPES)})
        except HTTPError as error:
            if error.code == 404:
                continue
            raise
        if index.get("mediaType") in INDEX_TYPES and any(
                item.get("platform", {}).get("os") == "linux"
                and item.get("platform", {}).get("architecture") == arch
                for item in index.get("manifests", [])):
            return tag
    return None


if __name__ == "__main__":
    try:
        _, packaged = sys.argv
        tag = "v" + packaged.replace("~", "-")
        machine = {"x86_64": "amd64", "aarch64": "arm64"}.get(platform.machine())
        print(json.dumps({"installed": tag, "candidate": discover(tag, machine)}))
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        sys.exit("Vérification de l’image Docker indisponible.")
