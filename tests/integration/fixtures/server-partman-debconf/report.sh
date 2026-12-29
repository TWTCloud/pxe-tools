#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
for arg do
    case "$arg" in
        *'&phase=disk-guard&status=failed&'*) /usr/lib/pxe-fixture/mark 'REPORT failed' ;;
        *'&phase=disk-guard&status=success&'*) /usr/lib/pxe-fixture/mark 'REPORT success' ;;
    esac
done
