#!/bin/sh
# Rend les fichiers TFTP pxelinux.cfg/01-<MAC> pour lpxelinux (BIOS).
# Le worker lance ce script via bootstrap:render_templates au démarrage et
# après les transitions machine/action. Le menu default reste la découverte
# pour les machines inconnues.
#
# Chaque carte relevée par l'inventaire reçoit le menu de son appareil ; une carte
# commune à plusieurs appareils n'en reçoit aucun et retombe sur la découverte.
#
# Le secours prime, puis l'effacement et le diagnostic disque. Pour une
# machine configured ou installing, CONFIG charge /pxe/bios.cfg sur le
# serveur. Celui-ci vérifie l'action et la sélection à chaque démarrage,
# puis sert l'installation Debian, LOCALBOOT ou le repli en découverte.
# Dans les autres états, un démarrage local autorisé donne LOCALBOOT,
# sauf pendant l'inventaire. Les autres machines restent en découverte.
#
# Les entrées Debian des opérations disque et de la découverte fixent
# l'interface netcfg sur la MAC de la machine via
# `interface=$mac` (netcfg/choose_interface accepte une MAC ; sélection explicite
# PRIORITAIRE sur la détection de lien et sur BOOTIF). En multi-NIC, `interface=
# auto` élisait la 1re interface par nom (carte PCIe enp1s0 < onboard enp2s0) →
# DHCP bloqué si elle n'a pas de câble ; et netcfg n'honore pas BOOTIF seul (sans
# interface=, il prompte). `IPAPPEND 2` reste pour discover.sh (POST même MAC).
# Lit la DB SQLite via sqlite3 CLI. Si la DB n'existe pas (premier boot),
# skip silencieusement (le default reste servi).
set -eu

TFTP_ROOT="${TFTP_ROOT:-/srv/tftp}"
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
BOOTSTRAP_SCRIPTS_DIR="${BOOTSTRAP_SCRIPTS_DIR:-$SCRIPT_DIR}"
DB_PATH=$(python3 "${PXE_APP_DIR:-/app}/database_selection.py") || exit 1
if [ -e /etc/pxe-tools/db.conf ] && [ ! -f "$DB_PATH" ]; then
    echo '[render-per-mac] Base SQLite configurée absente ; menus existants conservés.' >&2
    exit 1
fi
PXELINUX_DIR="$TFTP_ROOT/pxelinux.cfg"

# Lecture ORCHESTRATOR_IP : une valeur vide enregistrée reste vide.
ORCH_IP="${ORCHESTRATOR_IP:-}"
if [ -f "$DB_PATH" ]; then
    if ! db_ip=$(sqlite3 -cmd '.timeout 5000' "$DB_PATH" "SELECT 'present:' || COALESCE(value,'') FROM settings WHERE key='pxe_ip'" 2>/dev/null); then
        echo '[render-per-mac] Base illisible ; menus existants conservés.' >&2
        exit 1
    fi
    case "$db_ip" in present:*) ORCH_IP="${db_ip#present:}" ;; esac
fi
ORCH_IP="${PXE_PROFILE_ADDRESS:-$ORCH_IP}"
if [ -z "$ORCH_IP" ]; then
    echo "[render-per-mac] ORCHESTRATOR_IP absent (DB + env) → skip"
    exit 0
fi
python3 - "$ORCH_IP" <<'PY'
import ipaddress, sys
try:
    if ipaddress.ip_address(sys.argv[1]).version != 4:
        raise ValueError('expected IPv4')
except ValueError:
    raise SystemExit('[render-per-mac] invalid PXE IPv4 address')
PY

KERNEL_OPTS="${KERNEL_OPTS:-language=fr country=FR locale=fr_FR.UTF-8 keymap=fr ipv6.disable=1}"
HTTP_PORT="${PXE_HTTP_PORT:-80}"
case "$HTTP_PORT" in
    *[!0-9]*|??????*) echo '[render-per-mac] port HTTP invalide' >&2; exit 1 ;;
esac
if [ "$HTTP_PORT" -lt 1 ] || [ "$HTTP_PORT" -gt 65535 ]; then
    echo '[render-per-mac] port HTTP invalide' >&2; exit 1
fi
HTTP_AUTHORITY="$ORCH_IP"
if [ "$HTTP_PORT" -ne 80 ]; then HTTP_AUTHORITY="$ORCH_IP:$HTTP_PORT"; fi
ALPINE_BOOT=
if [ "${PXE_RUST_GUIDED:-0}" = 1 ]; then
    ALPINE_BOOT=$(python3 "$SCRIPT_DIR/alpine_service.py" "${HTTP_ROOT:-/srv/http}" amd64)
