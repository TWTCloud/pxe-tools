#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
set -euo pipefail

scripts=$(dirname -- "${BASH_SOURCE[0]}")
step='Vérification des réglages enregistrés'
trap 'printf "%s\n" "Échec de l’application du réseau PXE · $step" >&2' ERR

activation=$(python3 "${PXE_APP_DIR:-/app}/network_activation.py")
case "$activation" in
    on)
        step='Préparation du chargeur de démarrage'
        printf '%s\n' "$step"
        bash "$scripts/bootstrap-build-grub.sh"
        step='Génération des menus de démarrage'
        printf '%s\n' "$step"
        bash "$scripts/bootstrap-render-templates.sh"
        ;;
    off) printf '%s\n' 'Passage en mode Console seule' ;;
    *) printf '%s\n' 'État du réseau PXE invalide.' >&2; exit 1 ;;
esac

step='Application et vérification des services réseau'
printf '%s\n' "$step"
bash "$scripts/bootstrap-restart-dnsmasq.sh"
printf '%s\n' 'Configuration réseau appliquée.'
