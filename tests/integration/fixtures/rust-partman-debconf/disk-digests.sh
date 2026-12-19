#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
set -eu
[ "$#" = 2 ] && [ "$1" != "$2" ] || exit 2
for expected do
    printf '%s\n' "$expected" | grep -Eq '^NAA\.[0-9A-F]{32}$' || exit 2
    [ "$expected" != NAA.00000000000000000000000000000000 ] || exit 2
    match=
    for disk in /sys/block/*; do
        [ -r "$disk/device/wwid" ] || continue
        [ "$(tr '[:lower:]' '[:upper:]' < "$disk/device/wwid")" = "$expected" ] || continue
        [ -z "$match" ] || exit 3
        match="/dev/${disk##*/}"
    done
    [ -n "$match" ] && [ -b "$match" ] || exit 3
    [ "$(blockdev --getro "$match")" = 1 ] || exit 4
    digest=$(sha256sum "$match") || exit 5
    printf '%s %s %s\n' "$expected" "$(blockdev --getsize64 "$match")" "${digest%% *}"
done
