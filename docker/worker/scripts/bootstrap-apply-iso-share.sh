#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Start, refresh or stop the NFS share of the retained ISOs, as the settings ask.
set -euo pipefail

unit=pxe-tools-nfs.service
server=nfs-server.service
wanted=$(python3 "$(dirname -- "${BASH_SOURCE[0]}")/iso-share.py" wanted)

if [[ "${PXE_SERVICE_MANAGER:-}" != systemd ]]; then
    [[ "$wanted" == off ]] && exit 0
    echo 'ERREUR : le partage NFS demande PXE Tools installé par paquet, sans Docker.' >&2
    exit 1
fi

if [[ "$wanted" == on ]]; then
    if ! command -v exportfs >/dev/null; then
        package=nfs-kernel-server
        [[ "${PXE_PACKAGE_MANAGER:-}" == dnf ]] && package=nfs-utils
        echo "ERREUR : le serveur NFS du système est absent. Installez le paquet $package." >&2
        exit 1
    fi
    since=$(date +%s)
    applied=0
    systemctl enable "$unit"
    systemctl reload-or-restart "$unit" || applied=$?
    journalctl --unit="$unit" --since="@$since" --output=cat --no-pager || true
    if [[ "$applied" -ne 0 ]]; then
        echo 'Le partage NFS n’a pas pu être appliqué : aucune image n’est partagée.' >&2
        exit 1
    fi
    exit 0
fi

systemctl disable --now "$unit"
if systemctl is-active --quiet "$unit" || [[ -e /etc/exports.d/pxe-tools.exports ]]; then
    echo 'ERREUR : arrêt du partage NFS non confirmé.' >&2
    exit 1
fi
# The share may have started the NFS server of the system. Leave it to an administrator who
# enabled it, or who exports something else.
if systemctl is-active --quiet "$server" && ! systemctl is-enabled --quiet "$server" && [[ ! -s /var/lib/nfs/etab ]]; then
    systemctl stop "$server"
fi
echo 'Partage NFS arrêté : aucune image n’est partagée.'
