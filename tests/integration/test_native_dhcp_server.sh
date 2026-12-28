#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Exercise the installed package in the fresh-distribution container.
set -Eeuo pipefail
[[ -f /.dockerenv && $(hostname -s) == pxe-console-fixture ]]
client_probe="${1:?DHCP probe required}"
db=/var/lib/pxe-tools/pxe-tools.sqlite
route=https://127.0.0.1/settings/network
mac=02:00:00:63:00:01
address=192.0.2.1
client_namespace=pxe-dhcp-client
outside_namespace=pxe-dhcp-outside
server_interface=pxe-dhcp0
fixture=$(mktemp -d)
http=$(. /var/lib/pxe-tools-native/runtime.env; printf '%s' "$HTTP_ROOT")
proxy_pid=
trap '[[ -z "$proxy_pid" ]] || kill "$proxy_pid" 2>/dev/null || true
      ip netns delete "$outside_namespace" 2>/dev/null || true
      ip netns delete "$client_namespace" 2>/dev/null || true
      rm -rf -- "$fixture" "${http:?}/netboot/alpine-service"' EXIT
trap 'printf "DHCP integration failed at line %s\n" "$LINENO" >&2
      journalctl -u pxe-tools-dnsmasq.service --no-pager -n 25 >&2
      tail -n 45 /var/lib/pxe-tools-native/log/dnsmasq.log >&2 || true' ERR

admin=(curl -ksS --max-time 8 --user setup-fixture:fixture-only-password)
post=(-H 'Origin: https://127.0.0.1' -o /dev/null -w '%{http_code}')

wait_network() {
    local job="$1" state
    for _ in {1..75}; do
        state=$(sqlite3 "$db" "SELECT status FROM init_jobs WHERE id=$job")
        case "$state" in
            success) return ;;
            failed)
                sqlite3 "$db" "SELECT log FROM init_jobs WHERE id=$job" >&2
                return 1
                ;;
        esac
        sleep 1
    done
    printf 'Network job %s still %s\n' "$job" "$state" >&2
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
publish_alpine "$http"

ip netns add "$client_namespace"
ip link add "$server_interface" type veth peer name pxe-dhcp-peer
ip link set pxe-dhcp-peer netns "$client_namespace"
ip addr add "$address/24" dev "$server_interface"
ip link set "$server_interface" up
ip -n "$client_namespace" link set lo up
ip -n "$client_namespace" link set dev pxe-dhcp-peer address "$mac" up
test -z "$(ip -n "$client_namespace" -4 route show default)"
test -z "$(ip -n "$client_namespace" -4 -o addr show dev pxe-dhcp-peer)"

network_fields="role=server&network_address_0=$server_interface%7C$address"
pool_fields="dhcp_first=192.0.2.100&dhcp_last=192.0.2.120&dhcp_gateway=192.0.2.254&dhcp_dns=192.0.2.253"
test "$("${admin[@]}" "${post[@]}" -d "$network_fields&$pool_fields" "$route")" = 422
test "$("${admin[@]}" "${post[@]}" -d "$network_fields&dhcp_first=192.0.2.120&dhcp_last=192.0.2.100&dhcp_confirm=yes" "$route")" = 422
test "$("${admin[@]}" "${post[@]}" -d "$network_fields&dhcp_first=192.0.2.1&dhcp_last=192.0.2.100&dhcp_confirm=yes" "$route")" = 422
test -z "$(ss -Hlun '( sport = :67 )')"
test "$("${admin[@]}" "${post[@]}" -d "$network_fields&$pool_fields&dhcp_confirm=yes" "$route")" = 303
job=$(sqlite3 "$db" "SELECT max(id) FROM init_jobs WHERE job_type='bootstrap:apply_pxe_network'")
wait_network "$job"
systemctl is-active --quiet pxe-tools-dnsmasq.service
grep -Fxq 'dhcp-range=192.0.2.100,192.0.2.120,255.255.255.0,12h' /var/lib/pxe-tools-native/rendered/dnsmasq.conf
page=$("${admin[@]}" -f "$route")
[[ "$page" == *'name="role" value="server" checked'* && "$page" == *'value="192.0.2.100"'* ]]
if [[ "${PXE_CAPTURE_ONBOARDING:-0}" == 1 ]]; then
    printf '%s\n' "$page" > /var/tmp/pxe-onboarding-pages/network-settings.html
