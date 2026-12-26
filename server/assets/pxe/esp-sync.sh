#!/bin/sh
# Posé par PXE Tools : une partition EFI sur chaque disque de la grappe qui porte /boot.
# Debian n’entretient que celle montée sur /boot/efi. Chacune est refaite depuis les paquets
# installés, jamais depuis une autre : un disque revenu en retard ne rétrograde rien.
set -u
SYS=${PXE_ESP_SYSFS:-/sys/class/block}
ESP_MOUNT=${PXE_ESP_MOUNT:-/boot/efi}
ESP_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b

report() { echo "PXE Tools : $1" >&2; }

array=$(findmnt -no SOURCE /boot || findmnt -no SOURCE /) || exit 1
array=$(readlink -f "$array")
partitions=
for member in "$SYS/${array##*/}/slaves/"*; do
    disk=$(dirname "$(readlink -f "$member")")
    disk=${disk##*/}
    for entry in "$SYS/$disk/$disk"*; do
        [ -f "$entry/partition" ] || continue
        partition=/dev/${entry##*/}
        [ "$(blkid -p -s PART_ENTRY_TYPE -o value "$partition")" = "$ESP_TYPE" ] &&
            partitions="$partitions $partition"
    done
done
# Les noms de périphériques ne contiennent ni espace ni caractère de motif.
# shellcheck disable=SC2086
set -- $partitions
if [ "$#" -eq 0 ]; then
    report 'aucune partition EFI sur les disques de la grappe.'
    exit 1
fi

# Sans le disque habituel, les mises à jour de Debian écrivent sur la partition d’un autre.
if ! mountpoint -q "$ESP_MOUNT"; then
    for partition; do
        mount -t vfat -o umask=0077 "$partition" "$ESP_MOUNT" && break
    done
fi

# dpkg connaît des noms de paquets sans version : ils ne disent rien de ce qui est installé.
packages=$(dpkg-query -W -f='${Package} ${Version}\n' 'grub*' 'shim*' 2>/dev/null | grep ' .')
status=0
for partition; do
    directory=$(findmnt -rno TARGET --source "$partition" | head -n 1)
    temporary=
    if [ -z "$directory" ]; then
        temporary=$(mktemp -d) || exit 1
        if ! mount -t vfat -o umask=0077 "$partition" "$temporary"; then
            report "partition EFI $partition illisible ; formatez-la en FAT32 si son disque est neuf."
            rmdir "$temporary"
            status=1
            continue
        fi
        directory=$temporary
    fi
    stamp=$directory/EFI/debian/pxe-tools.stamp
    if [ "$(cat "$stamp" 2>/dev/null)" != "$packages" ]; then
        if grub-install --efi-directory="$directory" --bootloader-id=debian \
            --force-extra-removable --no-nvram; then
            printf '%s\n' "$packages" > "$stamp" || status=1
        else
            report "chargeur d’amorçage non installé sur $partition."
            status=1
        fi
    fi
    if [ -n "$temporary" ]; then
        umount "$temporary" && rmdir "$temporary" || status=1
    fi
done
exit "$status"
