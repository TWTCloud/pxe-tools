#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
# Le parent du dossier de la clé peut être modifiable par un autre compte : entrer dans
# le dossier, le vérifier, puis n'y désigner les fichiers que par leur nom.
enter_mok_dir() {
    cd -P -- "$1"
    local found unexpected
    found=$(/bin/pwd -P)
    if [ "$found" != "${1%/}" ]; then
        echo "[mok] $1 passe par un lien : indiquer le chemin réel dans MOK_DIR ($found)." >&2
        return 1
    fi
    if [ ! -O . ]; then
        echo "[mok] $1 appartient à un autre compte : examiner son contenu, puis restaurer la clé dans un nouveau dossier de $(id -un)." >&2
        return 1
    fi
    unexpected=$(find . -mindepth 1 -maxdepth 1 ! \( -user "$(id -u)" \( -type d -o -type f -links 1 \) \) -print)
    if [ -n "$unexpected" ]; then
        printf '[mok] %s contient des éléments inattendus, à examiner puis à écarter : %q\n' "$1" "$unexpected" >&2
        return 1
    fi
    chmod 0700 .
}
