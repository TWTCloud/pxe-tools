#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Install the package on a throwaway Enterprise Linux 10 or Fedora machine with
# its own kernel, serve DHCP, ProxyDHCP, TFTP and HTTP on an isolated LAN, and accept no SELinux
# denial. A container cannot prove this. Never run it on a machine in use.
# Usage (root): test_el10_selinux.sh PACKAGE.rpm DHCP_CLIENT.py [NEWER.rpm]
set -Eeuo pipefail
package=$(realpath "${1:?package}")
client_probe=$(realpath "${2:?tests/integration/fixtures/dhcp_client.py}")
newer=${3:+$(realpath "$3")}
[[ $(id -u) == 0 && $(getenforce) == Enforcing ]] || { echo 'Root et SELinux enforcing requis.' >&2; exit 1; }
if rpm -q twt-deploy >/dev/null || [[ -e /var/lib/pxe-tools || -e /etc/pxe-tools ]]; then
    echo 'Machine déjà utilisée : essai refusé.' >&2
    exit 1
fi
systemctl is-active --quiet firewalld.service
systemctl is-active --quiet auditd.service
db=/var/lib/pxe-tools/pxe-tools.sqlite
namespace=pxe-client server=pxe-lan0 peer=pxe-lan-peer address=192.0.2.1
router=pxe-router router_peer=pxe-router-peer gateway=192.0.2.254 dns=192.0.2.253
temp=$(mktemp -d)
router_pid= created_bridge= created_client= created_router=
started=$(date '+%m/%d/%Y %H:%M:%S')
denials() { ausearch --input-logs -m AVC,USER_AVC,SELINUX_ERR -ts $started 2>/dev/null || true; }
cleanup() {
    if [[ -n "$router_pid" ]]; then
        kill "$router_pid" 2>/dev/null || true
        wait "$router_pid" 2>/dev/null || true
    fi
    [[ -z "$created_router" ]] || ip netns delete "$router"
    [[ -z "$created_client" ]] || ip netns delete "$namespace"
    [[ -z "$created_bridge" ]] || ip link delete "$server"
    rm -rf "$temp"
}
trap 'printf "Échec ligne %s\n" "$LINENO" >&2
      journalctl --no-pager -n 40 -u "pxe-tools*" >&2
      denials | grep -E "^type=(AVC|USER_AVC|SELINUX_ERR)" | sort -u >&2' ERR
trap cleanup EXIT

ip link add "$server" type bridge
created_bridge=1
ip netns add "$namespace"
created_client=1
ip link add pxe-client-port type veth peer name "$peer" netns "$namespace"
ip link set pxe-client-port master "$server" up
ip addr add "$address/24" dev "$server"
ip link set "$server" up
ip -n "$namespace" link set lo up
ip -n "$namespace" link set dev "$peer" address 02:00:00:63:00:01 up
inside() { ip netns exec "$namespace" "$@"; }

echo '== Installation'
# EPEL mirrors lag behind the announced index for some minutes after each push.
for _ in {1..10}; do
    if dnf -q makecache >/dev/null 2>&1; then break; fi
    sleep 30
done
dnf -y -q install "$package" >/dev/null
setup=$(pxe-tools setup)
[[ "$setup" == *'firewall-cmd'*'--add-service=pxe-tools'* ]]

echo '== Administrateur et réseau PXE'
origin=https://127.0.0.1
password=fixture-only-password
curl -kfsS --retry 30 --retry-delay 1 --retry-connrefused "$origin/healthz" >/dev/null
post=(curl -ksS --max-time 10 -H "Origin: $origin" -o /dev/null -w '%{http_code}')
test "$("${post[@]}" --data-urlencode "code=$(</run/pxe-tools-guided/setup-code)" -d username=setup-fixture \
    -d "password=$password&password_confirm=$password" "$origin/init/admin")" = 303
apply_network() {
    local job state
    test "$("${post[@]}" --user "setup-fixture:$password" -d "$1" "$origin/settings/network")" = 303
    job=$(sqlite3 "$db" "SELECT max(id) FROM init_jobs WHERE job_type='bootstrap:apply_pxe_network'")
    # The first job also waits for the boot loaders to be downloaded and signed.
    for _ in {1..300}; do
        state=$(sqlite3 -cmd '.timeout 5000' "$db" "SELECT status FROM init_jobs WHERE id=$job")
        case "$state" in
            success) return ;;
            failed) sqlite3 "$db" "SELECT log FROM init_jobs WHERE id=$job" >&2; return 1 ;;
        esac
        sleep 2
    done
    echo "Application du réseau : $state" >&2
    return 1
}
# A small image with its recorded digests: the boot network refuses to start without one.
publish_alpine() (
    version=$(python3 -c 'import json; print(json.load(open("/opt/pxe-tools/scripts/alpine-release.json"))["version"])')
    for arch in amd64 arm64; do
        install -d -m 0755 "$1/netboot/alpine-service/$version/$arch"
        cd "$1/netboot/alpine-service/$version/$arch"
        for file in linux initrd.gz modloop service.apkovl.tar.gz; do printf 'fixture' >"$file"; done
        # As a downloaded kernel, it carries the certificate of this server’s key.
        [[ ! -f "$1/MOK.der" ]] || cat "$1/MOK.der" >>linux
        { printf '%s\n' "$version"; sha256sum linux initrd.gz modloop service.apkovl.tar.gz; } >.alpine-ready
    done
)
publish_alpine "$(. /var/lib/pxe-tools-native/runtime.env; printf '%s' "$HTTP_ROOT")"
lan="network_address_0=$server%7C$address"
apply_network "role=server&$lan&dhcp_first=192.0.2.100&dhcp_last=192.0.2.120&dhcp_gateway=$gateway&dhcp_dns=$dns&dhcp_confirm=yes"
systemctl is-active --quiet pxe-tools-dnsmasq.service
ps -eo label,args | grep -E '[d]nsmasq|[p]xe-tools-server|[s]tart-worker'

