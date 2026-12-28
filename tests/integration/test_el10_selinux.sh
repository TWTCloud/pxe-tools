#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Install the package on a throwaway Enterprise Linux 10 or Fedora machine with
# its own kernel, serve DHCP, TFTP and HTTP on an isolated veth, and accept no SELinux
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
systemctl is-active --quiet firewalld.service auditd.service
db=/var/lib/pxe-tools/pxe-tools.sqlite
namespace=pxe-client server=pxe-lan0 peer=pxe-lan-peer address=192.0.2.1
started=$(date '+%m/%d/%Y %H:%M:%S')
denials() { ausearch --input-logs -m AVC,USER_AVC,SELINUX_ERR -ts $started 2>/dev/null || true; }
trap 'printf "Échec ligne %s\n" "$LINENO" >&2
      journalctl --no-pager -n 40 -u "pxe-tools*" >&2
      denials | grep -E "^type=(AVC|USER_AVC|SELINUX_ERR)" | sort -u >&2' ERR
trap 'ip netns delete "$namespace" 2>/dev/null || true' EXIT

ip netns add "$namespace"
ip link add "$server" type veth peer name "$peer"
ip link set "$peer" netns "$namespace"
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
apply_network "role=server&$lan&dhcp_first=192.0.2.100&dhcp_last=192.0.2.120&dhcp_gateway=192.0.2.254&dhcp_dns=192.0.2.253&dhcp_confirm=yes"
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
apply_network "role=proxy&$lan"
systemctl is-active --quiet pxe-tools-dnsmasq.service pxe-tools-dnsmasq-tail.service
inside curl -fsS --max-time 20 -o /dev/null "tftp://$address/lpxelinux.0"

if [[ -n "$newer" ]]; then
    echo '== Mise à niveau'
    dnf -y -q upgrade "$newer" >/dev/null
    systemctl is-active --quiet pxe-tools-pxe-http.service pxe-tools-worker.service pxe-tools-dnsmasq.service
    inside curl -fsS --max-time 20 -o /dev/null "tftp://$address/lpxelinux.0"
fi

# Last: this menu registers a device, and an upgrade refuses to interrupt one.
inside curl -fsS --max-time 8 "http://$address/pxe/grub.cfg?mac=02:00:00:63:00:01" | grep -Fq "http://$address/"
found=$(denials | grep -E '^type=(AVC|USER_AVC|SELINUX_ERR)' | sort -u || true)
if [[ -n "$found" ]]; then
    printf 'Refus SELinux :\n%s\n' "$found" >&2
    exit 1
fi
echo "$(. /etc/os-release; echo "$PRETTY_NAME"), SELinux enforcing : installation, pare-feu, DHCP, TFTP et HTTP sans refus."
