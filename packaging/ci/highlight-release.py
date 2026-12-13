#!/usr/bin/env python3
"""Highlight only the release approved by the current APT manifest."""
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import sys


def api(endpoint, *args):
    result = subprocess.run(['gh', 'api', endpoint, *args], check=True, capture_output=True, text=True)
    return json.loads(result.stdout)


def highlight(manifest, repository, request=api):
    if not re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repository):
        raise ValueError('Invalid repository')
    version = manifest.get('version')
    tag = manifest.get('release_tag')
    if (not isinstance(version, str) or not re.fullmatch(r'[0-9][A-Za-z0-9.+~_-]{0,100}', version)
            or not isinstance(tag, str) or tag != 'v' + version.replace('~', '-')
            or not re.fullmatch(r'v[A-Za-z0-9][A-Za-z0-9._+-]{0,100}', tag)):
        raise ValueError('Version and release tag do not match')

    root = f'repos/{repository}'
    main_manifest = request(f'{root}/contents/packaging/ci/release-manifest.json?ref=main')
    if main_manifest.get('encoding') != 'base64':
        raise ValueError('Cannot read approved manifest on main')
    current = json.loads(base64.b64decode(main_manifest['content'], validate=False))
    if current != manifest:
        raise ValueError('Approved manifest on main has changed')
    release = request(f'{root}/releases/tags/{tag}')
    if (release.get('tag_name') != tag or release.get('draft') is not False
            or not isinstance(release.get('prerelease'), bool) or not release.get('published_at')
            or not isinstance(release.get('id'), int)):
        raise ValueError('Approved release is not published')
    for asset_field, sha_field in (('package_asset', 'package_sha256'),
                                   ('arm64_package_asset', 'arm64_package_sha256'),
                                   ('ansible_package_asset', 'ansible_package_sha256')):
        if asset_field not in manifest and sha_field not in manifest:
            if asset_field == 'package_asset':
                raise ValueError('Approved package is missing')
            continue
        name, digest = manifest.get(asset_field), manifest.get(sha_field)
        if not isinstance(name, str) or not isinstance(digest, str) or not re.fullmatch(r'[a-f0-9]{64}', digest):
            raise ValueError('Invalid approved asset')
        matches = [asset for asset in release.get('assets', []) if asset.get('name') == name]
        if (len(matches) != 1 or matches[0].get('state') != 'uploaded'
                or matches[0].get('digest') != 'sha256:' + digest):
            raise ValueError('Release asset differs from the approved manifest')

    # Do not let a queued publication promote a manifest superseded during its run.
    latest_manifest = request(f'{root}/contents/packaging/ci/release-manifest.json?ref=main')
    if latest_manifest.get('sha') != main_manifest.get('sha') or not main_manifest.get('sha'):
        raise ValueError('Approved manifest on main changed during verification')
    request(f"{root}/releases/{release['id']}", '--method', 'PATCH',
            '-f', f'name={tag}', '-F', 'prerelease=false', '-f', 'make_latest=true')
    latest = request(f'{root}/releases/latest')
    if latest.get('tag_name') != tag or latest.get('name') != tag or latest.get('prerelease') is not False:
        raise ValueError('GitHub did not expose the approved release as latest')
    print(f'Latest GitHub release: {tag}')


if __name__ == '__main__':
    try:
        highlight(json.loads(Path(sys.argv[1]).read_text()), os.environ['GITHUB_REPOSITORY'])
    except (ValueError, KeyError, IndexError, subprocess.CalledProcessError) as error:
        raise SystemExit(f'Cannot highlight approved release: {error}') from error
