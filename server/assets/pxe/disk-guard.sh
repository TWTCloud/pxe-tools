#!/bin/sh
# usage : pxe-disk-guard.sh <remap|strict> <url-ping> <bootdev> <smartctl-url> <chemin:[wwid=|single=]base64|->...
SYS="${PXE_GUARD_SYSFS:-/sys/block}"
SYSROOT="${PXE_GUARD_SYSROOT:-/sys}"
EXPECTED_BOOT_MODE='__BOOTMODE__'
TOKEN='__TOKEN__'
MODE="$1"; PING="$2"; BOOTDEV="$3"; SMARTCTL_URL="$4"; shift 4
SMARTCTL=""; SMARTCTL_TRIED=0
ensure_smartctl() {
    [ "$SMARTCTL_TRIED" = 1 ] && return 0
    SMARTCTL_TRIED=1
    [ -n "$SMARTCTL_URL" ] || return 0
    if "${PXE_GUARD_WGET:-/usr/bin/wget}" -q --timeout=8 -O /tmp/pxe-guard-smartctl "$SMARTCTL_URL" 2>/dev/null \
        && chmod +x /tmp/pxe-guard-smartctl 2>/dev/null && /tmp/pxe-guard-smartctl --version >/dev/null 2>&1; then
        SMARTCTL=/tmp/pxe-guard-smartctl
    else rm -f /tmp/pxe-guard-smartctl; fi
}
norm() { printf '%s' "$1" | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' | tr 'abcdefghijklmnopqrstuvwxyz' 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'; }
valid_serial() {
    case "$1" in ''|0|UNKNOWN|N/A|NA|NONE|NULL|DEFAULT|"NOT AVAILABLE") return 1 ;; esac
    return 0
}
serial_for() {
    d="$1"; b="${d##*/}"
    s=""
    # Les contrôleurs n'exposent pas tous la série au même niveau de sysfs.
    for serial_path in "$d/device/serial" "$d/serial" "$d/device/device/serial"; do
        candidate=$(norm "$(cat "$serial_path" 2>/dev/null)")
        if valid_serial "$candidate"; then s="$candidate"; break; fi
    done
    if [ -z "$s" ]; then
        c=$(printf '%s' "$b" | sed -n 's/^\(nvme[0-9][0-9]*\)n[0-9][0-9]*$/\1/p')
        [ -n "$c" ] && s=$(norm "$(cat "$SYSROOT/class/nvme/$c/serial" 2>/dev/null)")
        valid_serial "$s" || s=""
    fi
    if [ -z "$s" ]; then
        ensure_smartctl
        [ -n "$SMARTCTL" ] && s=$("$SMARTCTL" -i "/dev/$b" 2>/dev/null | sed -n 's/^[Ss]erial [Nn]umber:[[:space:]]*//p' | head -1)
    fi
    norm "$s"
}
wwid_for() {
    d="$1"
    # Only the Hyper-V synthetic SCSI device class validated by the collector.
    [ "$(norm "$(cat "$d/device/vendor" 2>/dev/null)")" = 'MSFT' ] || return 0
    [ "$(norm "$(cat "$d/device/model" 2>/dev/null)")" = 'VIRTUAL DISK' ] || return 0
    norm "$(cat "$d/device/wwid" 2>/dev/null)"
}
valid_wwid() {
    [ "$1" != 'NAA.00000000000000000000000000000000' ] && printf '%s\n' "$1" | grep -Eq '^NAA\.[0-9A-F]{32}$'
}
report() {
    [ -n "$PING" ] || return 0
    "${PXE_GUARD_WGET:-/usr/bin/wget}" -q --timeout=5 -O /dev/null --header="Authorization: Bearer $TOKEN" "$PING&phase=disk-guard&status=$1&message=$(printf '%s' "$2" | tr ' /' '+_')" 2>/dev/null || true
}
# L'erreur validée, D-I continue : sans disque il ne partitionne rien, mais propose encore de monter
# la grappe sur les anciens noms de la recette, qui désignent peut-être un disque étranger.
refuse() {
    if ! debconf-set partman-auto/disk /dev/pxe-disque-introuvable; then
        logger -t pxe-disk-guard "cible-partman-non-invalidee"
    fi
    debconf-set partman-auto-raid/recipe ''
    logger -t pxe-disk-guard "$1"
    report failed "$1"
    exit 1
}
partition_prefix() { case "$1" in *[0-9]) printf '%sp' "$1" ;; *) printf '%s' "$1" ;; esac; }
# Deux disques peuvent échanger leurs noms : chaque ancien nom devient d'abord un rang, puis le
# nouveau nom. Un disque étranger à la grappe dans la valeur fait échouer la réécriture.
rename_disks() {
    value="$1 "; rank=0
    for pair in $pairs; do
        rank=$((rank + 1)); old="${pair%%=*}"
        value=$(printf '%s' "$value" | sed "s,$(partition_prefix "$old")\([0-9][0-9]*\)\([ #]\),@$rank:\1@\2,g; s,$old\([ #]\),@$rank@\1,g")
    done
    case "$value" in */dev/*) return 1 ;; esac
    rank=0
    for pair in $pairs; do
        rank=$((rank + 1)); new="${pair#*=}"
        value=$(printf '%s' "$value" | sed "s,@$rank:\([0-9]*\)@,$(partition_prefix "$new")\1,g; s,@$rank@,$new,g")
    done
    printf '%s' "$value" | sed 's/^ *//; s/  */ /g; s/ $//'
}
debconf_replace() { debconf-set "$1" "$2" && [ "$(debconf-get "$1")" = "$2" ]; }
if [ -n "$EXPECTED_BOOT_MODE" ]; then
    actual_boot_mode=bios
    [ -d "$SYSROOT/firmware/efi" ] && actual_boot_mode=uefi
    if [ "$actual_boot_mode" != "$EXPECTED_BOOT_MODE" ]; then
        refuse "firmware-refuse-attendu-$EXPECTED_BOOT_MODE-observe-$actual_boot_mode"
    fi