fi

probe=(ip netns exec "$client_namespace" python3 "$client_probe" pxe-dhcp-peer)
printf '%s\n' 'DHCP lease for an ordinary client on the selected interface'
ordinary=$("${probe[@]}")
ip -n "$client_namespace" addr add "$ordinary/24" dev pxe-dhcp-peer
curl -kfsS --max-time 5 https://127.0.0.1/healthz >/dev/null
test "$(ip netns exec "$client_namespace" curl -fsS --max-time 5 "http://$address/healthz")" = ok

# Test fixture media and inert disk identities only. Nothing here boots or partitions.
set -a
. /usr/lib/pxe-tools/native/default.env
. /var/lib/pxe-tools-native/runtime.env
set +a
mkdir -p "$HTTP_ROOT/netboot/debian/13.63.99/amd64"
printf 'fixture\n' > "$HTTP_ROOT/netboot/debian/13.63.99/amd64/linux"
printf 'fixture\n' > "$HTTP_ROOT/netboot/debian/13.63.99/amd64/initrd.gz"
hash=$(openssl passwd -6 -salt pxe-fixture fixture-only-password)
python3 -B - "$db" "$hash" "$mac" > "$fixture/records" <<'PY'
import json
import sqlite3
import sys

inventory = json.dumps({'disks': [{'name': 'vda', 'serial': 'FIXTURE-DHCP',
    'identity': {'kind': 'serial', 'source': 'sysfs', 'status': 'valid', 'value': 'FIXTURE-DHCP'}}]})
with sqlite3.connect(sys.argv[1]) as db:
    image = db.execute("""INSERT INTO os_images(distro,version,version_full,codename,arch,enabled,status)
        VALUES('debian','dhcp-fixture','13.63.99','trixie','amd64',1,'downloaded')""").lastrowid
    preset = db.execute("""INSERT INTO presets(name,distro,codename,network_mode,static_ip,static_cidr,
        static_gateway,static_dns,admin_user_login,admin_user_pwhash,admin_user_fullname)
        VALUES('DHCP fixture','debian','trixie','static','192.0.2.40',24,'192.0.2.254',
        '["192.0.2.253"]','fixture',?,'Fixture')""", (sys.argv[2],)).lastrowid
    devices = [db.execute("""INSERT INTO machines(mac,status,boot_arch,inventory_json)
        VALUES(?,'discovered','amd64',?)""", (mac, inventory)).lastrowid
        for mac in (sys.argv[3], '02:00:00:63:00:02')]
    print(image, preset, *devices)
PY
read -r image preset dhcp_device fixed_device < "$fixture/records"
fields="disk=%2Fdev%2Fvda%3AFIXTURE-DHCP&image=$image&preset=$preset&confirm=yes"
dhcp_target="https://127.0.0.1/admin/inventaire/$dhcp_device/install"
fixed_target="https://127.0.0.1/admin/inventaire/$fixed_device/install"
if [[ "${PXE_CAPTURE_ONBOARDING:-0}" == 1 ]]; then
    "${admin[@]}" -f "$dhcp_target" > /var/tmp/pxe-onboarding-pages/assignment.html
fi
test "$("${admin[@]}" "${post[@]}" -d "$fields&hostname=fixture-pool&network_mode=reservation&reserved_ip=192.0.2.101" "$dhcp_target")" = 422
test "$("${admin[@]}" "${post[@]}" -d "$fields&hostname=fixture-reserved&network_mode=reservation" "$dhcp_target")" = 303
test "$("${admin[@]}" "${post[@]}" -d "$fields&hostname=fixture-conflict&network_mode=reservation&reserved_ip=192.0.2.40" "$fixed_target")" = 409
test "$("${admin[@]}" "${post[@]}" -d "$fields&hostname=fixture-fixed&network_mode=static&static_ip=192.0.2.41&static_cidr=24&static_gateway=192.0.2.254&static_dns=192.0.2.253" "$fixed_target")" = 303
test "$(sqlite3 "$db" "SELECT address FROM dhcp_reservations WHERE machine_id=$dhcp_device")" = 192.0.2.40
test "$(sqlite3 "$db" "SELECT COUNT(*) FROM dhcp_reservations WHERE machine_id=$fixed_device")" = 0

