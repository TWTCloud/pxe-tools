#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
target=$(debconf-get partman-auto/disk) || target=unreadable
/usr/lib/pxe-fixture/mark "AFTER_EARLY $target"