fi
final_list=""; new_boot="$BOOTDEV"; bad=""; changes=""; target_count=0; diagnostic=""; pairs=""
for spec in "$@"; do
    path="${spec%%:*}"; encoded="${spec#*:}"; target_count=$((target_count + 1))
    case "$path" in /dev/[A-Za-z0-9]*) ;; *) bad="$bad $path"; diagnostic="chemin-cible-invalide"; continue ;; esac
    if [ "$encoded" = "-" ] || [ -z "$encoded" ]; then bad="$bad $path"; diagnostic="identite-absente-de-l-inventaire"; continue; fi
    kind=serial
    case "$encoded" in
        wwid=*) kind=wwid; encoded="${encoded#wwid=}" ;;
        # Seul disque de l'inventaire, sans numéro de série ni WWID : sa taille en octets.
        single=*) kind=single; encoded="${encoded#single=}" ;;
    esac
    decoded=$(printf '%s' "$encoded" | base64 -d 2>/dev/null || printf '%s' "$encoded" | base64 -D 2>/dev/null)
    want=$(norm "$decoded")
    if [ "$kind" = wwid ]; then
        if ! valid_wwid "$want"; then bad="$bad $path"; diagnostic="wwid-cible-invalide"; continue; fi
    elif [ "$kind" = single ]; then
        case "$want" in ''|0|*[!0-9]*) bad="$bad $path"; diagnostic="taille-cible-invalide"; continue ;; esac
    elif ! valid_serial "$want"; then bad="$bad $path"; diagnostic="numero-serie-cible-invalide"; continue; fi
    found=""; count=0; present=0
    for d in "$SYS"/*; do
        b="${d##*/}"
        case "$b" in loop*|ram*|dm-*|md*|sr*|fd*|zram*|nbd*|mmcblk*boot*|mmcblk*gp*|mmcblk*rpmb) continue ;; esac
        [ -e "$d/size" ] || continue
        present=$((present + 1))
        if [ "$kind" = single ]; then
            got="$want"
        elif [ "$kind" = wwid ]; then
            got=$(wwid_for "$d")
            valid_wwid "$got" || continue
        else
            got=$(serial_for "$d")
            valid_serial "$got" || continue
        fi
        [ "$got" = "$want" ] || continue
        found="$b"; count=$((count + 1))
    done
    refusal=""
    if [ "$kind" = single ]; then
        if [ "$present" -ne 1 ]; then
            refusal="disque-sans-identifiant-et-$present-disques-presents"
        elif valid_serial "$(serial_for "$SYS/$found")" || valid_wwid "$(wwid_for "$SYS/$found")"; then
            refusal="identifiant-absent-de-l-inventaire"
        else
            sectors=$(cat "$SYS/$found/size" 2>/dev/null)
            case "$sectors" in ''|*[!0-9]*) sectors=0 ;; esac
            [ "$((sectors * 512))" = "$want" ] || refusal="taille-differente-de-l-inventaire"
        fi
    fi
    if [ -n "$refusal" ]; then
        bad="$bad $path"; diagnostic="$refusal"
    elif [ "$count" -ne 1 ]; then
        bad="$bad $path"
        case "$kind:$count" in
            wwid:0) diagnostic="wwid-absent" ;;
            wwid:*) diagnostic="wwid-en-double" ;;
            *:0) diagnostic="numero-absent-illisible-ou-different" ;;
            *) diagnostic="numero-serie-ambigu" ;;
        esac
    # Le WWID fait foi : un numéro de série ne suffit pas à suivre un disque qui en montre un.
    elif [ "$MODE" = strict ] && [ "$kind" != wwid ] && [ "/dev/$found" != "$path" ] && valid_wwid "$(wwid_for "$SYS/$found")"; then
        bad="$bad $path"; diagnostic="wwid-non-releve-a-l-inventaire"
    else
        case "$final_list " in *" /dev/$found "*) bad="$bad $path"; diagnostic="disque-designe-deux-fois"; continue ;; esac
        final_list="$final_list /dev/$found"; pairs="$pairs $path=/dev/$found"
        [ "/dev/$found" != "$path" ] && changes="$changes $path=/dev/$found"
        [ "$BOOTDEV" = "$path" ] && new_boot="/dev/$found"
    fi
