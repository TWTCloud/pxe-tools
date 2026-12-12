#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
printf 'PXE_FIXTURE_%s\n' "$1" | tee -a /run/pxe-partman-fixture.log >/dev/console
