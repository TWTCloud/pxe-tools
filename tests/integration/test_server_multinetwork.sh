#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Exercise real DHCP/TFTP and Rust HTTP in two disposable Docker LANs.
set -euo pipefail

server="${1:?PXE server container}"
variant="${2:?apt or docker}"
name="$server-multi"
image=$(docker inspect --format '{{.Config.Image}}' "$server")
cleanup() {
    for id in a b; do
        if docker inspect "$name-client-$id" >/dev/null 2>&1; then
            docker rm -f "$name-client-$id" >/dev/null
        fi
        if docker network inspect "$name-$id" >/dev/null 2>&1; then
            docker network disconnect -f "$name-$id" "$server" 2>/dev/null || true
            docker network rm "$name-$id" >/dev/null
        fi
    done
    if [[ "$variant" == docker ]]; then
        docker network disconnect -f bridge "$server" 2>/dev/null || true
    fi
}
trap cleanup EXIT

create_lan() {
    local id=$1 prefix=$2
    docker network create --internal --subnet "$prefix.0/24" "$name-$id" >/dev/null
    docker network connect --ip "$prefix.2" "$name-$id" "$server"
    docker run --detach --name "$name-client-$id" --network "$name-$id" --ip "$prefix.20" \
        --mac-address "02:00:00:00:ae:0$id" --entrypoint /bin/sleep "$image" infinity >/dev/null
}
create_lan a 203.0.113
create_lan b 198.19.77
if [[ "$variant" == docker ]]; then
    # The ARM64 server may retrieve signed x86 bootloader packages from Debian.
    docker network connect bridge "$server"
fi

docker exec -i "$server" bash -es -- "$variant" <<'GUEST'
set -euo pipefail
if [[ "$1" == apt ]]; then
    systemctl stop pxe-tools-worker.service
    set -a
    source /usr/lib/pxe-tools/native/default.env
    source /var/lib/pxe-tools-native/runtime.env
    set +a
    export PXE_RUST_GUIDED=1 PXE_RUST_DIRECT_HTTP=1
    DEBIAN_ARCHIVE_KEYRING=$(python3 /usr/lib/pxe-tools/native/start-worker.py --archive-keyring)
    export DEBIAN_ARCHIVE_KEYRING
else
    export PATH="/command:$PATH"
    s6-svc -d /run/service/worker
fi
interface() {
    ip -o -4 addr show | awk -v address="$1/24" '$4 == address { print $2 }'
}
a=$(interface 203.0.113.2)
b=$(interface 198.19.77.2)
test -n "$a"
test -n "$b"
test "$a" != "$b"
port=$(/usr/lib/pxe-tools/pxe-tools-server --console-https-port /etc/pxe-tools/db.conf)
origin="https://127.0.0.1:$port"
auth=(curl -ksS --max-time 8 --user setup-fixture:fixture-only-password)
page=$("${auth[@]}" -f "$origin/settings/network")
[[ "$page" == *'type="checkbox" name="network_address_'* && "$page" == *"$a|203.0.113.2"* && "$page" == *"$b|198.19.77.2"* ]]
form=(-o /dev/null -w '%{http_code}' -H "Origin: $origin" --data-urlencode role=proxy)
test "$("${auth[@]}" "${form[@]}" --data-urlencode "network_address_0=$a|203.0.113.2" \
    --data-urlencode custom_client_subnet=yes --data-urlencode pxe_subnet=203.0.113.0/25 \
    --data-urlencode dhcp_proxy_cidr=203.0.113.0/26 "$origin/settings/network")" = 303
page=$("${auth[@]}" -f "$origin/settings/network")
[[ "$page" == *'name="custom_client_subnet" value="yes" checked'* &&
    "$page" == *'value="203.0.113.0/25"'* && "$page" == *'value="203.0.113.0/26"'* ]]
python3 -B - "$a" <<'PYTHON'
import json
import sqlite3
import sys

with sqlite3.connect('/var/lib/pxe-tools/pxe-tools.sqlite') as db:
    settings = dict(db.execute('SELECT key,value FROM settings'))
    assert settings['pxe_interface'] == sys.argv[1]
    assert settings['pxe_ip'] == '203.0.113.2'
    assert settings['pxe_subnet'] == '203.0.113.0/25'
    assert settings['dhcp_proxy_network'] == '203.0.113.0'
    assert settings['dhcp_proxy_netmask'] == '255.255.255.192'
    job, = json.loads(settings['appliance_last_job_ids'])
    # Keep the worker paused. The next case applies its own multi-interface setup.
    result = db.execute(
        "UPDATE init_jobs SET status='success' WHERE id=? AND job_type='bootstrap:apply_pxe_network' AND status='pending'",
        (job,),
    )
    assert result.rowcount == 1
PYTHON
test "$("${auth[@]}" "${form[@]}" --data-urlencode "network_address_0=$a|203.0.113.2" \
    --data-urlencode "network_address_1=$a|203.0.113.2" "$origin/settings/network")" = 422