seed="http://$address/pxe/preseed.cfg"
test "$(ip netns exec "$client_namespace" curl -sS --max-time 5 -o /dev/null -w '%{http_code}' "$seed?mac=$mac")" = 409
for _ in {1..30}; do
    grep -Fxq "$mac,id:*,192.0.2.40" /run/pxe-tools-dhcp-hosts 2>/dev/null && break
    sleep 1
done
grep -Fxq "$mac,id:*,192.0.2.40" /run/pxe-tools-dhcp-hosts
ip -n "$client_namespace" addr del "$ordinary/24" dev pxe-dhcp-peer
printf '%s\n' 'Reserved lease and BIOS/UEFI boot options'
reserved=$("${probe[@]}" --first 192.0.2.40 --last 192.0.2.40 --arch 0 --bootfile lpxelinux.0 --client-id 2)
test "$("${probe[@]}" --first 192.0.2.40 --last 192.0.2.40 --arch 7 --bootfile grubnetx64.efi --client-id 3)" = "$reserved"

# The worker sends this request once WinPE has reported that the image is on disk.
image_applied() {
    printf '{"profiles":[{"address":"%s","multi":true}],"mac":"%s","fetch":false,"reservations":[{"mac":"%s","address":"192.0.2.40"}],"native":{"address":"","media":"","files":{}}}' \
        "$address" "$1" "$mac" |
        python3 -B /opt/pxe-tools/scripts/boot-network-files.py windows-refresh >/dev/null
    sleep 1
}
printf '%s\n' 'Installed Windows: neither OFFER nor ACK names a loader'
printf '%s,set:pxe-wds\n' "$mac" > /run/pxe-tools-windows-hosts
printf '%s,set:pxe-wds,id:*,192.0.2.40\n' "$mac" > /run/pxe-tools-dhcp-hosts
systemctl kill --kill-whom=main --signal=HUP pxe-tools-dnsmasq.service
sleep 1
windows_probe=("${probe[@]}" --first 192.0.2.40 --last 192.0.2.40 --arch 7)
test "$("${windows_probe[@]}" --bootfile windows-x64/bootmgfw.efi)" = "$reserved"
image_applied "$mac"
test "$("${windows_probe[@]}")" = "$reserved"
image_applied ''
ip -n "$client_namespace" addr add "$reserved/24" dev pxe-dhcp-peer
ip netns exec "$client_namespace" curl -fsS --max-time 5 "$seed?mac=$mac" > "$fixture/reserved.cfg"
grep -Fxq "d-i netcfg/choose_interface select $mac" "$fixture/reserved.cfg"
if grep -Fq 'netcfg/disable_autoconfig boolean true' "$fixture/reserved.cfg"; then exit 1; fi
# The other device answers with its own card: the plan is not given to this one.
test "$(ip netns exec "$client_namespace" curl -sS --max-time 5 -o /dev/null -w '%{http_code}' "$seed?mac=02:00:00:63:00:02")" = 403
ip -n "$client_namespace" link set dev pxe-dhcp-peer address 02:00:00:63:00:02
ip neigh flush dev "$server_interface"
ip netns exec "$client_namespace" curl -fsS --max-time 5 "$seed?mac=02:00:00:63:00:02" > "$fixture/fixed.cfg"
grep -Fxq 'd-i netcfg/disable_autoconfig boolean true' "$fixture/fixed.cfg"
grep -Fxq 'd-i netcfg/get_ipaddress string 192.0.2.41' "$fixture/fixed.cfg"

ip netns add "$outside_namespace"
ip link add pxe-other0 type veth peer name pxe-other-peer
ip link set pxe-other-peer netns "$outside_namespace"
ip addr add 198.51.100.1/24 dev pxe-other0
ip link set pxe-other0 up
ip -n "$outside_namespace" link set pxe-other-peer up
ip netns exec "$outside_namespace" python3 "$client_probe" pxe-other-peer --no-offer

printf '%s\n' 'Installed Windows: the DHCP proxy stays silent'
proxy_mac=$(cat /sys/class/net/pxe-other0/address)
ip -n "$outside_namespace" addr add 198.51.100.2/24 dev pxe-other-peer
printf '%s,set:pxe-wds\n' "$proxy_mac" > /run/pxe-tools-windows-hosts
printf '[{"interface":"pxe-other-peer","address":"198.51.100.2","subnet":"198.51.100.0/24"}]' |
    python3 -B /opt/pxe-tools/scripts/boot-network-files.py dnsmasq on "$TFTP_ROOT" "$fixture/proxy.log" |
    sed '/^dhcp-script=/d; /^enable-tftp/d; /^tftp-root=/d' > "$fixture/proxy.conf"
