#!/bin/sh
# SPDX-License-Identifier: LGPL-3.0-only
mark=/usr/lib/pxe-fixture/mark
fail() {
    "$mark" "SETUP_FAILED $1"
    # A bad bench identity must never return into Partman after a dialog.
    while :; do sleep 60; done
}

normalize() {
    tr '[:lower:]' '[:upper:]'
}

nic_count=0
for nic in /sys/class/net/*; do
    [ "${nic##*/}" = lo ] && continue
    [ -r "$nic/address" ] || fail nic
    nic_count=$((nic_count + 1))
    [ "$(cat "$nic/address")" = "$4" ] || fail client-mac
done
[ "$nic_count" = 1 ] || fail nic-count

# Require exactly two Hyper-V virtual disks and match their actual identities.
count=0
for disk in /sys/block/*; do
    case "${disk##*/}" in loop*|ram*|zram*|sr*|fd*) continue ;; esac
    [ -r "$disk/size" ] || continue
    count=$((count + 1))
    device="$disk/device"
    [ "$(normalize < "$device/vendor" | sed 's/[[:space:]]*$//')" = MSFT ] || fail vendor
    [ "$(normalize < "$device/model" | sed 's/[[:space:]]*$//')" = 'VIRTUAL DISK' ] || fail model
    wwid=$(normalize < "$device/wwid") || fail wwid
    case "$wwid" in
        "$2") [ -z "${target:-}" ] || fail duplicate-target; target="/dev/${disk##*/}" ;;
        "$3") [ -z "${witness:-}" ] || fail duplicate-witness; witness="/dev/${disk##*/}" ;;
        *) fail unexpected-disk ;;
    esac
done
[ "$count" = 2 ] && [ -b "${target:-}" ] && [ -b "${witness:-}" ] || fail missing-disk

# Seed the stale value via the real setter, before installing the scoped double.
debconf-set partman-auto/disk "$witness" || fail partman-seed
debconf-set grub-installer/bootdev "$witness" || fail grub-seed
partman=$(debconf-get partman-auto/disk) || fail partman-get
grub=$(debconf-get grub-installer/bootdev) || fail grub-get
[ "$partman" = "$witness" ] && [ "$grub" = "$witness" ] || fail stale-targets
"$mark" "INITIAL $1 $4 $target $2 $witness $3 $partman $grub"

PXE_FIXTURE_CASE="$1"
PXE_FIXTURE_TARGET="$target"
PXE_FIXTURE_DEBCONF="$(command -v debconf-set)" || fail debconf-set
PXE_GUARD_WGET=/usr/lib/pxe-fixture/report
export PXE_FIXTURE_CASE PXE_FIXTURE_TARGET PXE_FIXTURE_DEBCONF PXE_GUARD_WGET

rc=0
PATH="/usr/lib/pxe-fixture/bin:$PATH" /bin/sh -c "$5" || rc=$?
partman=$(debconf-get partman-auto/disk) || fail partman-get-after
grub=$(debconf-get grub-installer/bootdev) || fail grub-get-after
"$mark" "EXIT $rc $partman $grub"
exit "$rc"
