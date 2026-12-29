#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
exec /usr/lib/pxe-tools/pxe-tools-server --refresh-catalog /etc/pxe-tools/db.conf
