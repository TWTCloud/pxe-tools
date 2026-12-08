#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
printf 'PXE_FIXTURE_SET %s %s\n' "$1" "$2" >/dev/ttyS0
if [ "$1" = "$PXE_FIXTURE_CASE" ] && [ "$2" = /dev/vda ]; then
    printf 'PXE_FIXTURE_REFUSED %s %s\n' "$1" "$2" >/dev/ttyS0
    exit 17
fi
exec "$PXE_FIXTURE_DEBCONF" "$@"