ip netns exec "$outside_namespace" /usr/sbin/dnsmasq --keep-in-foreground --conf-file="$fixture/proxy.conf" \
    --pid-file="$fixture/proxy.pid" --dhcp-leasefile="$fixture/proxy.leases" &
proxy_pid=$!
sleep 1
proxy_probe=(python3 "$client_probe" pxe-other0 --server 198.51.100.2 --arch 7 --no-offer)
if "${proxy_probe[@]}" 2>"$fixture/proxy-offer"; then
    cat "$fixture/proxy.log" >&2
    exit 1
fi
grep -Fq 'DHCP offered a lease' "$fixture/proxy-offer"
image_applied "$proxy_mac"
kill -HUP "$proxy_pid"
sleep 1
"${proxy_probe[@]}"
kill "$proxy_pid"
proxy_pid=
image_applied ''

remove_alpine() {
    "${admin[@]}" -H 'Origin: https://127.0.0.1' -H 'Content-Type: application/json' \
        -X DELETE -d "$1" -o "$fixture/removal.json" -w '%{http_code}' \
        https://127.0.0.1/admin/api/systems/service
}
alpine_versions="$http/netboot/alpine-service"
printf '%s\n' 'Alpine stays while the boot network needs it'
test "$(remove_alpine '{"confirm":"Alpine"}')" = 409
grep -Fq '"image_in_use"' "$fixture/removal.json"
test "$(find "$alpine_versions" -name .alpine-ready | wc -l)" -eq 2

test "$("${admin[@]}" "${post[@]}" -d 'role=console' "$route")" = 303
job=$(sqlite3 "$db" "SELECT max(id) FROM init_jobs WHERE job_type='bootstrap:apply_pxe_network'")
wait_network "$job"
test -z "$(ss -Hlun '( sport = :67 )')"
"${admin[@]}" -f "$route" >/dev/null

printf '%s\n' 'Once it is off, the worker removes every version, and nothing beside them'
install -d -m 0755 "$alpine_versions/3.0.0/amd64" "$alpine_versions/kept"
test "$(remove_alpine '{"confirm":"alpine"}')" = 422
test "$(remove_alpine '{"confirm":"Alpine"}')" = 202
wait_network "$(python3 -c 'import json, sys; print(int(json.load(open(sys.argv[1]))["job"]))' "$fixture/removal.json")"
test "$(ls -A "$alpine_versions")" = kept
systemctl is-active --quiet pxe-tools-worker.service

python3 -B - "$db" "$image" "$preset" "$dhcp_device" "$fixed_device" <<'PY'
import sqlite3
import sys

image, preset, reserved, fixed = map(int, sys.argv[2:])
with sqlite3.connect(sys.argv[1]) as db:
    db.execute('PRAGMA foreign_keys=ON')
    db.execute("""DELETE FROM init_jobs WHERE job_type IN (
        SELECT 'action:render_postboot:' || id FROM actions WHERE machine_id IN (?,?)
    )""", (reserved, fixed))
    db.execute('DELETE FROM machines WHERE id IN (?,?)', (reserved, fixed))
    db.execute('DELETE FROM presets WHERE id=?', (preset,))
    db.execute('DELETE FROM os_images WHERE id=?', (image,))
    # The image leaves with this fixture; the next ones start without prepared menus.
    db.execute("DELETE FROM settings WHERE key='alpine_boot_menus_version'")
    assert not db.execute('SELECT 1 FROM dhcp_reservations WHERE machine_id=?', (reserved,)).fetchone()
PY
rm -- "$HTTP_ROOT/netboot/debian/13.63.99/amd64/linux" "$HTTP_ROOT/netboot/debian/13.63.99/amd64/initrd.gz"
rmdir -- "$HTTP_ROOT/netboot/debian/13.63.99/amd64" "$HTTP_ROOT/netboot/debian/13.63.99"
printf '%s\n' 'Packaged DHCP assigned and renewed IPv4 on the selected interface only, advertised BIOS and UEFI boot files to PXE clients, and preserved the distinction between DHCP reservation and Debian static IPv4.'
