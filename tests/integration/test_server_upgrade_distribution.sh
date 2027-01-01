#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Exercise released APT and Docker installations in disposable namespaces.
set -euo pipefail

variant="${1:?apt or docker}"
name="pxe-server-upgrade-$variant-$$"
server_name=pxe-upgrade-fixture
search_domain=lan.example.test
hostname_args=(--hostname "$server_name" --dns-search "$search_domain")
work=$(mktemp -d)
volumes=()
cleanup() {
    if docker inspect "$name" >/dev/null 2>&1; then
        if [ "$variant" = apt ]; then
            docker exec "$name" journalctl -u pxe-tools-init.service -u pxe-tools-pxe-http.service -u pxe-tools-monitor.service \
                -u pxe-tools-worker.service -u pxe-tools-apt-update.service -n 45 --no-pager || true
        else
            docker logs --tail 45 "$name" || true
        fi
        docker rm -fv "$name" >/dev/null
    fi
    if [ "${#volumes[@]}" -gt 0 ]; then docker volume rm "${volumes[@]}" >/dev/null; fi
    if [ "$variant" = docker ] && docker network inspect "$name" >/dev/null 2>&1; then
        docker network rm "$name" >/dev/null
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

wait_https() {
    local port=$1
    for _ in {1..60}; do
        if docker exec "$name" curl -kfsS --max-time 2 "https://127.0.0.1:$port/healthz" >/dev/null 2>&1; then
            return 0
        fi
        sleep 1
    done
    return 1
}

download() {
    [[ "$1" =~ ^pxe-tools(-ansible)?_[A-Za-z0-9._-]+_(amd64|arm64|all)\.deb$ && "$2" =~ ^[0-9a-f]{64}$ ]]
    local version=${1#*_}
    version=${version%_*}
    # Fetch the exact baseline even after it ages out of Stable.
    curl -fsSL --retry 3 --max-time 90 \
        "https://github.com/TWTCloud/twt-deploy/releases/download/v$version/$1" -o "$work/$1"
    printf '%s  %s\n' "$2" "$work/$1" | sha256sum -c -
}

stage_archived_apt_baseline() {
    local version=$1 arch artifact digest archive package package_arch target
    case "$version" in
        '0.1.0~beta74')
            artifact=18116802126
            digest=1c74e369857e2a7ac41768ef8fca9e7c2e0735cc384e8b5df3a1cd9d48b912ce
            ;;
        '0.1.0~beta75')
            artifact=18136066393
            digest=4a9bab32a3c38645f66091f2ca87489d55adbca91f342e5dcd6664dd07b32842
            ;;
        *) return 1 ;;
    esac
    arch=$(dpkg-deb -f "$PXE_GUIDED_DEB" Architecture)
    [[ "$arch" == amd64 || "$arch" == arm64 ]]
    # Original channel build artifacts with 90-day retention from the build.
    printf 'Using archived Test APT baseline %s (artifact %s).\n' "$version" "$artifact"
    archive="$work/apt-baseline.zip"
    gh api --allow-escape-sequences \
        "repos/TWTCloud/twt-deploy/actions/artifacts/$artifact/zip" > "$archive"
    printf '%s  %s\n' "$digest" "$archive" | sha256sum -c -
    mkdir "$work/apt-baseline"
    for package in twt-deploy twt-deploy-ansible twt-deploy-archive-keyring; do
        package_arch=all
        if [[ "$package" == twt-deploy ]]; then package_arch="$arch"; fi
        target="$work/apt-baseline/$package.deb"
        unzip -p "$archive" "${package}_${version//\~/-}_${package_arch}.deb" > "$target"
        test "$(dpkg-deb -f "$target" Package)" = "$package"
        test "$(dpkg-deb -f "$target" Version)" = "$version"
        test "$(dpkg-deb -f "$target" Architecture)" = "$package_arch"
    done
}

