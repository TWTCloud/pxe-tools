#!/bin/sh
# Wipe boot script — exécuté par partman/early_command du wipe-preseed.
# Rendu DYNAMIQUE par MAC côté serveur (PxeController::wipeScript) : disques,
# modes, action_token, action_id, post_action et wipe_id sont inlinés en clair
# dans le script. Aucun fetch /api/wipe-job → 1 round-trip réseau économisé,
# debug trivial (curl /wipe.sh?mac=X = exactement ce que la machine exécute).
#
# IMPORTANT : tourne dans busybox ash de l'installateur Debian. Pas de bashisms,
# tout en POSIX. Tolérant aux pannes : ne doit JAMAIS faire échouer l'installateur
# (le early_command wrappe déjà avec || true côté preseed).
#
# Checkpoints émis : preseed_loaded_wipe, wipe_script_started, wipe_disks_done,
# puis wipe_reboot_signaled (post_action=reboot) ou wipe_poweroff (sinon).
# Le token + action_id sont injectés au render — un wipe.sh distinct par machine.

ORCH_IP="__PXE_IP__"
API_BASE="http://$ORCH_IP/api"
INTERNAL_API="$API_BASE/internal/checkpoint"

# Params inlinés côté serveur (PxeController::wipeScript)
MAC="__MAC__"
WIPE_ID=__WIPE_ID__

ACTION_TOKEN="__ACTION_TOKEN__"
BOOT_TOKEN="__BOOT_TOKEN__"
ACTION_ID="__ACTION_ID__"
ACTION_TYPE="__ACTION_TYPE__"
POST_ACTION="__POST_ACTION__"

DISKS_PARSED=$(cat <<'PARSED_EOF'
__DISK_LIST__
PARSED_EOF
)
SMARTCTL_URL="http://$ORCH_IP/static-bin/smartctl"
SMARTCTL=""; SMARTCTL_TRIED=0

norm_serial() {
    printf '%s' "$1" | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' | tr 'abcdefghijklmnopqrstuvwxyz' 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'
}
valid_serial() {
    case "$1" in ''|0|UNKNOWN|N/A|NA|NONE|NULL|DEFAULT|"NOT AVAILABLE") return 1 ;; esac
    return 0
}
ensure_smartctl() {
    [ "$SMARTCTL_TRIED" = 1 ] && return 0
    SMARTCTL_TRIED=1
    if SMARTCTL=$(command -v smartctl); then return 0; fi
    if wget -q --timeout=8 -O /tmp/pxe-wipe-smartctl "$SMARTCTL_URL" 2>/dev/null \
        && chmod +x /tmp/pxe-wipe-smartctl 2>/dev/null && /tmp/pxe-wipe-smartctl --version >/dev/null 2>&1; then
        SMARTCTL=/tmp/pxe-wipe-smartctl
    else rm -f /tmp/pxe-wipe-smartctl; fi
}
read_disk_serial() {
    d="$1"; b="${d##*/}"
    for path in "$d/device/serial" "$d/serial" "$d/device/device/serial"; do
        s=$(norm_serial "$(cat "$path" 2>/dev/null)")
        valid_serial "$s" && break
        s=""
    done
    if [ -z "$s" ]; then
        c=$(printf '%s' "$b" | sed -n 's/^\(nvme[0-9][0-9]*\)n[0-9][0-9]*$/\1/p')
        [ -n "$c" ] && s=$(norm_serial "$(cat "/sys/class/nvme/$c/serial" 2>/dev/null)")
        valid_serial "$s" || s=""
    fi
    if [ -z "$s" ]; then
        ensure_smartctl
        [ -n "$SMARTCTL" ] && s=$("$SMARTCTL" -i "/dev/$b" 2>/dev/null | sed -n 's/^[Ss]erial [Nn]umber:[[:space:]]*//p' | head -1)
    fi
    norm_serial "$s"
}
# Même règle que pxe-disk-guard.sh à l'installation : seuls les disques virtuels Hyper-V.
read_disk_wwid() {
    [ "$(norm_serial "$(cat "$1/device/vendor" 2>/dev/null)")" = 'MSFT' ] || return 0
    [ "$(norm_serial "$(cat "$1/device/model" 2>/dev/null)")" = 'VIRTUAL DISK' ] || return 0
    norm_serial "$(cat "$1/device/wwid" 2>/dev/null)"
}
valid_wwid() {
    [ "$1" != 'NAA.00000000000000000000000000000000' ] && printf '%s\n' "$1" | grep -Eq '^NAA\.[0-9A-F]{32}$'
}

