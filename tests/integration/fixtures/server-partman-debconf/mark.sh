#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
# The initial d-i environment has no tee.
printf 'PXE_FIXTURE_%s\n' "$1" >>/run/pxe-partman-fixture.log
printf 'PXE_FIXTURE_%s\n' "$1" >/dev/console