case "$variant" in
    apt)
        earliest=0.1.0~beta74
        expected_baseline=
        case "${PXE_TEST_APT_VERSION:?}" in
            0.1.0~beta75) expected_baseline=$earliest ;;
            0.1.0~beta76) expected_baseline=0.1.0~beta75 ;;
        esac
        # Older channel candidates still need a baseline below their version.
        previous=0.1.0~beta70
        if dpkg --compare-versions "$PXE_TEST_APT_VERSION" gt "$earliest"; then
            previous=$earliest
            cp packaging/ci/keys/test/archive.gpg "$work/test-archive.gpg"
        else
            arch=$(dpkg-deb -f "${PXE_GUIDED_DEB:?}" Architecture)
            case "$arch" in
                amd64) digest=f4ab11c7c9fab23b86c4bef46025f6d3fc230445f51ca344c6e1f24af316efd6 ;;
                arm64) digest=f01cc9ab903dcdd63aa164b4740f21eedff8a2c9795de6afe72129c8c7beb425 ;;
                *) exit 2 ;;
            esac
            download "pxe-tools_${previous//\~/-}_$arch.deb" "$digest"
            download "pxe-tools-ansible_${previous//\~/-}_all.deb" 3b23ebbf0c39bb0ed30a4f1ad60445e2efd495b78e41ed44e214fb5ac86ca28e
        fi
        cp -- "$PXE_GUIDED_DEB" "$work/server.deb"
        cp -- "${PXE_ARCHIVE_KEYRING_DEB:?}" "$work/keyring.deb"
        cp -- "${PXE_GUIDED_ANSIBLE_DEB:?}" "$work/server-ansible.deb"
        cp -- "${PXE_CORE_TRANSITION_DEB:?}" "$work/core-transition.deb"
        cp -- "${PXE_ANSIBLE_TRANSITION_DEB:?}" "$work/module-transition.deb"
        chmod 0755 "$work"
        docker run -d --name "$name" --privileged --cgroupns private "${hostname_args[@]}" \
            --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
            --mount "type=bind,src=$work,dst=/mnt/pxe-fixture,readonly" \
            "${PXE_FRESH_APT_IMAGE:?}" /lib/systemd/systemd --unit=basic.target >/dev/null
        for _ in {1..45}; do
            if docker exec "$name" systemctl list-units --no-legend >/dev/null 2>&1; then break; fi
            sleep 1
        done
        configure_previous_apt() {
            docker exec -i -e DEBIAN_FRONTEND=noninteractive "$name" bash -es -- \
                "$previous" "$PXE_TEST_APT_VERSION" "$expected_baseline" <<'APT_LEGACY'
            set -o pipefail
            fixture=/mnt/pxe-fixture

            update_test_index() {
                local source=$1 delay output status
                for delay in 2 5 0; do
                    if output=$(LC_ALL=C apt-get -qq -o "Dir::Etc::sourcelist=$source" \
                        -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0 \
                        -o APT::Update::Error-Mode=any -o Acquire::https::No-Cache=true update 2>&1); then
                        printf '%s\n' "$output"
                        return 0
                    else
                        status=$?
                    fi
                    printf '%s\n' "$output" >&2
                    # A published Test index can change while APT fetches it.
                    if [[ "$delay" == 0 ]] || ! awk '
                        /^E: Failed to fetch / &&
                            $5 ~ /^https:\/\/packages[.]pxetools[.]com\/apt\/dists\/test\/main\/binary-(amd64|arm64)\/Packages([.]gz)?$/ &&
                            ($0 ~ / File has unexpected size / || $0 ~ / Hash Sum mismatch/) {
                            mismatch = 1
                            next
                        }
                        /^E: Some index files failed to download[.]/ { next }
                        /^(E|W|Error|Warning):/ { other_error = 1 }
                        END { exit !(mismatch && !other_error) }
                    ' <<< "$output"; then
                        return "$status"
                    fi
                    printf 'Test APT index changed during update. Retrying in %s seconds.\n' "$delay" >&2
                    sleep "$delay"
                done
            }

            source_list=/etc/apt/sources.list.d/baseline.list
            rm -f -- "$source_list"
            apt-get update -qq
            if [[ -f "$fixture/test-archive.gpg" ]]; then
                # Keep the published .deb for the interrupted Ubuntu upgrade.
                cd /var/tmp
                if [[ -d "$fixture/apt-baseline" ]]; then
                    cp -- "$fixture/apt-baseline/twt-deploy.deb" baseline.deb
                    baseline=$(dpkg-deb -f baseline.deb Version)
                    apt-get install -y --no-install-recommends ./baseline.deb \
                        "$fixture"/apt-baseline/twt-deploy-{archive-keyring,ansible}.deb
                else
                    printf 'deb [signed-by=%s] https://packages.pxetools.com/apt/ test main\n' \
                        "$fixture/test-archive.gpg" > "$source_list"
                    update_test_index "$source_list"
                    baseline=
                    versions=$(apt-cache madison twt-deploy | awk '{print $3}')
                    if [[ -n "$3" ]]; then
                        if grep -Fqx -- "$3" <<< "$versions"; then baseline=$3; fi
                    else
                        while read -r version; do
                            if [[ "$version" =~ ^0\.1\.0~beta[0-9]+$ ]] &&
                                dpkg --compare-versions "$version" ge "$1" &&
                                dpkg --compare-versions "$version" lt "$2" &&
                                dpkg --compare-versions "$version" gt "$baseline"; then
                                baseline=$version
                            fi
                        done <<< "$versions"
                    fi
                    if [[ -z "$baseline" ]]; then
                        printf 'No compatible released version remains in the Test APT index.\n' >&2
                        exit 42
                    fi
                    apt-get download "twt-deploy=$baseline"
                    mv twt-deploy_*.deb baseline.deb
                    apt-get install -y --no-install-recommends ./baseline.deb \
                        "twt-deploy-archive-keyring=$baseline" "twt-deploy-ansible=$baseline"
                    rm -- "$source_list"
                fi
                for package in twt-deploy twt-deploy-archive-keyring twt-deploy-ansible; do
                    test "$(dpkg-query -W -f='${db:Status-Status} ${Version}' "$package")" = "installed $baseline"
                done
                systemctl enable --now pxe-tools-monitor.service
            else
                apt-get install -y --no-install-recommends "$fixture"/pxe-tools_*.deb "$fixture"/pxe-tools-ansible_*.deb
                test "$(dpkg-query -W -f='${Version}' pxe-tools)" = "$1"
            fi
            systemctl stop pxe-tools-worker.service
            # The direct HTTP release did not ship this unit. Simulate an active
            # monitor and a surviving activation link from an earlier install.
            legacy=pxe-tools-rust-monitor.service
            systemd-run --quiet --unit="$legacy" --property=RuntimeDirectory=pxe-tools-rust-monitor /bin/sleep infinity
            wants=/etc/systemd/system/multi-user.target.wants
            mkdir -p "$wants"
            ln -s "/usr/lib/systemd/system/$legacy" "$wants/$legacy"
            systemctl is-active --quiet "$legacy"
            test -L "$wants/$legacy"
            # Reproduce the failed unit left by a legacy watcher even when the
            # current published baseline has already removed its PHP files.
            unit=pxe-tools-php.service
            fixture=
            if [[ $(systemctl show -p LoadState --value "$unit") == not-found ]]; then
                fixture="/run/systemd/system/$unit"
                printf '[Service]\nExecStart=/bin/false\n' > "$fixture"
                systemctl daemon-reload
            fi
            systemctl start "$unit" || true
            for _ in {1..12}; do
                if systemctl is-failed --quiet "$unit"; then break; fi
                sleep 1
            done
            if [[ -n "$fixture" ]]; then
                rm -- "$fixture"
                systemctl daemon-reload
                test -z "$(systemctl show -p FragmentPath --value "$unit")"
            fi
            systemctl is-failed --quiet "$unit"
APT_LEGACY
        }
        status=0
        configure_previous_apt || status=$?
        if [[ "$status" == 42 ]]; then
            baseline=${expected_baseline:-$earliest}
            if [[ -z "$expected_baseline" ]] &&
                dpkg --compare-versions "$PXE_TEST_APT_VERSION" gt '0.1.0~beta75'; then
                baseline=0.1.0~beta75
            fi
            stage_archived_apt_baseline "$baseline"
            configure_previous_apt
        elif [[ "$status" != 0 ]]; then
            exit "$status"
        fi
        if [[ -f "$work/test-archive.gpg" ]]; then
            previous=$(docker exec "$name" dpkg-query -W -f='${Version}' twt-deploy)
        fi
        schema=/usr/lib/pxe-tools/app/db/schema.sqlite.sql
        cert=/var/lib/pxe-tools-native/tls/cert.pem
        ;;
    docker)
        docker_baseline=packaging/ci/docker-upgrade-from.json
        prior=$(jq -er .image "$docker_baseline")
        previous=$(jq -er .version "$docker_baseline")
        [[ "$prior" =~ ^ghcr[.]io/[a-z0-9-]+/[a-z0-9-]+@sha256:[0-9a-f]{64}$ ]]
        docker pull "$prior"
        test "$(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$prior")" = "$(jq -er .source_commit "$docker_baseline")"
        mounts=()
        for location in /var/lib/pxe-tools /etc/pxe-tools /srv/http /srv/tftp /var/lib/pxe-tools-tls; do
            volume="$name-${#volumes[@]}"
            docker volume create "$volume" >/dev/null
            volumes+=("$volume")
            mounts+=(--mount "type=volume,src=$volume,dst=$location")
        done
        docker network create --internal "$name" >/dev/null
        docker run -d --name "$name" --network "$name" "${hostname_args[@]}" "${mounts[@]}" "$prior" >/dev/null
        if [ "$(docker image inspect --format '{{json .Config.Env}}' "$prior" | jq -r 'index("PXE_RUST_DIRECT_HTTP=1") != null')" = true ]; then
            wait_https 443
        else
            for _ in {1..60}; do
                if docker exec "$name" curl -fsS --max-time 2 http://127.0.0.1:8080/healthz >/dev/null 2>&1; then break; fi
                sleep 1
            done
            docker exec "$name" curl -fsS --max-time 5 http://127.0.0.1:8080/healthz >/dev/null
        fi
        schema=/app/db/schema.sqlite.sql
        cert="$(docker exec "$name" printenv TLS_DIR)/cert.pem"
        ;;
    *) exit 2 ;;