# Retrouve le disque dont l'identité est $1 : base64 du numéro de série, « wwid= » puis base64
# du WWID, ou « single= » puis base64 de la taille en octets (seul disque de l'inventaire, sans
# identifiant). Remplit MATCH ; sinon rend 1 et remplit REASON.
find_target() {
    MATCH=""; REASON=""; encoded="$1"; kind=serial; found=""; count=0; present=0
    case "$encoded" in
        ''|-) REASON="aucune identité dans l'inventaire (ni numéro de série, ni WWID, ni seul disque de la machine) : relancez l'inventaire"; return 1 ;;
        wwid=*) kind=wwid; encoded="${encoded#wwid=}" ;;
        single=*) kind=single; encoded="${encoded#single=}" ;;
    esac
    want=$(printf '%s' "$encoded" | base64 -d 2>/dev/null || printf '%s' "$encoded" | base64 -D 2>/dev/null)
    want=$(norm_serial "$want")
    case "$kind" in
        serial) valid_serial "$want" || REASON="numéro de série cible invalide" ;;
        wwid) valid_wwid "$want" || REASON="WWID cible invalide" ;;
        single) case "$want" in ''|0|*[!0-9]*) REASON="taille cible invalide" ;; esac ;;
    esac
    [ -z "$REASON" ] || return 1
    for candidate in /sys/block/*; do
        [ -e "$candidate/size" ] || continue
        candidate_name=$(basename "$candidate")
        case "$candidate_name" in loop*|ram*|dm-*|md*|sr*|fd*|zram*|nbd*|mmcblk*boot*|mmcblk*gp*|mmcblk*rpmb) continue ;; esac
        present=$((present + 1))
        case "$kind" in
            serial) got=$(read_disk_serial "$candidate"); valid_serial "$got" || continue ;;
            wwid) got=$(read_disk_wwid "$candidate"); valid_wwid "$got" || continue ;;
            single) got="$want" ;;
        esac
        [ "$got" = "$want" ] || continue
        found="$candidate_name"; count=$((count + 1))
    done
    if [ "$kind" = single ]; then
        if [ "$present" -ne 1 ]; then
            REASON="disque sans numéro de série ni WWID, et $present disques présents au lieu d'un seul : impossible de savoir lequel effacer"
        elif valid_serial "$(read_disk_serial "/sys/block/$found")" || valid_wwid "$(read_disk_wwid "/sys/block/$found")"; then
            REASON="ce disque a un identifiant, celui de l'inventaire n'en avait pas : relancez l'inventaire"
        elif [ "$(($(get_sectors "$found") * 512))" != "$want" ]; then
            REASON="taille différente de l'inventaire ($want octets attendus) : relancez l'inventaire"
        fi
    elif [ "$count" -eq 0 ]; then
        if [ "$kind" = wwid ]; then REASON="WWID absent, illisible ou différent"; else REASON="numéro de série absent, illisible ou différent"; fi
    elif [ "$count" -ne 1 ]; then
        if [ "$kind" = wwid ]; then REASON="WWID ambigu"; else REASON="numéro de série ambigu"; fi
    fi
    [ -z "$REASON" ] || return 1
    MATCH="$found"
}

# checkpoint : POST best-effort vers /api/internal/checkpoint avec Bearer auth.
# Silencieux, ne fait JAMAIS échouer (|| true à chaque étape). Skip si pas
# d'action parent (wipe legacy sans action_id).
checkpoint() {
    code="$1"
    level="${2:-}"
    [ -z "$ACTION_TOKEN" ] && return 0
    [ -z "$MAC" ] && return 0
    level_param=""
    [ "$level" = "error" ] && level_param="&level=error"
    wget -q --header="Authorization: Bearer $ACTION_TOKEN" \
        --post-data='' \
        -O /dev/null \
        "$INTERNAL_API?mac=$MAC&code=$code$level_param" 2>/dev/null || true
}

log_line() {
    msg="[$(date +%H:%M:%S)] $1"
    echo "$msg"
    if [ "$WIPE_ID" -gt 0 ] 2>/dev/null; then
        wget -q -O /dev/null --post-data="$msg" --header="Content-Type: text/plain; charset=utf-8" \
            --header="Authorization: Bearer $BOOT_TOKEN" \
            "$API_BASE/wipe-progress?wipe_id=$WIPE_ID&mac=$MAC" 2>/dev/null || true
    fi
}

echo "================================================================"
echo " Wipe boot — mac=$MAC wipe_id=$WIPE_ID"
echo "================================================================"

# preseed_loaded_wipe est conceptuellement "preseed Debian a démarré le wipe" —
# on l'émet ici (pas dans wipe-preseed.cfg early_command) car wipe-preseed.cfg
# est statique côté template ; wipe.sh est le 1er endroit où on a token + mac
# + action_id simultanément côté machine.
checkpoint "preseed_loaded_wipe"
checkpoint "wipe_script_started"

n_disks=$(echo "$DISKS_PARSED" | grep -c '|' || echo 0)
log_line "Wipe job #$WIPE_ID démarré ($n_disks disque(s))"
log_line "Cibles : $(echo "$DISKS_PARSED" | tr '\n' ' ')"

# ---- Helper : détection SSD/NVMe (rotational=0 ET discard_max_bytes>0) ----
is_ssd_or_nvme() {
    blk_name=$(basename "$1")
    rota=$(cat "/sys/block/$blk_name/queue/rotational" 2>/dev/null)
    disc=$(cat "/sys/block/$blk_name/queue/discard_max_bytes" 2>/dev/null)
    [ "$rota" = "0" ] && [ -n "$disc" ] && [ "$disc" -gt 0 ] 2>/dev/null
}

# Taille en secteurs de 512 octets (unité de /sys/block/*/size) ; 0 si illisible.
get_sectors() {
    sectors=$(cat "/sys/block/$(basename "$1")/size" 2>/dev/null)
    case "$sectors" in ''|*[!0-9]*) echo 0 ;; *) echo "$sectors" ;; esac
}