test "$("${auth[@]}" "${form[@]}" --data-urlencode "network_address_0=$a|203.0.113.2" \
    --data-urlencode "network_address_1=$b|198.19.77.2" "$origin/settings/network")" = 303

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
publish_alpine "${HTTP_ROOT:-/srv/http}"
bash /opt/pxe-tools/scripts/bootstrap-render-templates.sh
bash /opt/pxe-tools/scripts/bootstrap-restart-dnsmasq.sh
test "$(curl -fsS --retry 6 --retry-connrefused --max-time 4 http://127.0.0.1/healthz)" = ok
test "$(curl --interface 203.0.113.2 -sS --max-time 4 -o /dev/null -w '%{http_code}' \
    http://198.19.77.2/discovery-preseed.cfg)" = 404
GUEST

probe_uefi() {
    local id=$1 server_ip=$2 expected=$3 pid
    pid=$(docker inspect --format '{{.State.Pid}}' "$name-client-$id")
    sudo nsenter -t "$pid" -n python3 - "$server_ip" "$expected" <<'PYTHON'
import json
import os
import socket
import struct
import subprocess
import sys
import time

server = socket.inet_aton(sys.argv[1])
link, = json.loads(subprocess.check_output(['ip', '-j', 'link', 'show', 'dev', 'eth0']))
mac = bytes.fromhex(link['address'].replace(':', ''))
xid = os.urandom(4)
packet = bytearray(240)
packet[:4] = bytes((1, 1, 6, 0))
packet[4:8] = xid
packet[10:12] = struct.pack('!H', 0x8000)
packet[28:34] = mac
packet[236:240] = bytes.fromhex('63825363')
vendor = b'PXEClient:Arch:00007:UNDI:003016'
packet += bytes((53, 1, 1, 93, 2, 0, 7, 60, len(vendor))) + vendor + b'\xff'
with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
    client.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    client.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    client.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, b'eth0\0')
    client.bind(('', 68))

    def exchange(destination):
        deadline = time.monotonic() + 10
        client.settimeout(1)
        while time.monotonic() < deadline:
            client.sendto(packet, destination)
            try:
                reply, peer = client.recvfrom(2048)
            except TimeoutError:
                continue
            if reply[4:8] == xid:
                assert reply[20:24] == server, (destination, peer, socket.inet_ntoa(reply[20:24]))
                return reply
        raise SystemExit(f'No UEFI ProxyDHCP reply from {destination}')

    prefix = sys.argv[1].rsplit('.', 1)[0]
    offer = exchange((prefix + '.255', 67))
    assert offer[16:20] == b'\0' * 4, 'proxy DHCP offered an IP lease'
    # UEFI boot parameters are sent by ProxyDHCP on 4011 after the client has
    # an address. dnsmasq can leave the filename empty in the initial offer.
    xid = os.urandom(4)
    packet[4:8] = xid
    packet[10:12] = b'\0\0'
    packet[12:16] = socket.inet_aton(prefix + '.20')
    packet[242] = 3
    reply = exchange((sys.argv[1], 4011))
    filename = reply[108:236].split(b'\0', 1)[0]
    assert filename == sys.argv[2].encode('ascii'), filename
PYTHON
}

probe_lan() {
    local id=$1 server_ip=$2 other=$3 pid
    probe_uefi "$id" "$server_ip" grubnetx64.efi
    pid=$(docker inspect --format '{{.State.Pid}}' "$name-client-$id")
    local tftp menu seed install mac="02:00:00:00:ae:0$id"
    tftp=$(sudo nsenter -t "$pid" -n curl --noproxy '*' -fsS --max-time 8 "tftp://$server_ip/pxelinux.cfg/default")
    menu=$(sudo nsenter -t "$pid" -n curl --noproxy '*' -fsS --max-time 8 "http://$server_ip/pxe/grub.cfg?mac=$mac")
    seed=$(sudo nsenter -t "$pid" -n curl --noproxy '*' -fsS --max-time 8 "http://$server_ip/discovery-preseed.cfg")
    [[ "$tftp" == *"http://$server_ip/"* && "$tftp" != *"$other"* ]]
    [[ "$menu" == *"http://$server_ip/"* && "$menu" != *"$other"* ]]
    [[ "$seed" == *"http://$server_ip/"* && "$seed" != *"$other"* ]]
    docker exec -i "$server" python3 - "$mac" <<'PYTHON'
import json
import sqlite3
import sys

with sqlite3.connect('/var/lib/pxe-tools/pxe-tools.sqlite') as db:
    machine, = db.execute('SELECT id FROM machines WHERE mac=?', [sys.argv[1]]).fetchone()
    action = db.execute("INSERT INTO actions(machine_id,type,status,token) VALUES(?,'install_only','pending',?)",
                        (machine, '0' * 63 + sys.argv[1][-1])).lastrowid
    config = {
        'codename': 'trixie', '_pending_action_id': action, 'system_disk_path': '/dev/vda',
        'system_disk_identity': {'kind': 'serial', 'value': 'MULTINETWORK-FIXTURE', 'status': 'valid'},
    }
    db.execute("UPDATE machines SET status='configured',hostname='pxe-fixture',install_config_json=? WHERE id=?",
               (json.dumps(config), machine))
PYTHON
    install=$(sudo nsenter -t "$pid" -n curl --noproxy '*' -fsS --max-time 8 \
        "http://$server_ip/pxe/preseed.cfg?mac=$mac")
    [[ "$install" == *"http://$server_ip/"* && "$install" != *"$other"* ]]
    printf 'ProxyDHCP, TFTP BIOS, GRUB et preseeds de découverte et d’installation passent par %s.\n' "$server_ip"
}
probe_lan a 203.0.113.2 198.19.77.2
probe_lan b 198.19.77.2 203.0.113.2