echo '== Pare-feu fermé, puis ouvert par les commandes affichées'
if inside curl -fsS --max-time 4 "http://$address/healthz" >/dev/null 2>&1; then
    echo 'HTTP accessible avant ouverture du pare-feu.' >&2
    exit 1
fi
firewall-cmd --quiet --permanent --add-service=pxe-tools
firewall-cmd --quiet --reload
[[ "$(pxe-tools setup)" != *firewall-cmd* ]]

echo '== DHCP, TFTP et HTTP depuis le réseau isolé'
lease=$(inside python3 "$client_probe" "$peer")
ip -n "$namespace" addr add "$lease/24" dev "$peer"
inside curl -fsS --max-time 8 "tftp://$address/pxelinux.cfg/default" | grep -Fq "http://$address/"
for loader in lpxelinux.0 grubnetx64.efi grubnetaa64.efi; do
    inside curl -fsS --max-time 20 -o /dev/null "tftp://$address/$loader"
done

echo '== Proxy DHCP avec serveur de baux indépendant'
apply_network "role=proxy&$lan"
systemctl is-active --quiet pxe-tools-dnsmasq.service
systemctl is-active --quiet pxe-tools-dnsmasq-tail.service
ip netns add "$router"
created_router=1
ip link add pxe-router-port type veth peer name "$router_peer" netns "$router"
ip link set pxe-router-port master "$server" up
ip -n "$router" addr add "$gateway/24" dev "$router_peer"
ip -n "$router" link set "$router_peer" up
ip netns exec "$router" dnsmasq --keep-in-foreground --conf-file=/dev/null --port=0 \
    --interface="$router_peer" --bind-interfaces --dhcp-authoritative --dhcp-leasefile="$temp/dnsmasq.leases" \
    --dhcp-range=192.0.2.130,192.0.2.140,255.255.255.0,1h --dhcp-option="6,$dns" \
    >"$temp/router.log" 2>&1 &
router_pid=$!
for _ in {1..30}; do
    if [[ -n "$(ip netns exec "$router" ss -Hlun 'sport = :67')" ]]; then break; fi
    kill -0 "$router_pid" || { cat "$temp/router.log" >&2; exit 1; }
    sleep 1
done
proxy_mac=02:00:00:63:00:02
ip -n "$namespace" addr del "$lease/24" dev "$peer"
ip -n "$namespace" link set dev "$peer" down
ip -n "$namespace" link set dev "$peer" address "$proxy_mac" up
lease=$(inside python3 "$client_probe" "$peer" --server "$gateway" --first 192.0.2.130 --last 192.0.2.140)
ip -n "$namespace" addr add "$lease/24" dev "$peer"
for architecture in '7 grubnetx64.efi' '11 grubnetaa64.efi'; do
    read -r arch loader <<<"$architecture"
    inside python3 "$client_probe" "$peer" --proxy "$address" --lease "$lease/24" --arch "$arch" --bootfile "$loader"
    inside curl -fsS --max-time 20 -o /dev/null "tftp://$address/$loader"
done
proxy_seen() {
    sqlite3 -cmd '.timeout 5000' "$db" "SELECT EXISTS(SELECT 1 FROM machine_events e
        JOIN machines m ON m.id=e.machine_id WHERE m.mac='$proxy_mac' AND e.message LIKE 'Appareil détecté en DHCP proxy%')"
}
for _ in {1..10}; do
    if [[ "$(proxy_seen)" == 1 ]]; then break; fi
    sleep 1
done
test "$(proxy_seen)" = 1

if [[ -n "$newer" ]]; then
    echo '== Mise à niveau'
    dnf -y -q upgrade "$newer" >/dev/null
    for service in pxe-tools-pxe-http pxe-tools-worker pxe-tools-dnsmasq; do
        systemctl is-active --quiet "$service.service"
    done
    inside curl -fsS --max-time 20 -o /dev/null "tftp://$address/lpxelinux.0"
fi

# Last: this menu registers a device, and an upgrade refuses to interrupt one.
inside curl -fsS --max-time 8 "http://$address/pxe/grub.cfg?mac=$proxy_mac" | grep -Fq "http://$address/"
found=$(denials | grep -E '^type=(AVC|USER_AVC|SELINUX_ERR)' | sort -u || true)
if [[ -n "$found" ]]; then
    printf 'Refus SELinux :\n%s\n' "$found" >&2
    exit 1
fi
echo "$(. /etc/os-release; echo "$PRETTY_NAME"), SELinux enforcing : installation, pare-feu, DHCP, ProxyDHCP, TFTP et HTTP sans refus."