esac

# A known local account and a console-only SQLite instance are enough to
# detect lost configuration without enabling DHCP in the fixture.
docker exec -i "$name" bash -es -- "$schema" <<'PREVIOUS_INSTANCE'
    db=/var/lib/pxe-tools/pxe-tools.sqlite
    if [ ! -f "$db" ]; then
        umask 077
        runuser -u www-data -- sqlite3 "$db" < "$1"
    fi
    if [ ! -f /etc/pxe-tools/db.conf ]; then
        printf '{"driver":"sqlite","path":"%s"}\n' "$db" > /etc/pxe-tools/db.conf
        chown root:www-data /etc/pxe-tools/db.conf
        chmod 0640 /etc/pxe-tools/db.conf
    fi
    runuser -u www-data -- sqlite3 "$db" <<'SQL'
BEGIN;
INSERT OR REPLACE INTO settings(key,value) VALUES
('db_init_done','1'),('admin_created','1'),('wizard_completed','1'),
('pxe_enabled','off'),('dhcp_proxy_enabled','off'),('ui_device_term','ordinateur');
INSERT INTO users(username,password_hash)
VALUES('fixture-admin','$2y$12$zGZhsSwt3AHDHVbliUPl5eMV46SsqfpLUsIOAcZiq1frkQPqxaEcK');
COMMIT;
SQL
    admin_column=$(runuser -u www-data -- sqlite3 "$db" "SELECT name FROM pragma_table_info('users') WHERE name='is_admin'")
    if [ "$admin_column" = is_admin ]; then
        runuser -u www-data -- sqlite3 "$db" "UPDATE users SET is_admin=1 WHERE username='fixture-admin'"
    fi
