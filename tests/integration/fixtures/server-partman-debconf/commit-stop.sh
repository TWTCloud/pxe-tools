#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
/usr/lib/pxe-fixture/mark BEFORE_COMMIT
# Hold before the native commit hooks until the operator stops the client.
while :; do sleep 60; done
