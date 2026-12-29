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

resolve_disk() {
    kind=$1 expected=$2 original=$3
    drive='' count=0 present=0
    while read -r name type serial; do
        [ "$type" = disk ] || continue
        present=$((present + 1))
        case "$kind" in
            wwid) actual=$(disk_wwid "$name") ;;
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
        [ -z "$(disk_wwid "$drive")" ]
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
        backing=$(cat "$loop")
        # Un loop peut être la seule trace d’un média dont le montage est masqué.
        [ -e "$backing" ]
        number=$(findmnt -nro MAJ:MIN --target "$backing")
        [ -n "$number" ]
        if printf '%s\n' "$numbers" | grep -Fxq -- "$number"; then exit 1; fi
    done
}

disk_wwid() {
    # Le collecteur ne reconnaît ce WWID que sur les disques Hyper-V.
    disk_name "$1" || return 0
    device="/sys/block/$1/device"
    [ "$(sed 's/[[:space:]]*$//' "$device/vendor" 2>/dev/null)" = Msft ] || return 0
    [ "$(sed 's/[[:space:]]*$//' "$device/model" 2>/dev/null)" = 'Virtual Disk' ] || return 0
    wwid=$(sed 's/^[[:space:]]*//; s/[[:space:]]*$//' "$device/wwid" 2>/dev/null | tr '[:lower:]' '[:upper:]')
    [ "$wwid" != NAA.00000000000000000000000000000000 ] || return 0
    printf '%s\n' "$wwid" | grep -E '^NAA\.[0-9A-F]{32}$' || :
}

reason="Le média d’installation ne peut pas être vérifié"
cmdline=$(cat /proc/cmdline)
# Les entrées générées utilisent HTTP(S). Une source locale peut rester utilisée après démontage.
if printf '%s\n' "$cmdline" | grep -Eq '(^|[[:space:]])(inst\.)?(repo|stage2|ks|dd)=(hd:|cdrom([:/[:space:]]|$)|file:|/dev/)'; then
    exit 1
fi
reason="La liste des disques ne peut pas être lue"
drives=$(lsblk -dnro KNAME,TYPE,SERIAL)