windows_mac=$(docker exec "$name-client-a" cat /sys/class/net/eth0/address)
publish_windows_host() {
    docker exec -i "$server" bash -es -- "$variant" "$1" <<'GUEST'
set -euo pipefail
if [[ -n "$2" ]]; then
    printf '%s,set:pxe-windows\n' "$2" > /run/pxe-tools-windows-hosts
else
    : > /run/pxe-tools-windows-hosts
fi
chmod 644 /run/pxe-tools-windows-hosts
if [[ "$1" == apt ]]; then
    systemctl kill --kill-whom=main --signal=HUP pxe-tools-dnsmasq.service
else
    /command/s6-svc -h /run/service/dnsmasq
fi
GUEST
}
publish_windows_host "$windows_mac"
probe_uefi a 203.0.113.2 windows-x64/ipxe-shim.efi
probe_uefi b 198.19.77.2 grubnetx64.efi
publish_windows_host ''
probe_uefi a 203.0.113.2 grubnetx64.efi

# Every start of dnsmasq verifies the discovery image, whoever starts it.
docker exec -i "$server" bash -es -- "$variant" <<'GUEST'
set -euo pipefail
variant=$1
export PATH="/command:$PATH"
if [[ "$variant" == apt ]]; then
    set -a
    source /usr/lib/pxe-tools/native/default.env
    source /var/lib/pxe-tools-native/runtime.env
    set +a
    # Applying the network restarted the worker: let its queued network jobs finish,
    # then stop it, so that only the service itself starts dnsmasq below.
    for _ in {1..90}; do
        jobs=$(sqlite3 -cmd '.timeout 5000' /var/lib/pxe-tools/pxe-tools.sqlite \
            "SELECT count(*) FROM init_jobs WHERE job_type LIKE 'bootstrap:%' AND status IN ('pending','running')")
        [[ "$jobs" == 0 ]] && break
        sleep 1
    done
    test "$jobs" = 0
    systemctl stop pxe-tools-worker.service
fi
waiting="$(dirname "${PXE_DNSMASQ_CONFIG:-/etc/dnsmasq.d/pxe.conf}")/.alpine-required"
sockets() { ss -Hlun '( sport = :67 or sport = :69 or sport = :4011 )'; }
daemon() {
    if [[ "$variant" == apt ]]; then systemctl show --property=MainPID --value pxe-tools-dnsmasq.service
    else s6-svstat -o pid /run/service/dnsmasq; fi
}
restart() {
    if [[ "$variant" == apt ]]; then systemctl restart pxe-tools-dnsmasq.service
    else s6-svc -r /run/service/dnsmasq; fi
}
# Same PID twice, different from the previous one, once the service has become dnsmasq.
settled() {
    local previous=$1 last='' pid
    for _ in {1..30}; do
        sleep 1
        pid=$(daemon)
        [[ "$(cat "/proc/$pid/comm" 2>/dev/null)" == dnsmasq ]] || pid=''
        if [[ -n "$pid" && "$pid" != "$previous" && "$pid" == "$last" ]]; then return; fi
        last=$pid
    done
    echo 'dnsmasq did not start again' >&2
    exit 1
}
version=$(python3 -c 'import json; print(json.load(open("/opt/pxe-tools/scripts/alpine-release.json"))["version"])')
modloop="${HTTP_ROOT:-/srv/http}/netboot/alpine-service/$version/amd64/modloop"
test -n "$(sockets)"
for start in restart respawn; do
    printf 'altered' >"$modloop"
    pid=$(daemon)
    if [[ "$start" == restart ]]; then restart; else kill -KILL "$pid"; fi
    settled "$pid"
    if [[ -n "$(sockets)" || ! -e "$waiting" ]]; then
        printf 'PXE network open after a dnsmasq %s with an altered image\n' "$start" >&2
        exit 1
    fi
    test "$(curl -fsS --max-time 4 http://127.0.0.1/healthz)" = ok
    printf 'fixture' >"$modloop"
    pid=$(daemon)
    restart
    settled "$pid"
    test -n "$(sockets)"
    test ! -e "$waiting"
done
printf 'Altered discovery image refused on restart and respawn (%s)\n' "$variant"
GUEST