# ---- Wipe progress monitor : lit /proc/$PID/io (wchar) toutes les 10s -----
monitor_dd() {
    dd_pid=$1
    label=$2
    total_mb=$3
    last_report=0
    while kill -0 "$dd_pid" 2>/dev/null; do
        sleep 10
        if [ -r "/proc/$dd_pid/io" ]; then
            wchar=$(awk '/^wchar:/{print $2}' "/proc/$dd_pid/io" 2>/dev/null)
            if [ -n "$wchar" ] && [ "$wchar" -gt 0 ] 2>/dev/null; then
                mb_done=$((wchar / 1024 / 1024))
                pct="?"
                if [ "$total_mb" -gt 0 ] 2>/dev/null; then
                    pct=$((mb_done * 100 / total_mb))
                fi
                if [ "$mb_done" != "$last_report" ]; then
                    log_line "  $label : $mb_done / $total_mb MB (${pct}%)"
                    last_report=$mb_done
                fi
            fi
        fi
    done
}

# Zéros sur $DISK : taille de bloc $1, position $2, nombre de blocs $3, libellé $4,
# Mo à suivre $5 (0 = passe trop courte pour être suivie). La longueur est
# toujours exacte : dd ne bute jamais sur la fin du disque, donc tout code non
# nul est une vraie erreur d'écriture.
write_zeros() {
    [ "$3" -gt 0 ] || return 0
    dd if=/dev/zero of="$DISK" bs="$1" seek="$2" count="$3" conv=fsync 2>/tmp/dd.err &
    DDPID=$!
    [ "$5" -gt 0 ] && monitor_dd $DDPID "  $4 ($DISK)" "$5"
    wait $DDPID
    rc=$?
    if [ "$rc" -ne 0 ]; then
        log_line "  [ERREUR] $4 sur $DISK : dd rc=$rc : $(head -3 /tmp/dd.err 2>/dev/null)"
        disk_ok=0
    fi
}

# Le disque entier, jusqu'au dernier secteur.
write_zeros_full() {
    write_zeros 1M 0 "$SIZE_MB" full "$SIZE_MB"
    write_zeros 512 $((SIZE_MB * 2048)) $((SECTORS % 2048)) full-end 0
}

# ---- Wipe principal --------------------------------------------------------
overall_status="success"

# Vérifie TOUTES les cibles avant le premier dd/blkdiscard. Une seule identité
# absente, ambiguë ou différente annule l'ensemble du job avant toute écriture.
VERIFIED_DISKS=""
while IFS='|' read -r CHECK_DISK CHECK_MODE CHECK_IDENTITY; do
    [ -z "$CHECK_DISK" ] && continue
    if ! find_target "$CHECK_IDENTITY"; then
        log_line "[BLOCKED] $CHECK_DISK : $REASON"
        overall_status="failed"
        continue
    fi
    VERIFIED_DISKS="$VERIFIED_DISKS/dev/$MATCH|$CHECK_MODE|$CHECK_IDENTITY
"
done <<HEREDOC_PREFLIGHT_DISKS
$DISKS_PARSED
HEREDOC_PREFLIGHT_DISKS
if [ "$overall_status" = "success" ]; then
    DISKS_PARSED="$VERIFIED_DISKS"
else
    DISKS_PARSED=""
fi

