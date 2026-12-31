# SPDX-License-Identifier: AGPL-3.0-only

disk_name() {
    printf '%s\n' "$1" | grep -Eq '^((sd|hd|vd|xvd)[a-z]+|nvme[0-9]+n[0-9]+|mmcblk[0-9]+)$'
}

serial_value() {
    value=$(printf '%s' "$1" | sed 's/^[[:space:]]*//; s/[[:space:]]*$//' | tr '[:lower:]' '[:upper:]')
    case "$value" in
        ''|0|UNKNOWN|N/A|NA|NONE|NULL|DEFAULT|'NOT AVAILABLE') ;;
        *) printf '%s' "$value" ;;
    esac
}

disk_serial() {
    disk_name "$1" || return 0
    block="/sys/block/$1"
    for path in "$block/device/serial" "$block/serial" "$block/device/device/serial" "/sys/class/nvme/${1%n*}/serial"; do
        [ -r "$path" ] || continue
        value=$(serial_value "$(cat "$path")")
        if [ -n "$value" ]; then printf '%s' "$value"; return; fi
    done
}

loop_file_matches() (
    backing=$1 number=$2 inode=$3
    if [ "${alma8_stage2_python:-}" = yes ]; then
        # Le système live AlmaLinux 8 ne contient plus stat après le changement de racine.
        [ "$(/usr/libexec/platform-python -c '
import os, sys
metadata = os.stat(sys.argv[1])
print("{}:{} {}".format(os.major(metadata.st_dev), os.minor(metadata.st_dev), metadata.st_ino))
' "$backing")" = "$number $inode" ]
        return
    fi
    if [ "${detached_live_rootfs:-}" != yes ]; then
        [ "$(stat -Lc '%Hd:%Ld %i' -- "$backing")" = "$number $inode" ]
        return
    fi
    # Les anciennes versions de GNU stat ne connaissent pas %Hd et %Ld.
    printf '%s\n' "$number" | grep -Eq '^(0|[1-9][0-9]{0,3}):(0|[1-9][0-9]{0,6})$' || return 1
    major=${number%:*} minor=${number#*:}
    [ "$major" -lt 4096 ] && [ "$minor" -lt 1048576 ] || return 1
    device=$(( (major << 8) | (minor & 255) | ((minor & ~255) << 12) ))
    [ "$(stat -Lc '%d %i' -- "$backing")" = "$device $inode" ]
)

check_detached_live_rootfs() (
    number=$1 inode=$2
    parent="/sys/dev/block/$number"
    [ "$(cat "$parent/ro")" = 1 ] || return 1
    parent_path=$(readlink -f -- "$parent") || return 1
    loop_name=${parent_path##*/}
    printf '%s\n' "$loop_name" | grep -Eq '^loop[0-9]+$' || return 1
    [ "$(cat "/sys/block/$loop_name/dev")" = "$number" ] || return 1
    parent_backing=$(cat "$parent/loop/backing_file") || return 1
    case "$parent_backing" in
        /initramfs/squashed.img|/run/initramfs/squashed.img) ;;
        *) return 1 ;;
    esac
    check_loop_media "/sys/block/$loop_name/loop/backing_file" ram || return 1

    temporary=$(mktemp -d /run/twt-deploy-stage2.XXXXXX) || return 1
    if ! mount -t squashfs -o ro,nosuid,nodev,noexec -- "/dev/$loop_name" "$temporary"; then
        rmdir -- "$temporary"
        return 1
    fi
    rootfs="$temporary/LiveOS/rootfs.img"
    verified=1
    if [ -f "$rootfs" ] && [ ! -L "$temporary/LiveOS" ] && [ ! -L "$rootfs" ] &&
        loop_file_matches "$rootfs" "$number" "$inode" &&
        [ "$(findmnt -nro MAJ:MIN,FSTYPE --target "$rootfs")" = "$number squashfs" ]; then
        verified=0
    fi
    umount -- "$temporary" && rmdir -- "$temporary" || return 1
    return "$verified"
)

check_loop_media() (
    loop_path=$1
    backing=$(cat "$loop_path") || return 1
    # Dracut peut déplacer le stage2 conservé en RAM pendant le changement de racine.
    if [ "$backing" = /initramfs/squashed.img ] && [ ! -e "$backing" ]; then
        backing=/run/initramfs/squashed.img
    fi
    loop_device=${loop_path%/loop/backing_file}
    identity=$(losetup -ln -O BACK-MAJ:MIN,BACK-INO "/dev/${loop_device##*/}") || return 1
    # Le chemin seul ne prouve pas que le fichier est encore celui que le noyau utilise.
    read -r number inode rest <<EOF_LOOP
$identity
EOF_LOOP
    [ -n "$number" ] && [ -n "$inode" ] && [ -z "$rest" ] || return 1
    if [ "${detached_live_rootfs:-}" = yes ] && [ "$backing" = /LiveOS/rootfs.img ] && [ ! -e "$backing" ]; then
        check_detached_live_rootfs "$number" "$inode"
        return
    fi
    [ -f "$backing" ] && loop_file_matches "$backing" "$number" "$inode" || return 1
    mount=$(findmnt -nro MAJ:MIN,FSTYPE --target "$backing") || return 1
    case "$mount" in
        "$number tmpfs"|"$number ramfs") return 0 ;;
        # Le système de fichiers imbriqué est sur un loop également vérifié par resolve_disk.
        "$number squashfs") [ "${2:-}" != ram ] && [ -r "/sys/dev/block/$number/loop/backing_file" ] ;;
        *) return 1 ;;
    esac
)

