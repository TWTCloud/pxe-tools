#!/usr/bin/env bash
set -euo pipefail

: "${PXE_ARCHIVE_KEYRING_DEB:?}" "${PXE_GUIDED_DEB:?}" "${PXE_GUIDED_ANSIBLE_DEB:?}" "${PXE_CORE_TRANSITION_DEB:?}" "${PXE_ANSIBLE_TRANSITION_DEB:?}"
: "${PXE_FRESH_APT_IMAGE:?}"
work=$(mktemp -d)
container=pxe-exchange-$$
image="$container:local"
cleanup() {
    if docker inspect "$container" >/dev/null 2>&1; then
        docker exec "$container" journalctl -u pxe-tools-pxe-http.service -u pxe-tools-worker.service \
            -u pxe-tools-apt-update.service --no-pager -n 40 || true
    fi
    docker rm -fv "$container" >/dev/null 2>&1 || true
    docker image rm "$image" >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
mkdir "$work/old" "$work/repo"
chmod 0755 "$work"
arch=$(dpkg-deb -f "$PXE_GUIDED_DEB" Architecture)
case "$arch" in
    amd64) sha=9b18408d8569f22bb570d723bfe14f12d09ff1d3aa38ed6162563852d70930bd ;;
    arm64) sha=5d5db26807a976d37588373971bd0af3f7d913f514b78905d5e2822bb7279201 ;;
    *) exit 2 ;;
esac
for package in "pxe-tools_0.1.0-beta71_$arch.deb" pxe-tools-ansible_0.1.0-beta71_all.deb; do
    if [[ "$package" == *-ansible_* ]]; then
        sha=059a0ad49bad2166c0df1430fc6455fb3e939adb95244496baf1168939667d2d
    fi
    if [[ -n "${PXE_EXCHANGE_BETA72_DEBS:-}" ]]; then
        if [[ "$package" == *-ansible_* ]]; then
            sha=${PXE_EXCHANGE_BETA72_ANSIBLE_SHA256:?}
        else
            sha=${PXE_EXCHANGE_BETA72_CORE_SHA256:?}
        fi
        package=${package/beta71/beta72}
        cp "$PXE_EXCHANGE_BETA72_DEBS/$package" "$work/old/$package"
        [[ "$(dpkg-deb -f "$work/old/$package" Version)" == '0.1.0~beta72' ]]
    elif [[ -n "${PXE_EXCHANGE_BETA71_DEBS:-}" ]]; then
        cp "$PXE_EXCHANGE_BETA71_DEBS/$package" "$work/old/$package"
    else
        # This fixed baseline can age out of the Stable pool.
        curl -fsSL --retry 3 --max-time 90 \
            "https://github.com/TWTCloud/twt-deploy/releases/download/v0.1.0-beta71/$package" -o "$work/old/$package"
    fi
    printf '%s  %s\n' "$sha" "$work/old/$package" | sha256sum -c -
done
cp "$PXE_GUIDED_DEB" "$work/repo/core.deb"
cp "$PXE_ARCHIVE_KEYRING_DEB" "$work/repo/keyring.deb"
cp "$PXE_GUIDED_ANSIBLE_DEB" "$work/repo/module.deb"
cp "$PXE_CORE_TRANSITION_DEB" "$work/repo/core-transition.deb"
cp "$PXE_ANSIBLE_TRANSITION_DEB" "$work/repo/module-transition.deb"
cp tests/integration/fixtures/apt_package_exchange.py "$work/exchange.py"
cp tests/integration/test_apt_console_update.py "$work/console.py"
cp packaging/native/uninstall-apt.py "$work/uninstall.py"
cp "$work"/old/*.deb "$work/"
for deb in "$work"/old/*.deb; do
    dpkg-deb --control "$deb" "$work/control"
    for script in prerm postrm; do
        printf '\n%s %s\n' "$(basename "$deb")" "$script"
        nl -ba "$work/control/$script"
    done
    rm -rf "$work/control"
done
docker build --build-arg "BASE=$PXE_FRESH_APT_IMAGE" --tag "$image" -f - "$work" <<'DOCKERFILE'
ARG BASE
FROM ${BASE}
COPY --chmod=0644 pxe-tools_*.deb pxe-tools-ansible_*.deb /var/tmp/baseline/
RUN apt-get update && apt-get install -y --no-install-recommends apt-utils curl dbus gcc libc6-dev gnupg python3 \
    && apt-get --download-only install -y --no-install-recommends /var/tmp/baseline/*.deb
DOCKERFILE

guest() { docker exec -e DEBIAN_FRONTEND=noninteractive "$container" "$@"; }
# The volume keeps device numbers across a restart, as a disk does.
boot() {
    if [[ "$1" == new ]]; then
        docker run -d --name "$container" --privileged --cgroupns private \
            --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
            --mount type=volume,dst=/var/lib \
            --mount "type=bind,src=$work,dst=/fixture,readonly" \
            "$image" /lib/systemd/systemd --unit=basic.target >/dev/null
    else
        docker start "$container" >/dev/null
    fi
    for _ in {1..45}; do
        if guest systemctl start dbus.socket; then return; fi
        sleep 1
    done
    return 1
}

scenarios='button upgrade full-upgrade direct apt-get hold autoremove fresh retention purge
    download snapshot prepared unpack configure transition space corrupt'
for module in ${PXE_EXCHANGE_MODULES:-without with}; do
    for scenario in ${PXE_EXCHANGE_SCENARIOS:-$scenarios}; do
        printf '\n### %s, %s module\n' "$scenario" "$module"
        boot new
        guest python3 -B /fixture/exchange.py prepare "$scenario" "$module"
        case "$scenario" in
            download|snapshot|prepared|unpack|configure|transition)
                docker exec -d -e DEBIAN_FRONTEND=noninteractive "$container" \
                    python3 -B /fixture/exchange.py run "$scenario" "$module"
                reached=false
                for _ in {1..180}; do
                    if guest test -f /run/exchange-cut; then reached=true; break; fi
                    sleep 1
                done
                if [[ "$reached" != true ]]; then
                    guest cat /var/tmp/exchange-case.log
                    exit 1
                fi
                docker kill "$container"
                boot restart
                guest python3 -B /fixture/exchange.py recover "$scenario" "$module"
                ;;
            *)
                guest python3 -B /fixture/exchange.py run "$scenario" "$module"
                ;;
        esac
        docker rm -fv "$container" >/dev/null
    done
done
