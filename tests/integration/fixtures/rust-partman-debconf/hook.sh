#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
serial() {
    for entry in "/sys/block/$1/device/serial" "/sys/block/$1/serial" "/sys/block/$1/device/device/serial"; do
        if [ -r "$entry" ]; then
            cat "$entry"
            return
        fi
    done
    return 1
}

fail() {
    printf 'PXE_FIXTURE_SETUP_FAILED %s\n' "$1" >/dev/ttyS0
    exit 2
}

partman=$(debconf-get partman-auto/disk) || fail partman-get
grub=$(debconf-get grub-installer/bootdev) || fail grub-get
first=$(serial vda) || fail serial-vda
second=$(serial vdb) || fail serial-vdb
[ "$first" = PXE-TEST-ONE ] && [ "$second" = PXE-TEST-TWO ] || fail identities
[ "$partman" = /dev/vdb ] && [ "$grub" = /dev/vdb ] || fail stale-targets
printf 'PXE_FIXTURE_INITIAL %s %s %s %s\n' "$partman" "$grub" "$first" "$second" >/dev/ttyS0

PXE_FIXTURE_CASE="$1"
PXE_FIXTURE_DEBCONF="$(command -v debconf-set)" || fail debconf-set
PXE_GUARD_WGET=/usr/lib/pxe-fixture/report
export PXE_FIXTURE_CASE PXE_FIXTURE_DEBCONF PXE_GUARD_WGET

rc=0
PATH="/usr/lib/pxe-fixture/bin:$PATH" /bin/sh -c "$2" || rc=$?
partman=$(debconf-get partman-auto/disk) || fail partman-get-after
grub=$(debconf-get grub-installer/bootdev) || fail grub-get-after
printf 'PXE_FIXTURE_EXIT %s %s %s\n' "$rc" "$partman" "$grub" >/dev/ttyS0
exit "$rc"
