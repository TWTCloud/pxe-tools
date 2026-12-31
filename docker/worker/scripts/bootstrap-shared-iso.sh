#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
set -euo pipefail

if [[ "${PXE_SERVICE_MANAGER:-}" != systemd ]]; then
    echo 'ERREUR : pour utiliser le partage NFS, installez TWT Deploy par paquet.' >&2
    exit 1
fi

export PXE_DB_PATH
PXE_DB_PATH=$(python3 "${PXE_APP_DIR:-/app}/database_selection.py")
exec python3 "$(dirname -- "${BASH_SOURCE[0]}")/shared-iso.py"
