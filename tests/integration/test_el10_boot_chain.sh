#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Build the boot files of an Enterprise Linux 10 or Fedora server with the real
# bootstrap scripts. Installs packages: run only in a disposable container with network
# access. This proves the build and the signature, not that a client boots.
set -euo pipefail
[[ -f /.dockerenv ]] || { echo 'A disposable container is required.' >&2; exit 1; }
source=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)

. /etc/os-release
if [[ "$ID" != fedora ]]; then dnf -q -y install epel-release; fi
# EPEL mirrors lag behind the announced index for some minutes after each push.
for _ in {1..10}; do
    if dnf -q makecache >/dev/null 2>&1; then break; fi
    sleep 30
done
dnf -q -y install apt debian-keyring diffutils dpkg gnupg2 grub2-efi-aa64-modules \
    grub2-efi-x64-modules grub2-tools ipxe-bootimgs-x86 openssl python3 python3-jinja2 \
    sbsigntools sqlite syslinux-tftpboot xz

export PXE_SERVICE_MANAGER=systemd PXE_APP_DIR="$source/app" PYTHONDONTWRITEBYTECODE=1 PXE_IP=192.0.2.10
export BOOTSTRAP_SCRIPTS_DIR="$source/docker/worker/scripts"
export BOOTSTRAP_TEMPLATES_DIR="$source/docker/worker/templates"
export TFTP_ROOT=/var/lib/pxe-tools-tftp HTTP_ROOT=/var/lib/pxe-tools-http MOK_DIR=/var/lib/pxe-tools-native/mok
install -d -m 0755 "$TFTP_ROOT" "$HTTP_ROOT" /var/lib/pxe-tools-native

files=(lpxelinux.0 ldlinux.c32 libcom32.c32 libutil.c32 menu.c32 vesamenu.c32 chain.c32 undionly.kpxe
    ipxe.efi grubnetx64.efi mmx64.efi grubx64.efi grub/x86_64-efi/http.mod
    grubnetaa64.efi grub/arm64-efi/http.mod)
if [[ "$(uname -m)" == aarch64 ]]; then
    # The guided console also signs the ARM64 loader on ARM64 servers.
    export PXE_ARM64_SECURE_BOOT=1
    files+=(grubaa64.efi mmaa64.efi)
fi
# Only Fedora 44 ships the BIOS build of iPXE.
if [[ "$ID:$VERSION_ID" == fedora:44 ]]; then files+=(ipxe.lkrn); fi

for script in generate-mok install-pxe-bins build-grub; do
    bash "$BOOTSTRAP_SCRIPTS_DIR/bootstrap-$script.sh"
done

for file in "${files[@]}"; do
    [[ -s "$TFTP_ROOT/$file" ]] || { echo "Fichier de démarrage manquant : $file" >&2; exit 1; }
done
sbverify --cert "$MOK_DIR/MOK.pem" "$TFTP_ROOT/grubx64.efi"
echo "Chaîne de chargeurs construite et signée : $PRETTY_NAME."
