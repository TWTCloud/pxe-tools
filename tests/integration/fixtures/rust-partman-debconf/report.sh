#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
for arg do
    case "$arg" in
        *'&phase=disk-guard&status=failed&'*) printf 'PXE_FIXTURE_REPORT failed\n' >/dev/ttyS0 ;;
        *'&phase=disk-guard&status=success&'*) printf 'PXE_FIXTURE_REPORT success\n' >/dev/ttyS0 ;;
    esac
done
