# PXE Tools : retire de ce serveur la clé et le droit sudo ajoutés par la préparation.
# Le compte et ses fichiers restent.
pxe_tools_revoke() {
set -eu
account=@ACCOUNT@
blob=@BLOB@
[ "$(id -u)" = 0 ] || { printf 'Lancez cette commande en root, ou avec sudo.\n' >&2; exit 1; }
rm -f "/etc/sudoers.d/pxe-tools-$account"
printf '%s\n' "$blob" | su -s /bin/sh -c '
    set -eu
    umask 077
    IFS= read -r blob
    cd "$HOME/.ssh"
    [ -e authorized_keys ] || exit 0
    draft=$(mktemp ./authorized_keys.XXXXXX)
    grep -vF -e "$blob" authorized_keys > "$draft" || [ $? = 1 ]
    mv -f "$draft" authorized_keys
' "$account"
printf 'Accès de PXE Tools retiré.\n'
}
pxe_tools_revoke </dev/null
