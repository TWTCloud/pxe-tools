#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Install, upgrade and remove the package in a disposable systemd container,
# AlmaLinux 10 unless a Fedora image is named. Needs Docker and two packages of increasing version.
# Covers neither SELinux, firewalld nor any PXE boot.
# Usage: test_el10_package.sh OLD.rpm NEW.rpm [FEDORA_IMAGE]
set -euo pipefail
old=$(realpath "${1:?old package}")
new=$(realpath "${2:?new package}")
base=${3:-almalinux:10@sha256:ccf217024b3d5e268cc208d1edb384a1edee6359370cf6ea1ecbc42254e57375}
repositories=epel-release
if [[ "$base" == fedora:* ]]; then repositories=; fi
image="pxe-el10-systemd-$$"
container="pxe-el10-package-$$"
cleanup() {
    local status=$?
    if [ "$status" != 0 ] && docker inspect "$container" >/dev/null 2>&1; then
        docker exec "$container" journalctl --no-pager -n 120 -u 'pxe-tools*' || true
    fi
    docker rm -fv "$container" >/dev/null 2>&1 || true
    docker image rm "$image" >/dev/null 2>&1 || true
}
trap cleanup EXIT

docker build --quiet --tag "$image" - >/dev/null <<DOCKERFILE
FROM $base
RUN dnf -y install systemd $repositories && dnf clean all
DOCKERFILE
docker run -d --name "$container" --privileged --cgroupns private \
    --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
    -v "$old:/var/tmp/old.rpm:ro" -v "$new:/var/tmp/new.rpm:ro" "$image" /usr/sbin/init >/dev/null
for _ in {1..45}; do
    if docker exec "$container" systemctl list-units --no-legend >/dev/null 2>&1; then break; fi
    sleep 1
done

guest() { docker exec "$container" bash -euo pipefail -c "$1"; }
# The administration runs, PXE stays off until the network is confirmed.
administration='
for unit in pxe-tools-admin.target pxe-tools-pxe-http.service pxe-tools-worker.service; do
    systemctl is-active --quiet "$unit" || { echo "$unit inactif" >&2; exit 1; }
done
if systemctl is-active --quiet pxe-tools-dnsmasq.service; then echo "dnsmasq actif" >&2; exit 1; fi
curl -kfsS --retry 30 --retry-delay 1 --retry-connrefused https://127.0.0.1/healthz >/dev/null
curl -kfsS --max-time 5 https://127.0.0.1/init/welcome >/dev/null
test -s /run/pxe-tools-guided/setup-code
output=$(pxe-tools setup)
[[ "$output" == *https://* ]]'

echo '== Installation neuve'
# EPEL mirrors lag behind the announced index for some minutes after each push.
guest 'for _ in {1..10}; do if dnf -q makecache >/dev/null 2>&1; then break; fi; sleep 30; done'
guest 'dnf -y -q install /var/tmp/old.rpm'
# The Proxmox assistant is fetched at run time, so no file in the package reveals this library.
guest 'rpm -q --requires twt-deploy | grep -qx libxcrypt-compat; test -e /usr/lib64/libcrypt.so.1'
guest "$administration"
guest 'test "$(id -u www-data)" != 0; test -f /usr/lib/firewalld/services/pxe-tools.xml'
echo '== Mise à niveau'
guest 'dnf -y -q upgrade /var/tmp/new.rpm'
guest '[[ "$(rpm -q --qf "%{VERSION}" twt-deploy)" == "0.0.1~ci2" ]]
grep -l "\"phase\": \"complete\"" /var/lib/pxe-tools-native/upgrade/*/result.json >/dev/null'
guest "$administration"
echo '== Suppression'
guest 'cat > /etc/systemd/system/pxe-tools-nfs.service <<UNIT
[Service]
Type=oneshot
ExecStart=/bin/sh -c "touch /run/pxe-nfs-test-started; exec sleep infinity"
ExecStopPost=/usr/bin/touch /run/pxe-nfs-test-stopped
UNIT
systemctl daemon-reload
systemctl start --no-block pxe-tools-nfs.service
for _ in {1..50}; do
    if test -f /run/pxe-nfs-test-started; then break; fi
    sleep 0.1
done
test -f /run/pxe-nfs-test-started
test "$(systemctl show -p ActiveState --value pxe-tools-nfs.service)" = activating
dnf -y -q remove twt-deploy
test -f /run/pxe-nfs-test-stopped
if systemctl is-active --quiet pxe-tools-pxe-http.service; then exit 1; fi
test ! -e /usr/lib/pxe-tools
test ! -e /opt/pxe-tools
test -d /var/lib/pxe-tools'
echo "Paquet RPM sur ${base%@*} : installation, mise à niveau et suppression réussies."
