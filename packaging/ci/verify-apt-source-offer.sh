#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
set -euo pipefail

destination=$1
mkdir -p "$destination"
gh api "repos/$GITHUB_REPOSITORY/releases/tags/sources-2026-11-12" > "$destination/release.json"
for file in README.md relink-helpers.sh pxe-tools-static-helper-sources.tar pxe-tools-static-helper-relink-materials.tar.gz SHA256SUMS; do
  gh release download sources-2026-11-12 --repo "$GITHUB_REPOSITORY" --pattern "$file" --dir "$destination"
done
python3 packaging/ci/verify-source-offer.py "$destination" "$destination/release.json"
