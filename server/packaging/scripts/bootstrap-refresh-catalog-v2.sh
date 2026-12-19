#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
exec /usr/lib/pxe-tools/pxe-tools-server --refresh-catalog /etc/pxe-tools/db.conf
