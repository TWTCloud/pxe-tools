#!/bin/bash
# SPDX-License-Identifier: LGPL-3.0-only
# Le parent du dossier de la clé peut être modifiable par un autre compte : entrer dans
# le dossier, le vérifier, puis n'y désigner les fichiers que par leur nom.
enter_mok_dir() {
    cd -P -- "$1"
    local found
    found=$(/bin/pwd -P)
    if [ "$found" != "${1%/}" ]; then
        echo "[mok] $1 passe par un lien : indiquer le chemin réel dans MOK_DIR ($found)." >&2
        return 1
    fi
    if [ ! -O . ]; then
        echo "[mok] $1 appartient à un autre compte : lancer « chown -R $(id -un): $1 »." >&2
        return 1
    fi
    chmod 0700 .
}
