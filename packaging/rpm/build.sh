#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Runs inside build.Dockerfile, at the repository root, once console/dist is built.
# Usage: build.sh OUTPUT_DIRECTORY VERSION...
# PXE_WINDOWS_HELPER may name the compiled WinPE helper to include.
set -euo pipefail
umask 022
output=${1:?output directory}
shift
git config --global --add safe.directory "$PWD"
PXE_TOOLS_REQUIRE_CONSOLE=1 cargo build --locked --release --manifest-path server/Cargo.toml
binary=server/target/release/pxe-tools-server
strip "$binary"
python3 packaging/ci/collect-rust-notices.py /tmp/rust-notices
case $(uname -m) in
    x86_64) architecture=amd64 ;;
    aarch64) architecture=arm64 ;;
    *) echo "Architecture non prise en charge : $(uname -m)" >&2; exit 1 ;;
esac
helper=()
if [[ -n "${PXE_WINDOWS_HELPER:-}" ]]; then helper=(--windows-helper "$PXE_WINDOWS_HELPER"); fi
for version; do
    python3 packaging/rpm/build-package.py "$output/twt-deploy-$version.$(uname -m).rpm" \
        --version "$version" --architecture "$architecture" --rust-binary "$binary" \
        --rust-notices /tmp/rust-notices "${helper[@]}"
done