fi

service_boot() {
    mode="$1"
    fallback="$2"
    if [ -n "$ALPINE_BOOT" ]; then
        alpine_path=${ALPINE_BOOT%% *}
        repository=${ALPINE_BOOT#* }
        base="http://$ORCH_IP/netboot/$alpine_path"
        printf '  KERNEL %s/linux\n  APPEND initrd=%s/initrd.gz ip=dhcp modules=loop,squashfs,sd_mod,usb-storage,nvme,virtio_blk,ahci,vmbus,hv_storvsc alpine_repo=%s modloop=%s/modloop apkovl=%s/service.apkovl.tar.gz pxe_server=%s pxe_service=%s' \
            "$base" "$base" "$repository" "$base" "$base" "$ORCH_IP" "$mode"
        set -f
        for option in $KERNEL_OPTS; do
            case "$option" in console=*) printf ' %s' "$option" ;; esac
        done
        printf '\n'
    else
        base="http://$ORCH_IP/netboot/$DEFAULT_NETBOOT_PATH"
        printf '  KERNEL %s/linux\n  APPEND vga=788 initrd=%s/initrd.gz %s %s\n' \
            "$base" "$base" "$KERNEL_OPTS" "$fallback"
    fi
    printf '  IPAPPEND 2\n'
}

DEFAULT_ARCH="${DEBIAN_ARCH:-amd64}"
case "$DEFAULT_ARCH" in
    ''|*[!a-zA-Z0-9_-]*) echo "[render-per-mac] architecture invalide" >&2; exit 1 ;;
esac

# Chemin netboot par défaut (pour les machines sans install_config_json :
# discovery, wipe, disktest, rescue). Match the static menu: use a downloaded
# direct Debian image for this architecture, never an unrelated ISO extract.
DEFAULT_VERSION=""
if [ -f "$DB_PATH" ]; then
    DEFAULT_VERSION=$(sqlite3 "$DB_PATH" \
    "SELECT version_full FROM os_images
     WHERE distro='debian' AND arch='$DEFAULT_ARCH' AND enabled=1 AND status='downloaded'
       AND COALESCE(extract_method,'direct')='direct'
       AND version_full IS NOT NULL AND version_full!=''
     ORDER BY version_full DESC LIMIT 1" 2>/dev/null || true)
fi
if [ -n "$DEFAULT_VERSION" ]; then
    case "$DEFAULT_VERSION" in *[!a-zA-Z0-9._+-]*|*..*) echo '[render-per-mac] version invalide' >&2; exit 1 ;; esac
    DEFAULT_NETBOOT_PATH="debian/$DEFAULT_VERSION/$DEFAULT_ARCH"
else
    DEFAULT_NETBOOT_PATH="debian/$DEFAULT_ARCH"
fi

# The TFTP root and lock are prepared by root; www-data can unlink menus but
# cannot replace the lock. Hold it through the DB read and all publications.
python3 "$BOOTSTRAP_SCRIPTS_DIR/atomic_publish.py" --prepare-menu "$TFTP_ROOT"
exec 9>"$TFTP_ROOT/.pxe-menu.lock"
flock -w 10 -x 9

if [ ! -f "$DB_PATH" ]; then
    echo "[render-per-mac] DB absente → menus existants conservés"
    exit 0
fi

