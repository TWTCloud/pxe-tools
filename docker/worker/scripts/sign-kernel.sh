#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Ajoute à un noyau la signature Secure Boot de ce serveur, sans effet s’il la porte déjà.
set -euo pipefail

kernel="$1"
mok="${MOK_DIR:-/etc/pxe-tools/mok}"
if [ "${PXE_SERVICE_MANAGER:-}" = systemd ]; then
    python3 "$(dirname "${BASH_SOURCE[0]}")/validate-native-runtime.py" mok "$mok"
fi
if sbverify --cert "$mok/MOK.pem" "$kernel" >/dev/null 2>&1; then
    exit 0
fi
work=$(mktemp -d "$(dirname "$kernel")/.sign.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
image="$kernel"
# EL8 et Ubuntu 24.04 publient leur noyau arm64 en gzip, que sbsign ne sait pas signer.
if gzip -t < "$kernel" 2>/dev/null; then
    image="$work/image"
    gzip -dc < "$kernel" > "$image"
fi
sbsign --key "$mok/MOK.key" --cert "$mok/MOK.pem" --output "$work/signed" "$image"
sbverify --cert "$mok/MOK.pem" "$work/signed"
chmod --reference="$kernel" "$work/signed"
mv -f -- "$work/signed" "$kernel"
