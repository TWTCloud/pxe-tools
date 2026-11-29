#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Verify that a successful PR candidate is the product merged on protected main."""
import argparse
import json
from pathlib import Path
import re
import subprocess


WORKFLOWS = {
    'apt': ('apt-package-candidate.yml', 'package', {
        'application-behavior / Application behavior (Debian 13)',
        'ansible', 'core (amd64, ubuntu-24.04)', 'core (arm64, ubuntu-24.04-arm)', 'package',
    }),
    'docker': ('docker-release.yml', 'plan', {
        'plan', 'build (amd64, ubuntu-24.04)', 'build (arm64, ubuntu-24.04-arm)',
    }),
}


def git(*args):
    return subprocess.check_output(['git', *args], text=True).strip()


def verify_candidate(kind, repository, source, protected_tip, number, run_id, pull, run, jobs):
    for commit in (source, protected_tip, pull.get('merge_commit_sha')):
        if not isinstance(commit, str) or not re.fullmatch(r'[0-9a-f]{40}', commit):
            raise ValueError('Missing or invalid product, merge or protected branch commit')
    if type(number) is not int or number < 1 or pull.get('number') != number:
        raise ValueError('The pull request does not match the approved candidate')
    if (pull.get('merged') is not True or pull['base']['ref'] != 'main'
            or pull['base']['repo']['full_name'] != repository
            or pull['head']['repo']['full_name'] != repository or pull['head']['sha'] != source):
        raise ValueError('The candidate must be the head of a same-repository pull request merged to main')
    merge = pull['merge_commit_sha']
    parents = git('show', '-s', '--format=%P', merge).split()
    if (len(parents) != 2 or parents[1] != source
            or merge not in git('rev-list', '--first-parent', protected_tip).splitlines()):
        raise ValueError('The candidate commit must be preserved by a merge commit on protected main')
    if git('rev-parse', f'{merge}^{{tree}}') != git('rev-parse', f'{source}^{{tree}}'):
        raise ValueError('The candidate tree differs from the tree integrated into main')

    workflow, marker_job, required_jobs = WORKFLOWS[kind]
    if (not re.fullmatch(r'[1-9][0-9]{0,19}', run_id)
            or str(run.get('id')) != run_id or run.get('path') != f'.github/workflows/{workflow}'
            or run.get('event') != 'pull_request' or run.get('run_attempt') != 1
            or run.get('status') != 'completed' or run.get('conclusion') != 'success'
            or run['repository']['full_name'] != repository or run['head_repository']['full_name'] != repository
            or run.get('head_sha') != source or run.get('head_branch') != pull['head']['ref']):
        raise ValueError('The successful candidate run does not match the approved source and workflow')
    for name in sorted(required_jobs):
        matches = [job for job in jobs['jobs'] if job.get('name') == name]
        if len(matches) != 1 or matches[0].get('conclusion') != 'success':
            raise ValueError(f'Missing successful candidate job: {name}')
        if name == marker_job:
            markers = [step for step in matches[0].get('steps', [])
                       if step.get('name') == 'Verify pull request candidate']
            if len(markers) != 1 or markers[0].get('conclusion') != 'success':
                raise ValueError('The run did not verify its exact pull request source')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kind', choices=WORKFLOWS)
    parser.add_argument('repository')
    parser.add_argument('source')
    parser.add_argument('protected_tip')
    parser.add_argument('number', type=int)
    parser.add_argument('run_id')
    parser.add_argument('pull_json', type=Path)
    parser.add_argument('run_json', type=Path)
    parser.add_argument('jobs_json', type=Path)
    args = parser.parse_args()
    verify_candidate(args.kind, args.repository, args.source, args.protected_tip, args.number, args.run_id,
                     *(json.loads(path.read_text()) for path in (args.pull_json, args.run_json, args.jobs_json)))
    print(f'Candidate {args.run_id} matches the exact source integrated into protected main.')


if __name__ == '__main__':
    try:
        main()
    except (KeyError, OSError, TypeError, ValueError, subprocess.CalledProcessError) as exc:
        raise SystemExit(str(exc))