# Boucle sur les machines via sqlite3. Format de sortie : pipe-separated
# (default sqlite3 sortie). On lit colonne par colonne.
# Format MAC pxelinux : 01-aa-bb-cc-dd-ee-ff (tout lowercase, séparateur tirets).
#
# Valide également les champs historiques du snapshot avant publication.
batch=$(mktemp -d "$TFTP_ROOT/.pxe-menu-batch.XXXXXXXX")
cleanup_batch() { rm -f -- "$batch"/*; rmdir -- "$batch" 2>/dev/null || true; }
trap cleanup_batch EXIT
trap 'exit 1' HUP INT TERM
sqlite3 -cmd '.timeout 5000' -json "$DB_PATH" \
    "SELECT mac, hostname, status, rescue_mode, local_boot_source, inventory_json,
            COALESCE(json_extract(install_config_json, '\$.distro'), '') AS m_distro,
            COALESCE(json_extract(install_config_json, '\$.version_full'), '') AS m_version_full
     FROM machines" > "$batch/rows.json"
python3 "$BOOTSTRAP_SCRIPTS_DIR/validate-pxe-menu-rows.py" \
    "$batch/rows.json" > "$batch/rows.txt"
count=0
while IFS='|' read -r mac hostname_encoded status rescue_mode local_boot_source _snapshot_fields; do
    [ -z "$mac" ] && continue
    hostname=$(printf '%s' "$hostname_encoded" | base64 -d)
    # Normalise MAC : lowercase + tirets (au cas où la DB aurait des colons)
    mac_lc=$(echo "$mac" | tr 'A-Z:' 'a-z-')
    if ! printf '%s\n' "$mac_lc" | grep -Eq '^([0-9a-f]{2}-){5}[0-9a-f]{2}$'; then
        echo '[render-per-mac] invalid MAC; refusing unsafe output path' >&2; exit 1
    fi
    out="$PXELINUX_DIR/01-$mac_lc"
    temporary="$batch/01-$mac_lc"

    # rescue_mode=1 override tout
    if [ "$rescue_mode" = "1" ]; then
        cat > "$temporary" <<EOF
# Géré par pxe-tools-worker (NE PAS éditer)
# Machine ${hostname:-$mac} en mode rescue
DEFAULT rescue
PROMPT 0
TIMEOUT 30
LABEL rescue
  MENU LABEL Mode de recuperation
$(service_boot rescue 'rescue/enable=true')
EOF
        count=$((count + 1))
        continue
    fi

    # Les opérations actives priment. Hors opération, seul un succès PXE ou
    # un choix manuel autorise le boot du disque, quel que soit le statut UI.
    routing_status="$status"
    case "$status" in
        wiping|testing|configured|installing|inventorying) ;;
        *) case "$local_boot_source" in pxe|manual) routing_status=localboot ;; esac ;;
    esac

    case "$routing_status" in
        wiping)
            cat > "$temporary" <<EOF
# Géré par pxe-tools-worker (NE PAS éditer)
# Machine ${hostname:-$mac} en cours de wipe
DEFAULT wipe
PROMPT 0
TIMEOUT 30
LABEL wipe
  MENU LABEL Wipe disques (avant installation)
$(service_boot wipe "auto=true priority=critical url=http://$ORCH_IP/wipe-preseed.cfg?mac=$mac interface=$mac netcfg/dhcp_timeout=30")
EOF
            ;;
        testing)
            cat > "$temporary" <<EOF
# Géré par pxe-tools-worker (NE PAS éditer)
# Machine ${hostname:-$mac} en cours de tests disque
DEFAULT disktest
PROMPT 0
TIMEOUT 30
LABEL disktest
  MENU LABEL Tests disque (smartctl + badblocks)
$(service_boot disktest "auto=true priority=critical url=http://$ORCH_IP/disktest-preseed.cfg?mac=$mac interface=$mac netcfg/dhcp_timeout=30")
EOF
            ;;
        configured|installing)
            cat > "$temporary" <<EOF
# Géré par pxe-tools-worker (NE PAS éditer)
# Machine ${hostname:-$mac} → décision de démarrage HTTP
DEFAULT orchestrated-boot
PROMPT 0
TIMEOUT 30
LABEL orchestrated-boot
  CONFIG http://$HTTP_AUTHORITY/pxe/bios.cfg?mac=$mac
EOF
            ;;
        localboot)
            cat > "$temporary" <<EOF
# Géré par pxe-tools-worker (NE PAS éditer)
# Machine ${hostname:-$mac} → démarrage sur disque
DEFAULT localboot
PROMPT 0
TIMEOUT 30
LABEL localboot
  MENU LABEL Démarrer sur le système installé
  LOCALBOOT 0
EOF
            ;;
        *)
            # discovered, inventorying, unknown, failed → on retombe sur
            # le menu discovery (sonde hardware + ack /api/discovery).
            cat > "$temporary" <<EOF
# Géré par pxe-tools-worker (NE PAS éditer)
# Machine ${hostname:-$mac} status=${status:-unknown} → discovery
DEFAULT discovery
PROMPT 0
TIMEOUT 30
LABEL discovery
  MENU LABEL Hardware Discovery
$(service_boot discovery "auto=true priority=critical url=http://$ORCH_IP/discovery-preseed.cfg interface=$mac netcfg/dhcp_timeout=30")
EOF
            ;;
    esac
    count=$((count + 1))
    echo "[render-per-mac] $out (status=$status, hostname=${hostname:-?})"
done < "$batch/rows.txt"

# All rows and generated files are valid before any existing menu is changed.
for menu in "$batch"/01-*; do
    [ -f "$menu" ] || continue
    python3 "$BOOTSTRAP_SCRIPTS_DIR/atomic_publish.py" "$menu" "$PXELINUX_DIR/${menu##*/}"
done
python3 "$BOOTSTRAP_SCRIPTS_DIR/atomic_publish.py" --clean-menu "$PXELINUX_DIR" "$batch"

echo "[render-per-mac] done"
