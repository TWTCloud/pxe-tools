#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
set -euo pipefail

if [ "$#" -ne 1 ]; then
    printf 'Usage: %s <output executable>\n' "$0" >&2
    exit 2
fi

source_dir=$(cd -- "$(dirname -- "$0")" && pwd)
compiler=${PXE_WINDOWS_CC:-x86_64-w64-mingw32-gcc}
"$compiler" -std=c17 -municode -Os -s -static -Wall -Wextra -Werror \
    -Wl,--no-insert-timestamp -o "$1" "$source_dir/pxe-winpe.c" -lwinhttp -lbcrypt -ladvapi32 -lcrypt32