PREVIOUS_INSTANCE
key=$(docker exec "$name" sha256sum /etc/pxe-tools/master.key | cut -d ' ' -f 1)
fingerprint=$(docker exec "$name" openssl x509 -in "$cert" -noout -fingerprint -sha256)

if [ "$variant" = apt ]; then
    docker exec -i -e DEBIAN_FRONTEND=noninteractive "$name" bash -es -- "${PXE_TEST_APT_VERSION:?}" "$previous" <<'APT_UPGRADE'
        set -o pipefail
        apps=/usr/share/pxe-tools/applications
        # Beta 76 adds the catalog to the Ansible package.
        if dpkg --compare-versions "$2" lt '0.1.0~beta76'; then
            test ! -e "$apps"
        fi
        source /etc/os-release
        legacy=pxe-tools-rust-monitor.service
        orphan="/etc/systemd/system/multi-user.target.wants/$legacy"
        test -L "$orphan"
        test ! -e "$orphan"
        home=/var/lib/pxe-tools-native/upgrade
        backup=
        options=()
        if [[ -f /var/tmp/baseline.deb ]]; then
            systemctl start dbus.socket pxe-tools-worker.service
            # The package refuses to stop a worker that still has a subprocess.
            settled=0
            for _ in {1..120}; do
                busy=$(sqlite3 -readonly -cmd '.timeout 5000' /var/lib/pxe-tools/pxe-tools.sqlite \
                    "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE status IN ('pending','running'));")
                worker=$(systemctl show -p MainPID --value pxe-tools-worker.service)
                group=$(systemctl show -p ControlGroup --value pxe-tools-worker.service)
                if [[ "$busy" == 0 && "$worker" != 0 && "$(cat "/sys/fs/cgroup$group/cgroup.procs")" == "$worker" ]]; then
                    settled=$((settled + 1))
                    if [[ "$settled" == 5 ]]; then break; fi
                else
                    settled=0
                fi
                sleep 1
            done
            test "$settled" = 5
            # A reinstallation runs the published preinst and postinst with
            # an already configured instance, reproducing the half-configured state.
            if [[ "$ID" = ubuntu && "$2" = '0.1.0~beta74' && "$1" = '0.1.0~beta75' ]]; then
                # The orphan can let disable succeed even though the unit is gone.
                rm -- "$orphan"
                baseline_status=0
                dpkg -i /var/tmp/baseline.deb > /var/tmp/baseline.log 2>&1 || baseline_status=$?
                cat /var/tmp/baseline.log
                test "$baseline_status" -ne 0
                grep -Fq "could not disable $legacy" /var/tmp/baseline.log
                test "$(dpkg-query -W -f='${db:Status-Status} ${Version}' twt-deploy)" = "half-configured $2"
                if systemctl is-active --quiet pxe-tools-worker.service; then exit 1; fi
                backup=$(python3 - "$home/state.json" <<'PY'
import json
import sys
with open(sys.argv[1]) as source:
    state = json.load(source)
assert state['phase'] == 'configuring'
print('/' + state['snapshot'])
PY
                )
                sha256sum "$backup/manifest.json" "$backup/database.sqlite" > /var/tmp/snapshot.sha256
                if [[ ! -L "$orphan" ]]; then ln -s "/usr/lib/systemd/system/$legacy" "$orphan"; fi
                if [[ "$VERSION_ID" = 24.04 ]]; then options+=(--fix-broken); fi
            fi
        fi
        apt-get install -y --no-remove --no-install-recommends "${options[@]}" \
            /mnt/pxe-fixture/{keyring,server,server-ansible,core-transition,module-transition}.deb
        for package in pxe-tools pxe-tools-ansible twt-deploy twt-deploy-ansible twt-deploy-archive-keyring; do
            test "$(dpkg-query -W -f='${db:Status-Status} ${Version}' "$package")" = "installed $1"
        done
        test -f "$apps/applications.yml"
        find "$apps" -type f -print0 | xargs -0 dpkg-query -S |
            awk '!/^twt-deploy-ansible: / { exit 1 }'
        test -z "$(dpkg --audit)"
        if [[ -n "$backup" ]]; then
            sha256sum -c /var/tmp/snapshot.sha256
            test -s "$backup/result.json"
            test ! -e "$home/state.json"
        fi
        if [[ -f /var/tmp/baseline.deb ]]; then
            systemctl is-active --quiet pxe-tools-admin.target
            systemctl is-active --quiet pxe-tools-worker.service
        fi
        candidate_sha=$(dpkg-deb --fsys-tarfile /mnt/pxe-fixture/server.deb \
            | tar -xOf - ./usr/lib/pxe-tools/pxe-tools-server | sha256sum)
        installed_sha=$(sha256sum /usr/lib/pxe-tools/pxe-tools-server)
        test "${candidate_sha%% *}" = "${installed_sha%% *}"
        if systemctl is-active --quiet "$legacy" || systemctl is-enabled --quiet "$legacy"; then exit 1; fi
        systemctl is-enabled --quiet pxe-tools-monitor.service
        systemctl is-active --quiet pxe-tools-monitor.service
        test "$(readlink /usr/lib/pxe-tools/pxe-tools-rust)" = pxe-tools-server
        test -z "$(find /etc/systemd /var/lib/pxe-tools-native /run -name "$legacy" -o -name 50-rust-monitor.conf)"
        test ! -e /run/pxe-tools-rust-monitor
        test ! -e /run/pxe-tools-rust-guided
        if grep -rIlE --exclude-dir=upgrade 'pxe-tools-rust|rust-monitor|rust-guided' \
            /etc/pxe-tools /var/lib/pxe-tools-native; then exit 1; fi
        socket=/run/pxe-tools-monitor/http.sock
        curl --retry 10 --retry-connrefused --retry-delay 1 --max-time 20 -fsS --unix-socket "$socket" \
            -H 'X-Pxe-Client-Ip: 127.0.0.1' http://localhost/api/monitoring/installs >/dev/null
        printf 'APT %s: previous monitor inactive and disabled. Replacement enabled, socket responsive, compatibility symlink present.\n' "$2"
        systemctl start pxe-tools-admin.target
        systemctl is-active --quiet pxe-tools-worker.service
        for unit in pxe-tools-php.service pxe-tools-nginx.service pxe-tools-dnsmasq.service; do
            if systemctl is-active --quiet "$unit" || systemctl is-failed --quiet "$unit"; then exit 1; fi
        done
        for unit in pxe-tools-php.service pxe-tools-nginx.service; do
            test "$(systemctl show --property=LoadState --value "$unit")" = not-found
            test ! -e "/usr/lib/systemd/system/$unit"
        done
        test -z "$(find /usr/lib/pxe-tools /opt/pxe-tools -type f \( -name '*.php' -o -name '*.php.j2' \) -print -quit)"
        ansible --version
