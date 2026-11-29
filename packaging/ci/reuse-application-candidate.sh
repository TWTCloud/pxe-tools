#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
set -euo pipefail

source=$(git rev-parse --verify "$GITHUB_SHA^2" 2>/dev/null)
first_parent=$(git rev-parse --verify "$GITHUB_SHA^1")
[[ "$first_parent" == "$(jq -er .before "$GITHUB_EVENT_PATH")" ]]
[[ "$(git rev-parse "$source^{tree}")" == "$(git rev-parse "$GITHUB_SHA^{tree}")" ]]

proof=$(mktemp -d)
trap 'rm -rf -- "$proof"' EXIT
repository="repos/$GITHUB_REPOSITORY"
number=$(gh api "$repository/commits/$GITHUB_SHA/pulls" --jq ".[] | select(.merged_at and .merge_commit_sha == \"$GITHUB_SHA\") | .number")
[[ "$number" =~ ^[1-9][0-9]{0,19}$ ]]
run=$(gh api --method GET "$repository/actions/workflows/apt-package-candidate.yml/runs" \
  -f head_sha="$source" -f event=pull_request -f status=success --jq '[.workflow_runs[] | select(.run_attempt == 1)][0].id // empty')
[[ "$run" =~ ^[1-9][0-9]{0,19}$ ]]
gh api "$repository/pulls/$number" > "$proof/pull.json"
gh api "$repository/actions/runs/$run" > "$proof/run.json"
gh api "$repository/actions/runs/$run/jobs?per_page=100" > "$proof/jobs.json"
python3 packaging/ci/verify_candidate.py apt "$GITHUB_REPOSITORY" "$source" "$GITHUB_SHA" "$number" "$run" \
  "$proof/pull.json" "$proof/run.json" "$proof/jobs.json"
