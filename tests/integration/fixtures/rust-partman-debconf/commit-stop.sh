#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
printf 'PXE_FIXTURE_BEFORE_COMMIT\n' >/dev/ttyS0
# Wait for the host to stop QEMU. Never enter the later commit hooks.
while :; do sleep 60; done