APT_UPGRADE
else
    docker rm -fv "$name" >/dev/null
    docker run -d --name "$name" --network "$name" "${hostname_args[@]}" \
        "${mounts[@]}" "${PXE_RUST_GUIDED_DOCKER_IMAGE:?}" >/dev/null
    docker exec "$name" test -x /usr/lib/pxe-tools/pxe-tools-server
    docker exec "$name" bash -ec '
        test -z "$(find /etc/pxe-tools /var/lib/pxe-tools /var/lib/pxe-tools-tls /srv/http /srv/tftp \
            \( -name "*pxe-tools-rust*" -o -name "*rust-guided*" -o -name "*rust-monitor*" \) -print -quit)"
        if grep -rIlE "pxe-tools-rust|rust-monitor|rust-guided" /etc/pxe-tools /var/lib/pxe-tools; then exit 1; fi
    '
fi

wait_https 443
address=$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$name")
test -n "$address"
docker exec "$name" curl -kfsS -u fixture-admin:fixture-login-password "https://$address/admin/inventaire" > "$work/admin.html"
grep -Fq '<h1>Inventaire</h1>' "$work/admin.html"
test "$(docker exec "$name" sha256sum /etc/pxe-tools/master.key | cut -d ' ' -f 1)" = "$key"
served=$(docker exec "$name" bash -o pipefail -c 'openssl s_client -connect 127.0.0.1:443 </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256')
test "$served" = "$fingerprint"
dns_name="$server_name.$search_domain"
test "$(docker exec "$name" curl -ksS --noproxy '*' --max-time 5 -o /dev/null -w '%{http_code}' \
    --resolve "$dns_name:443:$address" -H "Origin: https://$dns_name" \
    --data 'username=fixture-admin&password=fixture-login-password' "https://$dns_name/login")" = 303
