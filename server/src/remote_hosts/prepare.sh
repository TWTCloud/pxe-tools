# TWT Deploy : prépare ce serveur à être configuré par Ansible. Peut être relancé sans dommage.
# Le tout est une fonction, lancée à la dernière ligne : un collage coupé ne fait rien.
pxe_tools_prepare() {
set -eu
umask 077
account=@ACCOUNT@
entry=@ENTRY@
blobs=@BLOBS@
host=@HOST@
code=@CODE@
console=@CONSOLE@

fail() { printf 'TWT Deploy : %s\n' "$1" >&2; exit 1; }

[ "$(id -u)" = 0 ] || fail 'lancez cette commande en root, ou avec sudo.'
PATH=$PATH:/usr/local/sbin:/usr/sbin:/sbin
for tool in sudo visudo ssh-keygen sha256sum su; do
    command -v "$tool" >/dev/null 2>&1 || fail "« $tool » est absent : installez sudo et openssh-server, puis relancez."
done

# Compte technique, sans mot de passe utilisable. Un compte existant est gardé tel quel.
if id "$account" >/dev/null 2>&1; then
    [ "$(id -u "$account")" != 0 ] || fail "le compte « $account » est un compte root."
    case $(getent passwd "$account" | cut -d: -f7) in
        */nologin|*/false) fail "le compte « $account » ne peut pas ouvrir de session SSH : choisissez-en un autre." ;;
    esac
else
    useradd --create-home --shell /bin/sh "$account"
    usermod --password '*' "$account"
fi

# Clé publique, à la place de celles que TWT Deploy a posées avant. Écrite par le compte lui-même : root ne suit pas des chemins que ce compte contrôle.
printf '%s\n%s\n' "$blobs" "$entry" | su -s /bin/sh -c '
    set -eu
    umask 077
    IFS= read -r blobs
    IFS= read -r entry
    mkdir -p "$HOME/.ssh"
    chmod 700 "$HOME/.ssh"
    cd "$HOME/.ssh"
    draft=$(mktemp ./authorized_keys.XXXXXX)
    [ ! -e authorized_keys ] || grep -vF -e "$(printf %s "$blobs" | tr " " "\n")" authorized_keys > "$draft" || [ $? = 1 ]
    printf "%s\n" "$entry" >> "$draft"
    mv -f "$draft" authorized_keys
' "$account" || fail "la clé n’a pas pu être ajoutée au compte « $account »."
if command -v restorecon >/dev/null 2>&1; then
    restorecon -R "$(getent passwd "$account" | cut -d: -f6)/.ssh" || true
fi

draft=$(mktemp)
printf '%s ALL=(ALL:ALL) NOPASSWD: ALL\n' "$account" > "$draft"
visudo -cqf "$draft" || fail 'règle sudo refusée par visudo.'
install -o root -g root -m 0440 "$draft" "/etc/sudoers.d/pxe-tools-$account"
rm -f "$draft"
[ "$(su -s /bin/sh -c 'sudo -n id -u' "$account" 2>/dev/null)" = 0 ] ||
    fail "« $account » n’obtient pas sudo sans mot de passe : vérifiez que /etc/sudoers lit /etc/sudoers.d."

# Clé d’hôte que présente le serveur SSH, de préférence ed25519.
files=$(sshd -T 2>/dev/null | awk '$1 == "hostkey" { print $2 }') || files=''
[ -n "$files" ] || files='/etc/ssh/ssh_host_ed25519_key /etc/ssh/ssh_host_ecdsa_key /etc/ssh/ssh_host_rsa_key'
key='' public=''
for kind in ssh-ed25519 ecdsa-sha2- ssh-rsa; do
    for file in $files; do
        [ -r "$file.pub" ] || continue
        found=$(awk 'NR == 1 { print $1 " " $2 }' "$file.pub")
        case $found in
            "$kind"*) key=$found public=$file.pub; break 2 ;;
        esac
    done
done
[ -n "$key" ] || fail 'aucune clé d’hôte SSH trouvée : vérifiez que openssh-server est installé.'

# Envoi de l’empreinte. Le certificat de la console peut être auto-signé : c’est la preuve,
# calculée avec le code, qui authentifie l’envoi. Le code lui-même ne quitte pas ce serveur.
answer=''
if [ -n "$console" ]; then
    inner=$(printf '%s' "$code:$key" | sha256sum)
    proof=$(printf '%s' "$code:${inner%% *}" | sha256sum)
    body=$(mktemp)
    printf '{"host":%s,"key":"%s","proof":"%s"}' "$host" "$key" "${proof%% *}" > "$body"
    url=$console/api/remote-hosts/identity
    if command -v curl >/dev/null 2>&1; then
        answer=$(curl --silent --insecure --connect-timeout 5 --max-time 15 --output /dev/null \
            --write-out '%{http_code}' --header 'Content-Type: application/json' \
            --data-binary "@$body" "$url") || answer=
    elif command -v wget >/dev/null 2>&1; then
        wget --quiet --no-check-certificate --timeout=5 --tries=1 --output-document=/dev/null \
            --header='Content-Type: application/json' --post-file="$body" "$url" && answer=200
    fi
    rm -f "$body"
fi

printf '\nServeur préparé. Compte : %s\nEmpreinte : %s\n' "$account" \
    "$(ssh-keygen -E sha256 -lf "$public" | awk '{ print $2 }')"
command -v python3 >/dev/null 2>&1 || printf 'Python 3 est absent : installez-le, Ansible en a besoin.\n'
case $answer in
    200) printf 'Empreinte transmise à TWT Deploy : rien à recopier.\n' ;;
    409) printf 'Cette empreinte n’est pas celle que TWT Deploy attend : un administrateur doit la valider.\n' ;;
    *) printf 'TWT Deploy n’a pas reçu l’empreinte. Recopiez cette ligne dans la console :\n\n%s %s %s\n' @LINE@ "$host" "$key" ;;
esac
}
pxe_tools_prepare </dev/null
