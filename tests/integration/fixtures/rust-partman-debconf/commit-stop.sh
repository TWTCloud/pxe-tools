#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
/usr/lib/pxe-fixture/mark BEFORE_COMMIT
# Hold before the native commit hooks until the operator stops the client.
while :; do sleep 60; done