resolve_disk() {
    kind=$1 expected=$2 original=$3
    drive='' count=0 present=0
    while read -r name type serial; do
        [ "$type" = disk ] || continue
        present=$((present + 1))
        case "$kind" in
            wwid)
                if ! actual=$(disk_wwid "$name"); then
                    reason="Le WWID du disque /dev/$name est illisible ou ambigu"
                    exit 1
                fi
                ;;
            single) actual=$expected ;;
            *)
                udev=$(serial_value "$serial")
                actual=$(disk_serial "$name")
                [ "$actual" = "$expected" ] || [ "$udev" = "$expected" ] || continue
                if [ -n "$actual" ] && [ -n "$udev" ] && [ "$actual" != "$udev" ]; then
                    reason="Le numéro de série du disque prévu pour /dev/$original est incohérent"
                    exit 1
                fi
                actual=$expected
                ;;
        esac
        [ "$actual" = "$expected" ] || continue
        drive=$name
        found_serial=$serial
        count=$((count + 1))
    done <<EOF_DISKS
$drives
EOF_DISKS
    if [ "$kind" = single ] && [ "$present" -ne 1 ]; then
        reason="Le disque sans identifiant n’est plus le seul disque de l’appareil"
        exit 1
    fi
    if [ "$count" -eq 0 ]; then
        reason="Aucun disque ne porte l’identifiant prévu pour /dev/$original"
        exit 1
    elif [ "$count" -ne 1 ]; then
        reason="Plusieurs disques portent l’identifiant prévu pour /dev/$original"
        exit 1
    fi
    reason="Le nom du disque trouvé est invalide"
    disk_name "$drive"

    if [ "$kind" = single ]; then
        reason="Le disque seul a changé de chemin, de taille ou possède un identifiant"
        [ "$drive" = "$original" ]
        [ -z "$(serial_value "$found_serial")" ]
        [ -z "$(disk_serial "$drive")" ]
        actual=$(disk_wwid "$drive")
        [ -z "$actual" ]
        [ "$(lsblk -bdnro SIZE "/dev/$drive")" = "$expected" ]
    fi

    reason="Le disque /dev/$drive est amovible ou son état ne peut pas être vérifié"
    [ "$(cat "/sys/block/$drive/removable")" = 0 ]
    reason="Le disque /dev/$drive est utilisé par le média d’installation ou son état ne peut pas être vérifié"
    mounted=$(lsblk -nro MOUNTPOINT "/dev/$drive")
    [ -z "$mounted" ]
    formats=$(lsblk -nro FSTYPE "/dev/$drive")
    if printf '%s\n' "$formats" | grep -Eq '^(iso9660|udf)$'; then exit 1; fi
    numbers=$(lsblk -nro MAJ:MIN "/dev/$drive")
    [ -n "$numbers" ]
    for loop in /sys/block/loop*/loop/backing_file; do
        [ -e "$loop" ] || continue
        # Un loop peut être la seule trace d’un média dont le montage est masqué.
        if [ "${require_ram_stage2:-}" = yes ]; then
            check_loop_media "$loop"
        else
            backing=$(cat "$loop")
            [ -e "$backing" ]
            number=$(findmnt -nro MAJ:MIN --target "$backing")
            [ -n "$number" ]
            if printf '%s\n' "$numbers" | grep -Fxq -- "$number"; then exit 1; fi
        fi
    done
}

disk_wwid() {
    # Le collecteur ne reconnaît ce WWID que sur les disques Hyper-V.
    disk_name "$1" || return 0
    device="/sys/block/$1/device"
    [ "$(sed 's/[[:space:]]*$//' "$device/vendor" 2>/dev/null)" = Msft ] || return 0
    [ "$(sed 's/[[:space:]]*$//' "$device/model" 2>/dev/null)" = 'Virtual Disk' ] || return 0
    wwid=$(sed 's/^[[:space:]]*//; s/[[:space:]]*$//' "$device/wwid" 2>/dev/null | tr '[:lower:]' '[:upper:]')
    case "$wwid" in
        'T10.MSFT '*)
            [ "${hyperv_udev_wwid:-}" = yes ] || return 0
            # Le noyau EL8 préfère le descripteur T10 au NAA du même VPD SCSI.
            properties=$(udevadm info -q property -n "/dev/$1") || return 1
            extended=$(printf '%s\n' "$properties" | awk '
                /^ID_WWN_WITH_EXTENSION=/ { count++; sub(/^ID_WWN_WITH_EXTENSION=/, ""); value = $0 }
                END { if (count != 1) exit 1; print value }
            ') || return 1
            extended=$(printf '%s' "$extended" | tr '[:lower:]' '[:upper:]')
            case "$extended" in 0X*) ;; *) return 1 ;; esac
            printf 'NAA.%s\n' "${extended#0X}" | grep -E '^NAA\.60022480[0-9A-F]{24}$'
            return
            ;;
    esac
    [ "$wwid" != NAA.00000000000000000000000000000000 ] || return 0
    printf '%s\n' "$wwid" | grep -E '^NAA\.[0-9A-F]{32}$' || :
}

reason="Le média d’installation ne peut pas être vérifié"
cmdline=$(cat /proc/cmdline)
# Les entrées générées utilisent HTTP(S). Une source locale peut rester utilisée après démontage.
if printf '%s\n' "$cmdline" | grep -Eq '(^|[[:space:]])(inst\.)?(repo|stage2|ks|dd)=(hd:|cdrom([:/[:space:]]|$)|file:|/dev/)'; then
    exit 1
fi
if printf '%s\n' "$cmdline" | grep -Eo '(^|[[:space:]])root=live:[^[:space:]]*' |
    grep -Evq '^[[:space:]]*root=live:https://[^[:space:]]+$'; then
    exit 1
fi
reason="La liste des disques ne peut pas être lue"
drives=$(lsblk -dnro KNAME,TYPE,SERIAL)
