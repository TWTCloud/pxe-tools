#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
mark=/usr/lib/pxe-fixture/mark
"$mark" "SET $1 $2"
if [ "$1" = "$PXE_FIXTURE_CASE" ] && [ "$2" = "$PXE_FIXTURE_TARGET" ]; then
    "$mark" "REFUSED $1 $2"
    exit 17
fi
exec "$PXE_FIXTURE_DEBCONF" "$@"