done
[ -z "$bad" ] || refuse "identite-refusee-$diagnostic:$bad"
[ "$target_count" -gt 0 ] || refuse "aucun-disque-cible-avec-identite"
# Les autres installateurs n'ont pas Debconf : seule l'identité compte, au chemin prévu.
if [ "$BOOTDEV" = - ]; then
    [ -z "$changes" ] || refuse "identite-refusee-chemin-different:$changes"
    exit 0
fi
if [ "$MODE" = strict ] && [ -n "$changes" ]; then
    # La recette de la grappe nomme ses partitions : un ancien nom y désignerait un autre disque.
    recipe=$(debconf-get partman-auto-raid/recipe)
    if [ -z "$recipe" ] || ! new_recipe=$(rename_disks "$recipe") || ! new_boot=$(rename_disks "$BOOTDEV"); then
        refuse "identite-refusee-recette-raid-absente-ou-non-remappable:$changes"
    fi
    # Tant que tout n'est pas réécrit, partman ne doit trouver aucun disque.
    debconf-set partman-auto/disk /dev/pxe-disque-introuvable
    if ! debconf_replace partman-auto-raid/recipe "$new_recipe" \
        || { [ "$new_boot" != "$BOOTDEV" ] && ! debconf_replace grub-installer/bootdev "$new_boot"; }; then
        refuse "identite-refusee-reecriture-debconf-incomplete:$changes"
    fi
elif [ "$new_boot" != "$BOOTDEV" ]; then
    debconf-set grub-installer/bootdev "$new_boot" || refuse "debconf-refuse-grub-installer/bootdev"
fi
# Avec « default », grub-installer prend le premier disque de la machine, même étranger au plan, et
# échoue s'il n'a pas de table de partitions, y compris en UEFI où grub-install ignore ce disque.
if [ "$BOOTDEV" = default ]; then
    first="${final_list# }"
    debconf-set grub-installer/bootdev "${first%% *}" || refuse "debconf-refuse-grub-installer/bootdev"
fi
debconf-set partman-auto/disk "${final_list# }" || refuse "debconf-refuse-partman-auto/disk"
logger -t pxe-disk-guard "identite confirmee :$final_list remappes:$changes"
report success "identite confirmee:$final_list remappes:$changes"
exit 0
