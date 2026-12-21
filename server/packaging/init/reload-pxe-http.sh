#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
set -eu
case "$1" in
    activate)
        s6-svc -u /run/service/guided
        exec s6-svc -r /run/service/guided
        ;;
    deactivate) exec s6-svc -d /run/service/guided ;;
    *) exit 2 ;;
esac
