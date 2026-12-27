m2n() { ip -br link 2>/dev/null | awk -v m="$1" 'tolower($3)==tolower(m){print $1; exit}'; }
# Sans carte principale, le serveur installé serait injoignable : l'installation s'arrête ici.
if [ -z "$(m2n __PRIMARY__)" ]; then
  echo "PXE Tools : carte principale __PRIMARY__ introuvable" >&2
  exit 1
fi
# La section écrite par l'installateur pour la carte de démarrage laisse la place au plan demandé.
n=$(m2n "__BOOT__")
if [ -n "$n" ]; then
  awk -v n="$n" '
    /^(auto|allow-[a-z-]+|iface)[[:space:]]/ { if ($2 == n) { drop = ($1 == "iface"); next }; drop = 0 }
    /^(source|source-directory|mapping|no-[a-z-]+)[[:space:]]/ { drop = 0 }
    drop && /^[[:space:]]/ { next }
    { print }
  ' /etc/network/interfaces > /etc/network/interfaces.pxe && mv /etc/network/interfaces.pxe /etc/network/interfaces
fi
if [ -n "__DNS__" ]; then
  printf 'nameserver %s\n' __DNS__ > /etc/resolv.conf
fi