# Itère sur les tuples "name|mode|identité" validés ci-dessus. Heredoc (pas
# pipe) pour que la boucle while tourne dans LE MÊME shell — sinon
# overall_status="failed" serait perdu (sous-shell d'un pipe).
while IFS='|' read -r DISK DISK_MODE DISK_IDENTITY; do
    [ -z "$DISK" ] && continue
    if [ ! -b "$DISK" ]; then
        log_line "[SKIP] $DISK : block device introuvable"
        overall_status="failed"
        continue
    fi

    if ! find_target "$DISK_IDENTITY"; then
        log_line "[BLOCKED] $DISK : $REASON"
        overall_status="failed"
        continue
    fi
    if [ "$DISK" != "/dev/$MATCH" ]; then
        log_line "Disque remappé par son identité : $DISK → /dev/$MATCH"
        DISK="/dev/$MATCH"
    fi

    SECTORS=$(get_sectors "$DISK")
    SIZE_MB=$((SECTORS / 2048))
    log_line "Disque $DISK (mode=$DISK_MODE) : ${SIZE_MB} MB"
    if [ "$SECTORS" -eq 0 ]; then
        log_line "[BLOCKED] $DISK : taille illisible"
        overall_status="failed"
        continue
    fi

    if is_ssd_or_nvme "$DISK"; then
        DISK_TYPE="SSD/NVMe (TRIM-capable)"
    else
        DISK_TYPE="HDD"
    fi
    log_line "  Type : $DISK_TYPE"

    disk_ok=1
    case "$DISK_MODE:$DISK_TYPE" in
        partial:*)
            # 10 GB début + 4 GB fin (casse GPT primary + secondary)
            log_line "  Wipe partiel : 10 GB début + 4 GB fin"
            HEAD_MB=10240
            [ "$SIZE_MB" -lt "$HEAD_MB" ] && HEAD_MB=$SIZE_MB
            TAIL_MB=4096
            [ "$SIZE_MB" -lt "$TAIL_MB" ] && TAIL_MB=$SIZE_MB
            write_zeros 1M 0 "$HEAD_MB" partial-start "$HEAD_MB"
            write_zeros 1M $((SIZE_MB - TAIL_MB)) "$TAIL_MB" partial-end "$TAIL_MB"
            # Reste de moins de 1 Mo : c'est là que se trouve le GPT de secours.
            write_zeros 512 $((SIZE_MB * 2048)) $((SECTORS % 2048)) last-sectors 0
            ;;

        "full:SSD/NVMe (TRIM-capable)")
            log_line "  Wipe complet via blkdiscard (TRIM)"
            if blkdiscard "$DISK" 2>/tmp/bd.err; then
                log_line "  ✓ blkdiscard OK sur $DISK"
            else
                log_line "  [WARN] blkdiscard a échoué : $(head -2 /tmp/bd.err 2>/dev/null)"
                log_line "  Fallback dd zeros sur tout le disque"
                write_zeros_full
            fi
            ;;

        full:HDD)
            log_line "  Wipe complet via dd zeros (HDD : peut être très long)"
            write_zeros_full
            ;;
        *)
            log_line "  [SKIP] mode='$DISK_MODE' inconnu pour $DISK ($DISK_TYPE)"
            disk_ok=0
            ;;
    esac
    if [ "$disk_ok" = 1 ]; then
        log_line "  ✓ Effacement terminé sur $DISK"
    else
        log_line "  [ERREUR] Effacement incomplet sur $DISK"
        overall_status="failed"
    fi
done <<HEREDOC_DISKS
$DISKS_PARSED
HEREDOC_DISKS

log_line "Wipe job #$WIPE_ID terminé (status=$overall_status)"

if [ "$overall_status" = "success" ]; then
    checkpoint "wipe_disks_done"
else
    checkpoint "wipe_disks_done" "error"
fi

# Checkpoint final — code différent selon post_action :
#   - wipe_only  → wipe_poweroff (action s'arrête, pas de chain install)
#   - reinstall  → wipe_reboot_signaled (chain consomme l'install_config et
#                  la machine reboote vers la phase install)
# L'émettre avant wipe-end : cet appel peut rendre l'action terminale et
# l'endpoint checkpoint rejette alors les pings suivants.
if [ "$POST_ACTION" = "reboot" ]; then
    checkpoint "wipe_reboot_signaled"
else
    checkpoint "wipe_poweroff"
fi

# ---- POST end --------------------------------------------------------------
wget -q -O /dev/null --header="Authorization: Bearer $BOOT_TOKEN" \
    "$API_BASE/wipe-end?wipe_id=$WIPE_ID&mac=$MAC&status=$overall_status" 2>/dev/null || true

echo "================================================================"
case "$POST_ACTION" in
    reboot)
        echo " Redémarrage dans 5 secondes..."
        sleep 5
        reboot -f 2>/dev/null
        ;;
    *)
        echo " Extinction dans 5 secondes..."
        sleep 5
        ;;
esac
echo "================================================================"
poweroff -f 2>/dev/null
halt -p 2>/dev/null
halt -f 2>/dev/null
exit 0
