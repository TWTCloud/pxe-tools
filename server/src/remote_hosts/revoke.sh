# TWT Deploy : retire de ce serveur la clé et le droit sudo ajoutés par la préparation.
# Le compte et ses fichiers restent.
pxe_tools_revoke() {
set -eu
account=@ACCOUNT@
blobs=@BLOBS@
[ "$(id -u)" = 0 ] || { printf 'Lancez cette commande en root, ou avec sudo.\n' >&2; exit 1; }
rm -f "/etc/sudoers.d/pxe-tools-$account"
printf '%s\n' "$blobs" | su -s /bin/sh -c '
    set -eu
    umask 077
    IFS= read -r blobs
    cd "$HOME/.ssh"
    [ -e authorized_keys ] || exit 0
    draft=$(mktemp ./authorized_keys.XXXXXX)
    grep -vF -e "$(printf %s "$blobs" | tr " " "\n")" authorized_keys > "$draft" || [ $? = 1 ]
    mv -f "$draft" authorized_keys
' "$account"
printf 'Accès de TWT Deploy retiré.\n'
}
pxe_tools_revoke </dev/null
