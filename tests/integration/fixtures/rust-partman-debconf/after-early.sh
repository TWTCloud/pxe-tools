#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
target=$(debconf-get partman-auto/disk) || target=unreadable
printf 'PXE_FIXTURE_AFTER_EARLY %s\n' "$target" >/dev/ttyS0