test -z "$(docker exec "$name" ss -Hlun '( sport = :67 or sport = :4011 )')"
printf 'Rust %s upgrade from %s preserved SQLite, the account, the master key and TLS. DNS login works.\n' "$variant" "$previous"

if [[ "$variant" == apt ]]; then
    # Use the candidate public script against the upgraded official APT instance.
    docker cp packaging/native/uninstall-apt.py "$name:/var/tmp/pxe-uninstall-test.py"
    docker exec -i "$name" bash -es <<'APT_PURGE'
        set -euo pipefail
        cd /var/tmp
        # The guest was started in basic.target. The native freeze command
        # needs the system D-Bus socket that a normal Debian boot provides.
        systemctl start dbus.socket
        systemctl is-active --quiet dbus.socket
        printf 'keep outside the PXE instance\n' > /var/tmp/unrelated-data
        wants=/etc/systemd/system/multi-user.target.wants
        systemctl enable pxe-tools.target pxe-tools-admin.target
        for unit in pxe-tools.target pxe-tools-admin.target; do
            test -L "$wants/$unit"
        done
        args=(--allow-legacy --purge-residuals)
        python3 ./pxe-uninstall-test.py --dry-run "${args[@]}" > pxe-removal-plan
        residual=$(awk '/^Residual plan SHA256: / { print $4 }' pxe-removal-plan)
        legacy=$(awk '/^Legacy plan SHA256: / { print $4 }' pxe-removal-plan)
        [[ "$residual" =~ ^[a-f0-9]{64}$ ]]
        args+=(--yes --residual-plan-sha256 "$residual")
        if [[ -n "$legacy" ]]; then args+=(--legacy-plan-sha256 "$legacy"); fi

        dropin=/etc/systemd/system/pxe-tools.target.d
        mkdir "$dropin"
        printf '[Unit]\nDescription=local PXE setting\n' > "$dropin/90-local.conf"
        if python3 ./pxe-uninstall-test.py "${args[@]}" > pxe-guard.log 2>&1; then
            exit 1
        fi
        cat pxe-guard.log
        grep -Fq 'local unit drop-in; preserved: pxe-tools.target' pxe-guard.log
        systemctl is-active --quiet pxe-tools-worker.service
        test -s /var/lib/pxe-tools/pxe-tools.sqlite
        rm "$dropin/90-local.conf"
        rmdir "$dropin"

        # The upgrade starts bootstrap jobs and the DNS login queues an APT
        # check. Wait for both before exercising the normal purge.
        worker=pxe-tools-worker.service
        updater=pxe-tools-apt-update.service
        db=/var/lib/pxe-tools/pxe-tools.sqlite
        ready=false
        for _ in {1..90}; do
            pid=$(systemctl show --property=MainPID --value "$worker")
            group=$(systemctl show --property=ControlGroup --value "$worker")
            busy=$(sqlite3 -readonly -cmd '.timeout 5000' "$db" \
                "SELECT EXISTS (SELECT 1 FROM init_jobs WHERE status IN ('pending','running'));")
            phase=$(sqlite3 -readonly -cmd '.timeout 5000' "$db" \
                "SELECT json_extract(value,'$.phase') FROM settings WHERE key='apt_console_update';")
            updater_state=$(systemctl show --property=ActiveState --value "$updater")
            if [[ "$pid" =~ ^[1-9][0-9]*$ && "$group" == /* && "$busy" == 0 ]] &&
                [[ "$phase" =~ ^(available|up_to_date|unavailable|failed)$ &&
                   "$updater_state" =~ ^(inactive|failed)$ ]] &&
                [[ "$(cat "/sys/fs/cgroup$group/cgroup.procs" 2>/dev/null)" == "$pid" ]]; then
                ready=true
                break
            fi
            sleep 1
        done
        test "$ready" = true
        # In CI, retain the exception chain behind the public CLI's concise error.
        python3 -c 'import runpy, sys; sys.exit(runpy.run_path(sys.argv[1])["main"](sys.argv[2:]))' \
            ./pxe-uninstall-test.py "${args[@]}"
        for package in pxe-tools pxe-tools-ansible twt-deploy twt-deploy-ansible; do
            if dpkg-query -W "$package" >/dev/null 2>&1; then exit 1; fi
        done
        for path in /etc/pxe-tools /var/lib/pxe-tools /var/lib/pxe-tools-native /opt/pxe-tools /usr/share/pxe-tools/applications; do
            test ! -e "$path"
        done
        test ! -L /etc/systemd/system/pxe-tools-apt-update.service
        for path in /usr/lib/pxe-tools/pxe-tools-server /usr/lib/pxe-tools/pxe-tools-rust \
                    /run/pxe-tools-monitor /run/pxe-tools-rust-monitor /run/pxe-tools-guided /run/pxe-tools-rust-guided \
                    "/usr/lib/systemd/system/pxe-tools-monitor.service" "/usr/lib/systemd/system/pxe-tools-rust-monitor.service" \
                    "/etc/systemd/system/pxe-tools-pxe-http.service.wants/pxe-tools-monitor.service"; do
            test ! -e "$path" && test ! -L "$path"
        done
        for unit in pxe-tools.target pxe-tools-admin.target; do
            test ! -L "$wants/$unit"
        done
        test "$(cat /var/tmp/unrelated-data)" = 'keep outside the PXE instance'

        # An older package may already have left a dangling link behind.
        leftover="$wants/pxe-tools.target"
        ln -s /usr/lib/systemd/system/pxe-tools.target "$leftover"
        python3 ./pxe-uninstall-test.py --dry-run > pxe-leftover.log
        grep -Fxq "Preserved for manual review: $leftover" pxe-leftover.log
        test -L "$leftover"
APT_PURGE
    printf 'Rust APT uninstall completed with real systemd and dpkg.\n'
fi
