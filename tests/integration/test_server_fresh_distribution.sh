#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Run on a disposable Linux runner with Docker and no host PXE network.
set -euo pipefail

variant="${1:?apt or docker}"
container="pxe-server-fresh-$variant-$$"
server_name=pxe-console-fixture
search_domain=lan.example.test
cleanup() {
    if docker inspect "$container" >/dev/null 2>&1; then
        if [ "$variant" = apt ]; then
            docker exec "$container" journalctl -u pxe-tools-pxe-http.service \
                -u pxe-tools-worker.service -u pxe-tools-apt-update.service --no-pager -n 60 || true
        else
            docker logs --tail 40 "$container" || true
        fi
        docker rm -fv "$container" >/dev/null
    fi
    if [ "$variant" = docker ] && docker network inspect "$container" >/dev/null 2>&1; then
        docker network rm "$container" >/dev/null
    fi
}
trap cleanup EXIT

start_apt_container() {
    local name="$1"
    docker run -d --name "$name" --privileged --cgroupns private \
        --hostname "$server_name" --dns-search "$search_domain" \
        --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
        --mount "type=bind,src=${PXE_GUIDED_DEB:?},dst=/var/tmp/pxe-tools.deb,readonly" \
        --mount "type=bind,src=${PXE_ARCHIVE_KEYRING_DEB:?},dst=/var/tmp/pxe-keyring.deb,readonly" \
        "${PXE_FRESH_APT_IMAGE:?}" /lib/systemd/systemd --unit=basic.target >/dev/null
    for _ in {1..45}; do
        if docker exec "$name" systemctl list-units --no-legend >/dev/null 2>&1; then return; fi
        sleep 1
    done
    return 1
}

capture_onboarding() (
    local address="$1" browser capture temp port server viewport theme page stem palette reference_palette
    local -a browser_args theme_args
    browser=$(command -v google-chrome || command -v chromium)
    capture="$(dirname -- "$PXE_GUIDED_DEB")/onboarding-screenshots"
    mkdir -p "$capture"
    temp=$(mktemp -d)
    server=
    trap 'if [[ -n "$server" ]]; then kill "$server" 2>/dev/null || true; fi; rm -rf -- "$temp"' EXIT
    docker cp "$container:/var/tmp/pxe-onboarding-pages/." "$temp/"
    mkdir "$temp/console-assets"
    docker exec "$container" cat /run/pxe-tools-guided/cert.pem > "$temp/ca.pem"
    for asset in style.css mona.woff2 mark.svg chevron.svg alpine.svg windows-11.png; do
        curl --noproxy '*' --cacert "$temp/ca.pem" -fsS --max-time 10 \
            "https://$address/console-assets/$asset" -o "$temp/console-assets/$asset"
    done
    python3 -B tests/integration/fixtures/onboarding_capture.py "$temp" > "$temp/port" &
    server=$!
    for _ in {1..50}; do
        [[ ! -s "$temp/port" ]] || break
        sleep .1
    done
    read -r port < "$temp/port"
    browser_args=(--headless --no-sandbox --disable-dev-shm-usage --disable-background-networking
        --no-proxy-server --no-first-run --disable-extensions --disable-gpu "--user-data-dir=$temp/profile"
        --timeout=10000)
    for theme in light dark; do
        theme_args=()
        if [[ "$theme" == dark ]]; then theme_args+=(--force-dark-mode); fi
        for viewport in 1120,900 390,844; do
            reference_palette=
            while IFS='|' read -r page title; do
                stem="$capture/$page-$theme-${viewport/,/x}"
                printf 'Render onboarding screen %s (%s, %s)\n' "$page" "$theme" "$viewport"
                timeout 60 "$browser" "${browser_args[@]}" "${theme_args[@]}" "--window-size=$viewport" \
                    --dump-dom "--screenshot=$stem.png" "http://127.0.0.1:$port/$page.html" < /dev/null > "$temp/view.html"
                grep -q "data-theme=\"$theme\"" "$temp/view.html"
                grep -Fq "$title" "$temp/view.html"
                if [[ "$page" == overview ]]; then
                    grep -Fq 'data-first-steps-spacing="pass"' "$temp/view.html"
                fi
                case "$page" in
                    code|account|network|network-server|network-console|options|review)
                        grep -Fq 'data-wizard-order="pass"' "$temp/view.html"
                        grep -Fq 'data-wizard-tracks="pass"' "$temp/view.html"
                        ;;
                esac
                case "$page" in
                    welcome-*)
                        grep -Fq 'data-welcome-audit="pass"' "$temp/view.html"
                        ;;
                    images-library|windows-progress|windows-failure)
                        grep -Fq 'data-images-audit="pass"' "$temp/view.html"
                        ;;
                    network|network-server|network-console|network-settings|assignment)
                        grep -Fq 'data-network-audit="pass"' "$temp/view.html"
                        palette=$(sed -n 's/.*data-network-palette="\([^"]*\)".*/\1/p' "$temp/view.html")
                        test -n "$palette"
                        if [[ "$page" == network ]]; then
                            reference_palette="$palette"
                        else
                            test "$palette" = "$reference_palette"
                        fi
                        ;;
                esac
                test -s "$stem.png"
            done <<'SCREENS'
welcome-checking|id="wizard-title">Bienvenue dans TWT Deploy</h1>
welcome-current|id="wizard-title">Bienvenue dans TWT Deploy</h1>
welcome-unavailable|id="wizard-title">Bienvenue dans TWT Deploy</h1>
welcome-available|id="wizard-title">Bienvenue dans TWT Deploy</h1>
code|id="wizard-title">Code de configuration</h1>
account|id="wizard-title">Créer le compte d’administration</h1>
network|id="wizard-title">Configurer le démarrage réseau</h1>
network-server|id="wizard-title">Configurer le démarrage réseau</h1>
network-console|id="wizard-title">Configurer le démarrage réseau</h1>
network-settings|<h1>Réseau PXE</h1>
assignment|<h1>Installation Debian guidée</h1>
options|id="wizard-title">Options facultatives</h1>
review|id="wizard-title">Vérifier la configuration</h1>
overview|id="overview-first-steps">Premiers pas</h2>
images-library|<h1>Images PXE</h1>
images-transfers|Transferts et préparations</h2>
windows-source|class="panel panel--form windows-source-panel"
windows-progress|<strong>25 %</strong>
windows-failure|Espace insuffisant pour extraire l’image Windows.
SCREENS
        done
    done
    printf '%s\n' 'Render scrolled inventory header (dark, 1120,900)'
    timeout 30 "$browser" "${browser_args[@]}" --force-dark-mode --window-size=1120,900 \
        --dump-dom "--screenshot=$capture/inventory-scroll-dark-1120x900.png" \
        "http://127.0.0.1:$port/inventory-scroll.html" < /dev/null > "$temp/view.html"
    grep -Fq 'data-header-scroll="pass"' "$temp/view.html"
    test -s "$capture/inventory-scroll-dark-1120x900.png"
)

case "$variant" in
    apt)
        start_apt_container "$container"
        docker exec -i -e DEBIAN_FRONTEND=noninteractive "$container" bash -es -- "${PXE_TEST_APT_VERSION:-0.1.0~guided1}" <<'APT_GUEST'
            apt-get update -qq
            apt-get install -y --no-install-recommends /var/tmp/pxe-tools.deb /var/tmp/pxe-keyring.deb
            test "$(dpkg-query -W -f='${Version}' twt-deploy)" = "$1"
            systemctl is-active --quiet pxe-tools-admin.target
            systemctl is-active --quiet pxe-tools-worker.service
            if systemctl is-active --quiet pxe-tools-dnsmasq.service; then exit 1; fi
            # With setup still pending, dnsmasq renders an inert configuration.
            # Starting the event watcher exercises its real systemd dependencies.
            systemctl start pxe-tools-dnsmasq-tail.service
            systemctl is-active --quiet pxe-tools-dnsmasq-tail.service
            systemctl is-active --quiet pxe-tools-dnsmasq.service
            test -z "$(ss -Hlun '( sport = :67 or sport = :4011 )')"
            for unit in pxe-tools-php.service pxe-tools-nginx.service; do
                test "$(systemctl show --property=LoadState --value "$unit")" = not-found
                if systemctl is-failed --quiet "$unit"; then exit 1; fi
            done
            test -z "$(find /usr/lib/pxe-tools /opt/pxe-tools -type f \( -name '*.php' -o -name '*.php.j2' \) -print -quit)"
            test ! -e /usr/lib/pxe-tools/app/worker_legacy.py
            test ! -d /opt/pxe-tools/nginx
            test ! -d /run/php
            test -x /opt/pxe-tools/init/sqlite-init.sh
            test ! -e /opt/pxe-tools/init/php-init.sh
            test ! -e /opt/pxe-tools/init/render-legacy-boot-templates.sh
            test ! -e /opt/pxe-tools/init/render-nginx-conf.sh
            test ! -e /usr/lib/pxe-tools/native/reconcile-stock.py
            python3 - <<'PYMODULE'
import runpy
module = runpy.run_path('/usr/lib/pxe-tools/native/reconcile-nginx.py')
assert not hasattr(module['Reconciler'], 'reconcile')
PYMODULE
            systemctl stop pxe-tools-dnsmasq-tail.service pxe-tools-dnsmasq.service
APT_GUEST
        docker exec -i "$container" bash -es <<'LATE_ADDRESS_GUEST'
            set -euo pipefail
            unit=pxe-tools-pxe-http.service
            cert=/run/pxe-tools-guided/cert.pem
            other=198.51.100.254/32
            cidr=$(ip -o -4 address show up scope global | awk '$2 == "eth0" {print $4}')
            [[ "$cidr" =~ ^[0-9.]+/[0-9]+$ ]]
            address=${cidr%/*}
            default_route=$(ip -4 route show default)
            [[ "$default_route" != *$'\n'* ]]
            read -r -a route <<< "$default_route"

            restore_address() {
                ip -4 address add "$cidr" broadcast + dev eth0
                if [[ -n "$default_route" && "$(ip -4 route show default)" != "$default_route" ]]; then
                    ip -4 route replace "${route[@]}"
                fi
            }

            console_bound_to() {
                local port ip expected actual
                for port in 80 443; do
                    expected=$(for ip in "$@"; do printf '%s:%s\n' "$ip" "$port"; done | sort)
                    actual=$(ss -Hltn "sport = :$port" | awk '{print $4}' | sort)
                    [[ "$actual" == "$expected" ]] || return 1
                done
            }

            wait_for_listeners() {
                for _ in {1..50}; do
                    if console_bound_to "$@"; then return; fi
                    sleep .2
                done
                printf 'Expected the console listeners only on %s\n' "$*" >&2
                ss -Hltn '( sport = :80 or sport = :443 )' >&2
                return 1
            }

            assert_same_service() {
                systemctl is-active --quiet "$unit"
                test "$(systemctl show --property=MainPID --value "$unit")" = "$pid"
            }

            client=(curl -fsS --noproxy '*' --max-time 5 --cacert "$cert")
            ip -4 address del "$cidr" dev eth0
            test -z "$(ip -o -4 address show up scope global)"
            # Start the installed service in the same address order as a late DHCP lease.
            systemctl restart "$unit"
            pid=$(systemctl show --property=MainPID --value "$unit")
            test "$(readlink "/proc/$pid/exe")" = /usr/lib/pxe-tools/pxe-tools-server
            wait_for_listeners 127.0.0.1
            test "$("${client[@]}" https://127.0.0.1/healthz)" = ok

            ip -4 address add "$other" dev eth0
            restore_address
            wait_for_listeners 127.0.0.1 "$address"
            test "$("${client[@]}" -o /tmp/pxe-late-address.html -w '%{http_code}' \
                "https://$address/init/welcome")" = 200
            grep -q 'id="wizard-title"' /tmp/pxe-late-address.html
            assert_same_service
            test -z "$(ss -Hlun '( sport = :67 or sport = :69 or sport = :4011 )')"

            ip -4 address del "$cidr" dev eth0
            wait_for_listeners 127.0.0.1
            test "$("${client[@]}" https://127.0.0.1/healthz)" = ok
            assert_same_service

            ip -4 address del "$other" dev eth0
            restore_address
            wait_for_listeners 127.0.0.1 "$address"
            assert_same_service
            printf 'Packaged systemd console followed IPv4 arrival and removal without a restart or PXE listeners.\n'
LATE_ADDRESS_GUEST
        ;;
    docker)
        docker network create --internal "$container" >/dev/null
        docker run -d --name "$container" --network "$container" --cap-add NET_ADMIN \
            --hostname "$server_name" --dns-search "$search_domain" \
            "${PXE_RUST_GUIDED_DOCKER_IMAGE:?}" >/dev/null
        docker exec "$container" bash -ec '
            test -z "$(find /app /opt/pxe-tools /etc/s6-overlay/s6-rc.d -iname "*php*" -print -quit)"
            test -z "$(find /etc/s6-overlay/s6-rc.d -iname "*nginx*" -print -quit)"
            test -x /opt/pxe-tools/init/sqlite-init.sh
            test -f /etc/s6-overlay/s6-rc.d/bootstrap-tls/dependencies.d/sqlite-init
            test ! -e /app/worker_legacy.py
            test ! -d /etc/nginx
            test ! -d /run/php
        '
        ;;
    *) exit 2 ;;
esac

for _ in {1..60}; do
    if docker exec "$container" curl -kfsS --max-time 2 https://127.0.0.1/healthz >/dev/null 2>&1; then break; fi
    sleep 1
done
docker exec "$container" bash -ec '
    test "$(curl -fsS --max-time 5 -o /dev/null -w "%{redirect_url}" http://127.0.0.1/)" = "https://127.0.0.1/admin/"
    test "$(curl -kfsS --max-time 5 -o /dev/null -w "%{redirect_url}" https://127.0.0.1/admin/)" = "https://127.0.0.1/init/welcome"
    curl -kfsS --max-time 5 https://127.0.0.1/init/welcome >/dev/null
    test -s /run/pxe-tools-guided/setup-code
    for executable in php nginx ansible; do
        if command -v "$executable"; then exit 1; fi
    done
    if compgen -G "/usr/sbin/php-fpm*" >/dev/null; then exit 1; fi
    test -z "$(ss -Hlun "( sport = :67 or sport = :4011 )")"
'
address=$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$container")
test -n "$address"
docker exec "$container" curl -fsS --max-time 5 --cacert /run/pxe-tools-guided/cert.pem \
    "https://$address/init/welcome" >/dev/null
capture_views=0
if [[ "$variant" == apt && "${GITHUB_ACTIONS:-}" == true && "$(uname -m)" == x86_64 &&
      "${PXE_CAPTURE_ONBOARDING:-1}" == 1 ]]; then
    capture_views=1
fi
if [[ "$variant" == apt ]]; then
    docker exec -i -e "PXE_CAPTURE_ONBOARDING=$capture_views" "$container" \
        bash -s < tests/integration/test_startup_welcome.sh
fi
docker exec -e "PXE_CAPTURE_ONBOARDING=$capture_views" "$container" bash -ec '
    trap "printf \"Assistant fixture failed near line %s\\n\" \$LINENO >&2" ERR
    umask 022
    capture_page() {
        if [[ "$PXE_CAPTURE_ONBOARDING" == 1 ]]; then
            mkdir -p /var/tmp/pxe-onboarding-pages
            printf "%s\n" "$2" > "/var/tmp/pxe-onboarding-pages/$1.html"
        fi
    }
    variant="$1"
    address="$2"
    dns_name="$3"
    search_domain="$4"
    origin=https://127.0.0.1
    redirect_origin="https://$address"
    redirect=(curl -fsS --max-time 5 --cacert /run/pxe-tools-guided/cert.pem
              -o /dev/null -w "%{http_code} %{redirect_url}")
    test "$("${redirect[@]}" "$redirect_origin/init/network")" = "302 $redirect_origin/init/welcome"
    test "$("${redirect[@]}" -b __Host-pxe-session=00000000000000000000000000000000 \
        "$redirect_origin/init/network")" = "302 $redirect_origin/init/welcome"
    printf "Fresh onboarding redirects to the welcome page with or without a stale session (%s)\n" "$variant"
    code=$(</run/pxe-tools-guided/setup-code)
    [[ "$code" =~ ^[0-9]{4}-[0-9]{4}$ ]]
    welcome=$(curl -kfsS --max-time 5 "$origin/init/welcome")
    [[ "$welcome" == *"Bienvenue dans TWT Deploy"* && "$welcome" != *"name=\"code\""* ]]
    test "$(curl -kfsS --max-time 5 -o /dev/null -w "%{redirect_url}" "$origin/init/admin")" = "$origin/init/code"
    page=$(curl -kfsS --max-time 5 "$origin/init/code")
    capture_page code "$page"
    [[ "$page" == *"/console-assets/style.css"* && "$page" == *"id=\"copy-setup-command\""* ]]
    if [[ "$page" != *"id=\"setup-code\""*"class=\"setup-help\""* ]]; then
        echo "The code step must show its help below the code field in one column." >&2
        exit 1
    fi
    test "$(grep -o "name=\"code\"" <<< "$page" | wc -l)" -eq 1
    [[ "$page" == *"Étape 1 sur 5"* ]]
    [[ "$page" == *"id=\"setup-code\" name=\"code\" type=\"text\" inputmode=\"numeric\""* ]]
    [[ "$page" != *"name=\"username\""* && "$page" != *"$code"* ]]
    css=$(curl -kfsS --max-time 5 "$origin/console-assets/style.css")
    [[ "$css" == *".setup-command-row"* ]]
    if [[ "$variant" == apt ]]; then
        test "$(dpkg-query -S /usr/bin/pxe-tools)" = "twt-deploy: /usr/bin/pxe-tools"
        [[ "$page" == *"<code id=\"setup-command\">sudo pxe-tools setup</code>"* ]]
        output=$(pxe-tools setup)
        [[ "$output" == *"https://$address/init/welcome#code=$code"* ]]
        if runuser -u nobody -- pxe-tools setup; then exit 1; fi
    else
        [[ "$page" == *"<code id=\"setup-command\">cat /run/pxe-tools-guided/setup-code</code>"* ]]
    fi
    request=(curl -ksS --max-time 5 -o /dev/null -w "%{http_code} %{redirect_url}" -H "Origin: $origin")
    account=(--data-urlencode "username=setup-fixture" --data-urlencode "password=fixture-only-password"
             --data-urlencode "password_confirm=fixture-only-password")
    wrong_code="0${code:1}"
    [[ "$wrong_code" != "$code" ]] || wrong_code="1${code:1}"
    test "$("${request[@]}" "$origin/init/code" --data-urlencode "code=$wrong_code")" = "403 "
    test "$(curl -ksS --max-time 5 -o /dev/null -w "%{http_code}" -H "Origin: https://unrelated.example.test" \
        --data-urlencode "code=$code" "$origin/init/code")" = 403
    test "$("${request[@]}" "$origin/init/admin" "${account[@]}")" = "403 "
    test "$("${request[@]}" -b "__Host-pxe-setup=0123456789abcdef0123456789abcdef" "$origin/init/admin" "${account[@]}")" = "403 "
    test ! -e /etc/pxe-tools/db.conf
    setup_cookie=$(mktemp)
    test "$("${request[@]}" "$origin/init/code" --data-urlencode "code=${code//-/}")" = "303 $origin/init/admin"
    test "$("${request[@]}" -c "$setup_cookie" "$origin/init/code" --data-urlencode "code=${code//-/ }")" = "303 $origin/init/admin"
    grep -q "^#HttpOnly_.*__Host-pxe-setup" "$setup_cookie"
    test ! -e /etc/pxe-tools/db.conf
    account_page=$(curl -kfsS --max-time 5 -b "$setup_cookie" "$origin/init/admin")
    capture_page account "$account_page"
    [[ "$account_page" == *"name=\"username\""* && "$account_page" != *"name=\"code\""* ]]
    [[ "$account_page" == *"aria-current=\"step\""* && "$account_page" == *"class=\"form-stack wizard-account-fields\""* ]]
    [[ "$account_page" == *"Étape 2 sur 5"* ]]
    wrong_confirmation=$(curl -ksS --max-time 5 -b "$setup_cookie" -H "Origin: $origin" \
      --data "username=setup-fixture&password=fixture-only-password&password_confirm=other" "$origin/init/admin")
    [[ "$wrong_confirmation" == *"aria-invalid=\"true\""* && "$wrong_confirmation" == *"value=\"setup-fixture\""* ]]
    [[ "$wrong_confirmation" != *"fixture-only-password"* ]]
    for path in /init/code /init/db /init/admin /init/db /init/admin; do
        test "$("${request[@]}" "$origin$path" --data-urlencode "code=$wrong_code")" = "403 "
    done
    throttle_headers=$(mktemp)
    test "$("${request[@]}" -D "$throttle_headers" "$origin/init/code" --data-urlencode "code=$code")" = "429 "
    grep -qi "^retry-after: [1-9]" "$throttle_headers"
    rm "$throttle_headers"
    for path in /init/db /init/admin; do
        test "$("${request[@]}" "$origin$path" "${account[@]}" --data-urlencode "code=$code")" = "429 "
    done
    test ! -e /etc/pxe-tools/db.conf
    setup_headers=$(mktemp)
    browser_session=$(mktemp)
    test "$("${request[@]}" -D "$setup_headers" -b "$setup_cookie" -c "$browser_session" \
      "$origin/init/admin" "${account[@]}")" = "303 $origin/init/network"
    grep -qi "^set-cookie: __Host-pxe-setup=;.*Max-Age=0" "$setup_headers"
    grep -qi "^set-cookie: __Host-pxe-session=[0-9a-f]\{32\}; Path=/; Secure; HttpOnly; SameSite=Strict" "$setup_headers"
    grep -q "^#HttpOnly_.*__Host-pxe-session" "$browser_session"
    if grep -q "__Host-pxe-setup" "$browser_session"; then exit 1; fi
    after_create=$(curl -kfsS --max-time 5 -b "$browser_session" "$origin/init/network")
    [[ "$after_create" == *"Configurer le démarrage réseau"* && "$after_create" == *"Étape 3 sur 5"* ]]
    [[ "$after_create" == *"Réseau des appareils à démarrer"* && "$after_create" != *"name=\"pxe_subnet\""* ]]
    [[ "$after_create" != *"name=\"pxe_ip\""* && "$after_create" != *"name=\"dhcp_proxy_cidr\""* ]]
    capture_page network "$after_create"
    network_error=$(curl -ksS --max-time 5 -b "$browser_session" -H "Origin: $origin" \
      --data "role=external" "$origin/init/network")
    [[ "$network_error" == *"id=\"wizard-network-problem\""* && "$network_error" == *"href=\"#network-addresses\""* ]]
    [[ "$network_error" == *"name=\"role\" value=\"external\" checked"* ]]
    test "$("${request[@]}" -b "$setup_cookie" "$origin/init/admin" "${account[@]}")" = "403 "
    rm "$setup_cookie" "$setup_headers" "$browser_session"
    curl -kfsS --max-time 5 --user setup-fixture:fixture-only-password "$origin/admin/inventaire" >/dev/null

    tls_cert=/run/pxe-tools-guided/cert.pem
    dns_origin="https://$dns_name"
    dns_client=(curl -sS --noproxy "*" --max-time 5 --cacert "$tls_cert" --resolve "$dns_name:443:$address")
    status=(-o /dev/null -w "%{http_code}")
    test "$(curl -fsS --noproxy "*" --max-time 5 --resolve "$dns_name:80:$address" -o /dev/null \
        -w "%{redirect_url}" "http://$dns_name/")" = "$dns_origin/admin/"
    test "$("${dns_client[@]}" "${status[@]}" --data "" -H "Origin: https://unrelated.example.test" "$dns_origin/login")" = 403
    test "$("${dns_client[@]}" "${status[@]}" --data "" -H "Origin: https://unrelated.example.test" \
        -H "Host: unrelated.example.test" "$dns_origin/login")" = 403
    fixture=$(mktemp -d)
    test "$("${dns_client[@]}" "${status[@]}" --cookie-jar "$fixture/session" -H "Origin: $dns_origin" \
        --data "username=setup-fixture&password=fixture-only-password" "$dns_origin/login")" = 303
    network=$("${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/init/network")
    [[ "$network" == *"Étape 3 sur 5"* && "$network" == *"class=\"form-stack wizard-network-form\""* ]]
    [[ "$network" == *"name=\"role\" value=\"proxy\" checked"*"name=\"role\" value=\"external\">"*"name=\"role\" value=\"server\">"*"name=\"role\" value=\"console\">"* ]]
    [[ "$network" == *"name=\"network_address_"* ]]
    [[ "$network" == *"class=\"form-actions wizard-footer\"><button type=\"submit\">Continuer vers les options"* ]]
    console=$("${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/admin/inventaire")
    capture_page inventory "$console"
    [[ "$console" == *"name=\"color-scheme\" content=\"light dark\""* ]]
    [[ "$console" == *"<footer class=\"sidebar-footer\">"*"data-sidebar-toggle"*"</footer>"* ]]
    [[ "$console" == *"<header class=\"masthead\">"*"mobile-toggle"*"<span class=\"masthead-label\">"* ]]
    [[ "$console" == *"class=\"profile-avatar\""* && "$console" == *"class=\"profile-appearance\""* ]]
    [[ "$console" == *"<dialog class=\"notification-panel\" id=\"notification-panel\""* ]]
    for theme in auto light dark; do
        [[ "$console" == *"name=\"theme-header\" value=\"$theme\" data-theme-choice"* ]]
        [[ "$console" == *"name=\"theme-drawer\" value=\"$theme\" data-theme-choice"* ]]
    done
    test "$("${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/admin/notifications")" = "[]"
    accounts=$("${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/admin/access/users")
    [[ "$accounts" == *"href=\"#add-account\" aria-haspopup=\"dialog\" data-account-open>Ajouter un compte"* ]]
    [[ "$accounts" == *"<dialog class=\"account-dialog\" id=\"add-account\" aria-labelledby=\"add-account-title\">"* ]]
    [[ "$accounts" == *"<dialog class=\"account-dialog\" id=\"edit-account-"* ]]
    [[ "$accounts" == *"<fieldset class=\"permission-fields\" data-account-rights>"* ]]
    [[ "$accounts" == *"<fieldset class=\"permission-fields\" data-account-rights disabled>"* ]]
    admin_rights=${accounts#*data-account-rights disabled>}
    admin_rights=${admin_rights%%</fieldset>*}
    rights_count=$(grep -o "name=\"scope\"" <<< "$admin_rights" | wc -l)
    test "$rights_count" -gt 0
    test "$rights_count" -eq "$(grep -o " checked>" <<< "$admin_rights" | wc -l)"
    iso_settings="$dns_origin/settings/images/storage"
    iso_volume=/srv/pxe-iso-fixture
    install -d -m 0755 "$iso_volume"
    install -d -m 0755 /media
    iso_form=(-H "Origin: $dns_origin" --cookie "$fixture/session")
    test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "directory=$iso_volume" "$iso_settings")" = 422
    printf "pxe-iso-storage-v1\n" > "$iso_volume/.pxe-iso-storage-v1"
    chmod 0644 "$iso_volume/.pxe-iso-storage-v1"
    mkdir -m 0755 "$iso_volume/Images PXE"
    mkdir -m 0700 "$iso_volume/prive"
    mkdir -m 0775 "$iso_volume/partage"
    if [[ "$variant" == apt ]]; then
        mkdir -m 0755 "$iso_volume/lecture-seule"
        printf "pxe-iso-storage-v1\n" > "$iso_volume/lecture-seule/.pxe-iso-storage-v1"
        mount --bind "$iso_volume/lecture-seule" "$iso_volume/lecture-seule"
        mount -o remount,bind,ro "$iso_volume/lecture-seule"
    fi
    ln -s /etc "$iso_volume/lien"
    iso_browser="$iso_settings/browse"
    iso_create="$iso_settings/create"
    test "$("${dns_client[@]}" "${status[@]}" "$iso_browser")" = 401
    iso_roots=$("${dns_client[@]}" -f --cookie "$fixture/session" "$iso_browser")
    [[ "$iso_roots" == *"\"path\":\"/srv\""* ]]
    iso_media=$("${dns_client[@]}" -f --cookie "$fixture/session" --get --data-urlencode "path=/media" "$iso_browser")
    [[ "$iso_media" == *"\"parent\":null"* && "$iso_media" == *"\"can_create\":true"* ]]
    iso_folders=$("${dns_client[@]}" -f --cookie "$fixture/session" --get --data-urlencode "path=$iso_volume" "$iso_browser")
    python3 -c "
import json, sys
data = json.load(sys.stdin)
entries = {entry[\"name\"]: entry for entry in data[\"directories\"]}
assert data[\"selectable\"] and data[\"parent\"] == \"/srv\", data
assert entries[\"Images PXE\"][\"unavailable\"] is None, entries
assert \"ouvrir ce dossier\" in entries[\"prive\"][\"unavailable\"], entries
assert \"protégé en écriture\" in entries[\"partage\"][\"unavailable\"], entries
if sys.argv[1] == \"apt\":
    assert \"lecture seule\" in entries[\"lecture-seule\"][\"note\"], entries
assert \"lien\" not in entries, entries
" "$variant" <<< "$iso_folders"
    iso_child=$("${dns_client[@]}" -f --cookie "$fixture/session" --get --data-urlencode "path=$iso_volume/Images PXE" "$iso_browser")
    [[ "$iso_child" == *"\"selectable\":false"* && "$iso_child" == *"\"parent\":\"$iso_volume\""* ]]
    [[ "$iso_child" == *"fichier d’autorisation manque"* ]]
    test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "directory=$iso_volume/Images PXE" "$iso_settings")" = 422
    printf "pxe-iso-storage-v1\n" > "$iso_volume/Images PXE/.pxe-iso-storage-v1"
    iso_child=$("${dns_client[@]}" -f --cookie "$fixture/session" --get --data-urlencode "path=$iso_volume/Images PXE" "$iso_browser")
    [[ "$iso_child" == *"\"selectable\":true"* ]]
    if [[ "$variant" == apt ]]; then
        read_only=$("${dns_client[@]}" -f --cookie "$fixture/session" --get --data-urlencode "path=$iso_volume/lecture-seule" "$iso_browser")
        [[ "$read_only" == *"\"selectable\":false"* && "$read_only" == *"lecture seule"* ]]
        test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "directory=$iso_volume/lecture-seule" "$iso_settings")" = 422
        test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "parent=$iso_volume/lecture-seule" \
            --data-urlencode "name=Interdit" "$iso_create")" = 422
        umount "$iso_volume/lecture-seule"
    fi
    for inaccessible in /etc "$iso_volume/lien" "$iso_volume/../../etc" "$iso_volume/prive" "$iso_volume/partage"; do
        test "$("${dns_client[@]}" "${status[@]}" --cookie "$fixture/session" --get --data-urlencode "path=$inaccessible" "$iso_browser")" = 404
        test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "parent=$inaccessible" \
            --data-urlencode "name=Interdit" "$iso_create")" = 422
    done
    make_directory=(--data-urlencode "parent=$iso_volume" --data-urlencode "name=ISO du laboratoire")
    test "$("${dns_client[@]}" "${status[@]}" --cookie "$fixture/session" -H "Origin: https://unrelated.example.test" \
        "${make_directory[@]}" "$iso_create")" = 403
    test "$("${dns_client[@]}" "${status[@]}" -H "Origin: $dns_origin" "${make_directory[@]}" "$iso_create")" = 401
    test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "parent=$iso_volume" \
        --data-urlencode "name=../interdit" "$iso_create")" = 422
    queue_iso_creation() {
        "${dns_client[@]}" -f "${iso_form[@]}" "${make_directory[@]}" "$iso_create" |
            python3 -c "import json,sys; print(json.load(sys.stdin)[\"id\"])"
    }
    wait_iso_creation() {
        local job="$1" expected="$2" result
        for _ in {1..30}; do
            result=$("${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/jobs/$job/status")
            case "$result" in
                *"\"status\":\"$expected\""*) return ;;
                *"\"status\":\"failed\""*|*"\"status\":\"success\""*) break ;;
            esac
            sleep 1
        done
        printf "Unexpected ISO directory job result: %s\n" "$result" >&2
        return 1
    }
    iso_job=$(queue_iso_creation)
    wait_iso_creation "$iso_job" success
    created="$iso_volume/ISO du laboratoire"
    test "$(stat -c "%u:%a" "$created")" = "0:755"
    test "$(stat -c "%u:%a" "$created/.pxe-iso-storage-v1")" = "0:644"
    test "$(cat "$created/.pxe-iso-storage-v1")" = "pxe-iso-storage-v1"
    iso_child=$("${dns_client[@]}" -f --cookie "$fixture/session" --get --data-urlencode "path=$created" "$iso_browser")
    [[ "$iso_child" == *"\"selectable\":true"* ]]
    iso_duplicate=$(queue_iso_creation)
    wait_iso_creation "$iso_duplicate" failed
    test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "directory=$created" "$iso_settings")" = 303
    test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data-urlencode "directory=$iso_volume/Images PXE" "$iso_settings")" = 303
    iso_page=$("${dns_client[@]}" -f --cookie "$fixture/session" "$iso_settings")
    [[ "$iso_page" == *"<code>$iso_volume/Images PXE/inbox</code>"* ]]
    media_page=$("${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/settings/images/media")
    [[ "$media_page" == *"<code>$iso_volume/Images PXE/inbox</code>"* ]]
    test "$("${dns_client[@]}" "${status[@]}" "${iso_form[@]}" --data "directory=" "$iso_settings")" = 303

    alias=inventory.example.test
    openssl req -x509 -nodes -newkey rsa:2048 -days 1 -subj "/CN=$alias" \
        -addext "subjectAltName=DNS:$alias,DNS:*.$search_domain" \
        -keyout "$fixture/key.pem" -out "$fixture/cert.pem" >/dev/null 2>&1
    test "$("${dns_client[@]}" "${status[@]}" --cookie "$fixture/session" -H "Origin: $dns_origin" \
        --data-urlencode "certificate@$fixture/cert.pem" --data-urlencode "private_key@$fixture/key.pem" \
        "$dns_origin/admin/certificates")" = 303
    alias_origin="https://$alias"
    alias_client=(curl -sS --noproxy "*" --max-time 5 --cacert "$fixture/cert.pem" --resolve "$alias:443:$address")
    test "$("${alias_client[@]}" "${status[@]}" -H "Origin: $alias_origin" --data "" "$alias_origin/login")" = 422
    test "$("${alias_client[@]}" "${status[@]}" -H "Host: unrelated.$search_domain" \
        -H "Origin: https://unrelated.$search_domain" --data "" "$alias_origin/login")" = 403
    test "$("${alias_client[@]}" "${status[@]}" --user setup-fixture:fixture-only-password \
        -H "Origin: $alias_origin" --data "restore_default=1" "$alias_origin/admin/certificates")" = 303
    "${dns_client[@]}" -f --cookie "$fixture/session" "$dns_origin/admin/inventaire" >/dev/null
    test "$("${dns_client[@]}" "${status[@]}" -H "Host: $alias" \
        -H "Origin: $alias_origin" --data "" "$dns_origin/login")" = 403
    printf "Browser login works on %s and a certificate alias is accepted only while active.\n" "$dns_name"
    if [[ "$variant" == apt ]]; then
        output=$(pxe-tools setup)
        [[ "$output" == *"https://$address/admin/"* && "$output" != *"$code"* ]]
    fi
' _ "$variant" "$address" "$server_name.$search_domain" "$search_domain"
if [[ "$variant" == apt ]]; then
    test_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
    docker cp "$test_dir/fixtures/git_https.py" "$container:/var/tmp/pxe-git-fixture.py"
    docker exec -i -e "PXE_CAPTURE_ONBOARDING=$capture_views" "$container" bash -es <<'ANSIBLE_ONBOARDING'
        set -euo pipefail
        origin=https://127.0.0.1
        session=$(mktemp)
        git_fixture=$(mktemp -d)
        override=/run/systemd/system/pxe-tools-worker.service.d/90-git-fixture.conf
        server_pid=
        client=(curl -ksS --max-time 8 --cookie "$session")
        post=(-H "Origin: $origin" -o /dev/null -w '%{http_code} %{redirect_url}')
        db=(sqlite3 -batch /var/lib/pxe-tools/pxe-tools.sqlite)
        cleanup_onboarding() {
            if [[ -n "$server_pid" ]]; then kill "$server_pid" 2>/dev/null || true; fi
            rm -f "$session" "$override"
            rm -rf "$git_fixture"
            systemctl daemon-reload
            systemctl start pxe-tools-worker.service
        }
        systemctl stop pxe-tools-worker.service
        trap cleanup_onboarding EXIT
        trap 'printf "APT onboarding failed at line %s\n" "$LINENO" >&2' ERR
        test "$("${client[@]}" "${post[@]}" --cookie-jar "$session" \
            -d 'username=setup-fixture&password=fixture-only-password' "$origin/login")" = "303 $origin/init/network"
        ip addr add 203.0.113.1/24 dev eth0
        setup_scope='role=proxy&network_address_0=eth0%7C203.0.113.1&custom_client_subnet=yes&pxe_subnet=203.0.113.0%2F25&dhcp_proxy_cidr=203.0.113.0%2F26'
        test "$("${client[@]}" "${post[@]}" -d "$setup_scope" "$origin/init/network")" = "303 $origin/init/options"
        test "$("${db[@]}" "SELECT json_extract(value,'$.subnet'), json_extract(value,'$.proxy_subnet') FROM settings WHERE key='rust_wizard_network'")" = '203.0.113.0/24|'
        server_draft='role=server&network_address_0=eth0%7C203.0.113.1&dhcp_first=203.0.113.100&dhcp_last=203.0.113.120&dhcp_confirm=yes'
        test "$("${client[@]}" "${post[@]}" -d "$server_draft" "$origin/init/network")" = "303 $origin/init/options"
        test "$("${client[@]}" "${post[@]}" "$origin/init/done")" = "302 $origin/init/options"
        test -z "$("${db[@]}" "SELECT value FROM settings WHERE key='rust_wizard_options'")"
        page=$("${client[@]}" -f "$origin/init/options")
        [[ "$page" == *"Étape 4 sur 5"* && "$page" == *'name="skip_options" value="yes"'* ]]
        test "$("${client[@]}" "${post[@]}" -d 'skip_options=yes&directory=%2Fetc&git=on' "$origin/init/options")" = "303 $origin/init/done"
        test "$("${db[@]}" "SELECT json_extract(value,'$.directory'), json_extract(value,'$.git') FROM settings WHERE key='rust_wizard_options'")" = '|0'
        review=$("${client[@]}" -f "$origin/init/done")
        [[ "$review" == *"Étape 5 sur 5"* && "$review" == *"203.0.113.100 à 203.0.113.120"* ]]
        test "$("${db[@]}" "SELECT value FROM settings WHERE key='pxe_enabled'")" = off
        test -z "$(ss -Hlun '( sport = :67 )')"
        if [[ "$PXE_CAPTURE_ONBOARDING" == 1 ]]; then
            "${client[@]}" -f "$origin/init/network" > /var/tmp/pxe-onboarding-pages/network-server.html
        fi
        ip addr del 203.0.113.1/24 dev eth0
        test "$("${client[@]}" "${post[@]}" -d role=console "$origin/init/network")" = "303 $origin/init/options"
        saved_network=$("${client[@]}" -f "$origin/init/network")
        [[ "$saved_network" == *'name="role" value="console" checked'* ]]
        test "$("${client[@]}" "${post[@]}" -d skip_options=yes "$origin/init/options")" = "303 $origin/init/done"
        test "$(curl -ksS --max-time 8 -o /dev/null -w "%{http_code} %{redirect_url}" -H "Origin: $origin" \
            -d 'username=setup-fixture&password=fixture-only-password' "$origin/login")" = "303 $origin/init/done"
        review=$("${client[@]}" -f "$origin/init/done")
        [[ "$review" == *"Vérifier la configuration"* && "$review" != *'href="/init/network"'* && "$review" != *'href="/init/options"'* ]]
        page=$("${client[@]}" -f "$origin/init/options")
        if [[ "$PXE_CAPTURE_ONBOARDING" == 1 ]]; then
            printf '%s\n' "$saved_network" > /var/tmp/pxe-onboarding-pages/network-console.html
            printf '%s\n' "$review" > /var/tmp/pxe-onboarding-pages/review.html
            printf '%s\n' "$page" > /var/tmp/pxe-onboarding-pages/options.html
        fi
        [[ "$page" == *'name="ansible_action" value="activate"'* && "$page" != *'name="ansible"'* ]]
        [[ "$page" == *'placeholder="/var/lib/pxe-tools-http/media/inbox"'* ]]
        [[ "$page" != *'Voir les chemins par défaut'* && "$page" != *'Utiliser un autre volume'* ]]
        openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=127.0.0.1' \
            -addext 'subjectAltName=IP:127.0.0.1' -keyout "$git_fixture/key.pem" \
            -out "$git_fixture/cert.pem" 2>/dev/null
        python3 -B /var/tmp/pxe-git-fixture.py "$git_fixture" 127.0.0.1 \
            "$git_fixture/cert.pem" "$git_fixture/key.pem" > "$git_fixture/port" &
        server_pid=$!
        for _ in {1..50}; do
            [[ ! -s "$git_fixture/port" ]] || break
            sleep .1
        done
        read -r port < "$git_fixture/port"
        repository="https://127.0.0.1:$port/branches.git"
        mkdir -p "$(dirname "$override")"
        printf '[Service]\nEnvironment=GIT_SSL_CAINFO=%s/cert.pem\n' "$git_fixture" > "$override"
        probe_post=(-H "Origin: $origin" --data-urlencode "repo_url=$repository")
        result=$("${client[@]}" -f "${probe_post[@]}" -d git_probe_action=check "$origin/init/options")
        probe=$(python3 -c 'import json,sys; p=json.load(sys.stdin); assert p["state"]=="pending"; print(p["id"])' <<< "$result")
        systemctl daemon-reload
        systemctl start pxe-tools-worker.service
        for _ in {1..30}; do
            result=$("${client[@]}" -f "${probe_post[@]}" -d git_probe_action=status \
                --data-urlencode "git_probe=$probe" "$origin/init/options")
            state=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["state"])' <<< "$result")
            [[ "$state" == pending || "$state" == running ]] || break
            sleep 1
        done
        python3 -c 'import json,sys; p=json.load(sys.stdin); assert p["state"]=="ready",p; assert p["default_branch"]==p["inspected_branch"]=="stable"; assert p["profile_state"]=="found" and p["profiles"]==[{"name":"Debian du banc","path":".pxe-tools/repository.json"}],p' <<< "$result"
        test "$("${client[@]}" "${post[@]}" --data-urlencode "repo_url=$repository" \
            --data-urlencode "git_probe=$probe" -d git=on \
            "$origin/init/options")" = "303 $origin/init/done"
        page=$("${client[@]}" -f "$origin/init/options")
        [[ "$page" == *'<option value="stable" selected>stable</option>'* && "$page" == *'Profil « Debian du banc » détecté.'* ]]
        draft=$("${db[@]}" "SELECT json_extract(value,'$.branch','$.profile') FROM settings WHERE key='rust_wizard_options'")
        [[ "$draft" == '["stable",".pxe-tools/repository.json"]' ]]
        printf '%s\n' 'Packaged systemd worker verified automatic branch and PXE profile selection over HTTPS.'
        systemctl stop pxe-tools-worker.service
        test -z "$("${db[@]}" "SELECT value FROM settings WHERE key='apt_console_update'")"
        requested=$("${client[@]}" -f -H "Origin: $origin" -d ansible_action=activate "$origin/init/options")
        [[ "$requested" == *'Installation demandée'* && "$requested" == *'Options facultatives'* ]]
        queue=$("${db[@]}" "SELECT value FROM settings WHERE key='apt_console_update'")
        test "$("${db[@]}" "SELECT json_extract(value,'$.phase','$.install_module','$.activate_module') FROM settings WHERE key='apt_console_update'")" = '["install_queued",true,true]'
        test "$("${db[@]}" "SELECT value FROM settings WHERE key='wizard_completed'")" != 1
        "${client[@]}" -f -H "Origin: $origin" -d ansible_action=activate "$origin/init/options" >/dev/null
        test "$("${db[@]}" "SELECT value FROM settings WHERE key='apt_console_update'")" = "$queue"
        test "$("${client[@]}" "${post[@]}" -d '' "$origin/init/options")" = "303 $origin/init/done"
        plan=$("${db[@]}" "SELECT value FROM settings WHERE key='rust_wizard_network'")
        options=$("${db[@]}" "SELECT value FROM settings WHERE key='rust_wizard_options'")
        test "$("${client[@]}" "${post[@]}" --data-urlencode "plan=$plan" --data-urlencode "options=$options" \
            -d confirmation=yes "$origin/init/complete")" = "303 $origin/settings/updates"
        test "$("${db[@]}" "SELECT json_extract(value,'$.phase','$.install_module','$.activate_module') FROM settings WHERE key='apt_console_update'")" = '["install_queued",true,true]'
        test "$("${db[@]}" "SELECT value FROM settings WHERE key='ansible_enabled'")" = off
        overview=$("${client[@]}" -f "$origin/overview?setup=complete")
        [[ "$overview" == *"Premiers pas"* && "$overview" == *"Le démarrage par le réseau reste désactivé."* ]]
        if [[ "$PXE_CAPTURE_ONBOARDING" == 1 ]]; then
            printf '%s\n' "$overview" > /var/tmp/pxe-onboarding-pages/overview.html
        fi
        # Reset the queue for the independent package installation test below.
        "${db[@]}" "DELETE FROM settings WHERE key='apt_console_update'"
ANSIBLE_ONBOARDING
    # Exercise the web updater with a signed package that pulls a new system dependency.
    docker exec -e DEBIAN_FRONTEND=noninteractive "$container" \
        apt-get install -y --no-install-recommends apt-utils gnupg
    if [[ -n "${PXE_GUIDED_ANSIBLE_DEB:-}" ]]; then
        docker cp "$PXE_GUIDED_ANSIBLE_DEB" "$container:/var/tmp/pxe-tools-ansible.deb"
    fi
    docker cp tests/integration/test_apt_console_update.py "$container:/var/tmp/test_apt_console_update.py"
    docker exec "$container" python3 /var/tmp/test_apt_console_update.py "${PXE_TEST_APT_VERSION:-0.1.0~guided1}"
    docker exec "$container" bash -ec '
        source /etc/os-release
        system_name="$PRETTY_NAME"
        if [[ "$ID" == debian ]]; then system_name="Debian $(cat /etc/debian_version)"; fi
        page=$(curl -kfsS --max-time 8 --user setup-fixture:fixture-only-password https://127.0.0.1/settings/updates)
        [[ "$page" == *"Système du serveur"* && "$page" == *"data-update-system-name>$system_name<"* ]]
        [[ "$page" == *"data-update-system-packages"* && "$page" == *"data-update-system-name"* ]]
    '
    docker cp tests/integration/fixtures/dhcp_client.py "$container:/var/tmp/pxe-dhcp-client.py"
    docker exec -i -e "PXE_CAPTURE_ONBOARDING=$capture_views" "$container" \
        bash -s -- /var/tmp/pxe-dhcp-client.py < tests/integration/test_native_dhcp_server.sh
    docker exec -i "$container" bash -es <<'NETWORK_GUEST'
        set -euo pipefail
        systemctl stop pxe-tools-worker.service
        config=/etc/pxe-tools/db.conf
        db=/var/lib/pxe-tools/pxe-tools.sqlite
        binary=/usr/lib/pxe-tools/pxe-tools-server
        ip addr add 198.51.100.43/24 dev eth0
        runuser -u www-data -- sqlite3 "$db" <<'SQL'
INSERT OR REPLACE INTO settings(key,value) VALUES
    ('pxe_enabled','on'),('pxe_interface','eth0'),('pxe_ip','192.0.2.42'),
    ('pxe_subnet','192.0.2.0/24'),('dhcp_proxy_enabled','on'),
    ('dhcp_proxy_network','192.0.2.0'),('dhcp_proxy_netmask','255.255.255.0');
SQL
        test "$(runuser -u www-data -- "$binary" --refresh-pxe-address "$config")" = suspended
        ip addr add 192.0.2.43/24 dev eth0
        test "$(runuser -u www-data -- "$binary" --refresh-pxe-address "$config")" = 192.0.2.43
        test "$(runuser -u www-data -- "$binary" --refresh-pxe-address "$config")" = 192.0.2.43
        test -z "$("$binary" --active-pxe-address "$config")"
        if runuser -u www-data -- "$binary" --finish-pxe-address "$config" 192.0.2.42; then
            exit 1
        fi
        # At startup this acknowledgement follows GRUB and template rendering.
        runuser -u www-data -- "$binary" --finish-pxe-address "$config" 192.0.2.43
        test "$("$binary" --active-pxe-address "$config")" = 192.0.2.43
        test "$(runuser -u www-data -- "$binary" --refresh-pxe-address "$config")" = unchanged
        ip addr del 192.0.2.43/24 dev eth0
        ip addr add 192.0.2.44/24 dev eth0
        ip addr add 192.0.2.45/24 dev eth0
        test "$(runuser -u www-data -- "$binary" --refresh-pxe-address "$config")" = suspended
        systemctl restart pxe-tools-pxe-http.service
        curl -fsS --max-time 5 --cacert /run/pxe-tools-guided/cert.pem https://127.0.0.1/healthz >/dev/null
        overview=$(curl -kfsS --max-time 5 --user setup-fixture:fixture-only-password https://127.0.0.1/overview)
        [[ "$overview" == *"Démarrage PXE suspendu"* ]]
        test -z "$("$binary" --active-pxe-address "$config")"
        test -z "$(ss -Hlun '( sport = :67 or sport = :4011 )')"
        printf 'PXE renewed its address and left the console accessible with an ambiguous IPv4.\n'
NETWORK_GUEST
fi
docker exec -i "$container" bash -es -- "$variant" <<'CONSOLE_GUEST'
    set -euo pipefail
    variant=$1
    route=/settings/console
    origin=https://127.0.0.1
    trial=https://127.0.0.1:8443
    selected=https://127.0.0.1:9443
    client=(curl -ksS --max-time 5 --user setup-fixture:fixture-only-password)
    status=(-o /dev/null -w '%{http_code}')
    binary=/usr/lib/pxe-tools/pxe-tools-server
    config=/etc/pxe-tools/db.conf

    post() {
        "${client[@]}" "${status[@]}" -H "Origin: $1" -d "$3" "$2$route"
    }
    configured() {
        "$binary" --console-https-port "$config"
    }
    redirect() {
        curl -fsS --max-time 5 -o /dev/null -w '%{redirect_url}' http://127.0.0.1/
    }
    wait_closed() {
        for _ in {1..20}; do
            if [[ -z "$(ss -Hln "( sport = :$1 )")" ]]; then return 0; fi
            sleep .2
        done
        return 1
    }

    if [[ "$variant" == docker ]]; then
        storage_page=$("${client[@]}" -f "$origin/settings/images/storage")
        [[ "$storage_page" == *'placeholder="/srv/http/media/inbox"'* ]]
        [[ "$storage_page" != *'Utiliser un autre volume'* ]]
    fi
    test "$(curl -ksS --max-time 5 "${status[@]}" "$origin$route")" = 401
    test "$(post "$origin" "$origin" port=80)" = 422
    occupied=$(mktemp)
    python3 -u - "$occupied" <<'PY' &
import socket
import sys
import time
from pathlib import Path

with socket.socket() as server:
    server.bind(('127.0.0.1', 0))
    server.listen()
    Path(sys.argv[1]).write_text(str(server.getsockname()[1]))
    time.sleep(30)
PY
    occupant=$!
    trap 'kill "$occupant" 2>/dev/null || true; rm -f -- "$occupied"' EXIT
    for _ in {1..30}; do
        if [[ -s "$occupied" ]]; then break; fi
        sleep .1
    done
    test "$(post "$origin" "$origin" "port=$(<"$occupied")")" = 409
    kill "$occupant"
    wait "$occupant" 2>/dev/null || true
    rm -f -- "$occupied"
    trap - EXIT

    test "$(post "$origin" "$origin" port=8443)" = 303
    test "$(configured)" = 443
    pending=$("${client[@]}" -f "$origin$route")
    [[ "$pending" == *"$trial$route"* ]]
    token=$(sed -nE 's/.*name="cancel" value="([a-f0-9]{32})".*/\1/p' <<< "$pending")
    [[ "$token" =~ ^[a-f0-9]{32}$ ]]
    test "$(post "$origin" "$origin" "confirm=$token")" = 403
    test "$(post "$origin" "$trial" "confirm=$token")" = 403
    test "$(post "$origin" "$origin" port=9443)" = 409
    test "$(redirect)" = "$origin/admin/"
    if [[ "$variant" == docker && "$(uname -m)" == x86_64 ]]; then
        # Verify timer cleanup even with no browser request on the new port.
        sleep 122
    else
        test "$(post "$origin" "$origin" "cancel=$token")" = 303
    fi
    wait_closed 8443
    test "$(configured)" = 443
    "${client[@]}" -f "$origin$route" >/dev/null

    test "$(post "$origin" "$origin" port=9443)" = 303
    cookie=$(mktemp)
    trap 'rm -f -- "$cookie"' EXIT
    browser=(curl -ksS --max-time 5 -H 'Accept: text/html')
    test "$("${browser[@]}" "${status[@]}" -c "$cookie" -H "Origin: $origin" \
        -d "username=setup-fixture&password=fixture-only-password" "$origin/login")" = 303
    proof=$("${browser[@]}" -f -b "$cookie" "$selected$route")
    token=$(sed -nE 's/.*name="confirm" value="([a-f0-9]{32})".*/\1/p' <<< "$proof")
    [[ "$token" =~ ^[a-f0-9]{32}$ ]]
    test "$("${browser[@]}" "${status[@]}" -b "$cookie" -H "Origin: $selected" \
        -d "confirm=$token" "$selected$route")" = 303
    test "$(configured)" = 9443
    test "$(redirect)" = "$selected/admin/"
    test "$(curl -fsS --max-time 5 http://127.0.0.1/healthz)" = ok
    "${client[@]}" -f "$selected/admin/inventaire" >/dev/null
    wait_closed 443
    if [[ "$variant" == apt ]]; then
        systemctl restart pxe-tools-pxe-http.service
        "${client[@]}" -f "$selected$route" >/dev/null
        if pxe-tools web-port 8444; then exit 1; fi
        systemctl stop pxe-tools-pxe-http.service
        pxe-tools web-port 8444
        systemctl start pxe-tools-pxe-http.service
        "${client[@]}" -f "https://127.0.0.1:8444$route" >/dev/null
        output=$(pxe-tools setup)
        [[ "$output" == *":8444/admin/"* ]]
    fi
CONSOLE_GUEST
if [[ "$variant" == docker ]]; then
    docker restart "$container" >/dev/null
    for _ in {1..60}; do
        if docker exec "$container" /opt/pxe-tools/init/healthcheck.sh >/dev/null 2>&1; then break; fi
        sleep 1
    done
    docker exec "$container" /opt/pxe-tools/init/healthcheck.sh
    docker exec "$container" curl -kfsS --max-time 5 https://127.0.0.1:9443/healthz >/dev/null
fi
printf 'HTTPS port trial, confirmation and restart passed (%s)\n' "$variant"
docker exec -i "$container" bash -c 'cat > /tmp/pxe-catalog-curl' < tests/integration/fixtures/catalog_curl.py
docker exec -i "$container" bash -c 'cat > /tmp/pxe-catalog-gpgv' < tests/integration/fixtures/proxmox_catalog_tool.py
docker exec -i "$container" bash -c 'cat > /tmp/pxe-proxmox-release.gpg' < docker/pxe-tools/keyrings/pxe-proxmox-release.gpg
docker exec -i -e "PXE_CAPTURE_ONBOARDING=$capture_views" "$container" bash -es -- "$variant" <<'CATALOG_GUEST'
    set -euo pipefail
    umask 022
    trap 'printf "Images PXE fixture failed near line %s\n" "$LINENO" >&2' ERR
    capture_page() {
        if [[ "$PXE_CAPTURE_ONBOARDING" == 1 ]]; then
            printf '%s\n' "$2" > "/var/tmp/pxe-onboarding-pages/$1.html"
        fi
    }
    if [[ "$1" == apt ]]; then
        systemctl stop pxe-tools-worker.service
        http=/var/lib/pxe-tools-http
    else
        /command/s6-svc -d /run/service/worker
        http=/srv/http
    fi
    config=/etc/pxe-tools/db.conf
    database=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["path"])' "$config")
    port=$(/usr/lib/pxe-tools/pxe-tools-server --console-https-port "$config")
    origin="https://127.0.0.1:$port"
    client=(curl -kfsS --max-time 8 --user setup-fixture:fixture-only-password)
    route="$origin/settings/images"
    archive='https://cdimage.debian.org/cdimage/archive/13.7.0/amd64/iso-cd/debian-13.7.0-amd64-netinst.iso'
    # The APT guest mounts /tmp with noexec. Keep the executable on its root filesystem.
    fixture=$(mktemp -d /var/tmp/pxe-catalog.XXXXXXXX)
    trap 'rm -rf -- "$fixture"' EXIT
    install -m 0755 /tmp/pxe-catalog-curl "$fixture/curl"
    install -m 0755 /tmp/pxe-catalog-gpgv "$fixture/gpgv"
    install -m 0644 /tmp/pxe-proxmox-release.gpg "$fixture/pxe-proxmox-release.gpg"
    test "$("$fixture/curl" https://deb.debian.org/debian/dists/trixie/Release)" = 'Version: 13.8'
    PXE_TEST_PROXMOX_CATALOG="$fixture" PATH="$fixture:$PATH" \
        /usr/lib/pxe-tools/pxe-tools-server --refresh-catalog "$config"
    test "$(sqlite3 "$database" "SELECT group_concat(distro, ' ') FROM (
      SELECT DISTINCT distro FROM catalog_entries ORDER BY distro
    )")" = 'almalinux centos debian fedora opensuse oracle rocky ubuntu xcp-ng'
    test "$(sqlite3 "$database" "SELECT group_concat(arch) FROM catalog_entries
      WHERE distro='debian' AND version_full='14-testing' AND codename='forky' AND channel='testing'")" = amd64
    test "$(sqlite3 "$database" "SELECT group_concat(arch) FROM catalog_entries
      WHERE distro='fedora' AND version_full='46' AND channel='stable'")" = amd64
    test "$(sqlite3 "$database" "SELECT count(*) FROM catalog_entries
      WHERE distro='fedora' AND version_full='43' AND channel='oldstable'")" = 2
    test "$(sqlite3 "$database" "SELECT group_concat(version_full || ':' || arch, ',') FROM (
      SELECT version_full, arch FROM catalog_entries WHERE distro='ubuntu'
      AND version_full IN ('24.04.6','24.04.7','24.04.10') ORDER BY CAST(substr(version_full,7) AS INTEGER)
    )")" = '24.04.6:amd64,24.04.7:arm64,24.04.10:amd64'
    entry=$(sqlite3 "$database" "SELECT id FROM catalog_entries
      WHERE distro='debian' AND version_full='13.7.0' AND arch='amd64' AND iso_url='$archive'")
    [[ "$entry" =~ ^[0-9]+$ ]]
    catalog=$("${client[@]}" "$route/add")
    [[ "$catalog" == *'13.7.0 <small>Archive</small>'* ]]
    [[ "$catalog" == *'Debian 14 · forky<span class="status-badge status-badge--active">Testing</span>'* ]]
    [[ "$catalog" == *'Debian 13 · trixie<span class="status-badge status-badge--success">Stable</span>'* ]]
    [[ "$catalog" == *'Debian 12 · bookworm<span class="status-badge status-badge--neutral">Oldstable</span>'* ]]
    [[ "$catalog" == *'13.8.0<span class="status-badge status-badge--active">Dernière version</span>'* ]]
    [[ "$catalog" == *'24.04.10 <small>Archive</small>'*'24.04.7</th>'* ]]
    [[ "$catalog" == *'14-testing</th>'* && "$catalog" != *'14-testing <small>Archive</small>'* ]]
    [[ "$catalog" == *"form=\"catalog-selection\" name=\"image\" value=\"$entry\""* ]]
    for tab in windows proxmox rhel9; do
        [[ "$catalog" == *"role=\"tab\" id=\"catalog-tab-$tab\" aria-controls=\"catalog-panel-$tab\""* ]]
    done
    windows_catalog=${catalog#*'id="catalog-panel-windows"'}
    windows_catalog=${windows_catalog%%'</section>'*}
    [[ "$windows_catalog" == *'data-catalog-versions="windows"'* && "$windows_catalog" == *'Non proposée'* ]]
    [[ "$windows_catalog" == *'value="windows-evaluation:2025"'* && "$windows_catalog" == *'value="windows-evaluation:2022"'* ]]
    [[ "$windows_catalog" == *'Windows 10'*'11'* && "$windows_catalog" == *'href="/settings/images/media?kind=windows-iso"'* ]]
    [[ "$windows_catalog" != *'name="language"'* ]]
    [[ "$catalog" == *'id="catalog-panel-proxmox"'*'data-catalog-versions="proxmox"'*'value="proxmox:9.3-1/amd64"'*'value="proxmox:9.3-1/arm64"'*'id="catalog-panel-rhel9"'* ]]
    rhel_catalog=${catalog#*'id="catalog-panel-rhel9"'}
    rhel_catalog=${rhel_catalog%%'</section>'*}
    [[ "$rhel_catalog" == *'data-catalog-versions="rhel9"'* ]]
    [[ "$rhel_catalog" == *'data-catalog-entry="rhel9:9.9-amd64"'*'15,1 Go'*'value="rhel9:9.9-amd64"'* ]]
    [[ "$rhel_catalog" == *'data-catalog-entry="rhel9:9.9-arm64"'*'12,98 Go'*'value="rhel9:9.9-arm64"'* ]]
    [[ "$catalog" != *'id="rhel-token"'* ]]
    windows_sources=$("${client[@]}" "$route/media?kind=windows-iso")
    [[ "$windows_sources" == *'class="panel panel--form windows-source-panel"'*'source=microsoft"'*'source=computer"'*'source=server"'* &&
       "$windows_sources" != *'<input id="upload-file"'* ]]
    capture_page windows-source "$windows_sources"
    windows_form=$("${client[@]}" "$route/media?kind=windows-iso&source=computer")
    [[ "$windows_form" == *'type="file" accept=".iso"'*'data-media-upload-transfer'* && "$windows_form" != *'DVD Red Hat'* ]]
    microsoft_form=$("${client[@]}" "$route/media?kind=windows-iso&source=microsoft")
    [[ "$microsoft_form" == *'Lien direct de l’ISO Windows x64'*'type="url"'* &&
       "$microsoft_form" != *'<input id="upload-file"'* ]]
    evaluation_form=$("${client[@]}" -H "Origin: $origin" \
        --data 'image=windows-evaluation:2025&image=windows-evaluation:2022' "$route/add")
    [[ "$evaluation_form" == *'Préparer Windows Server'* && "$evaluation_form" == *'name="version" value="2025"'* &&
       "$evaluation_form" == *'name="version" value="2022"'* && "$evaluation_form" == *'name="language"'* &&
       "$evaluation_form" == *'180&nbsp;jours'* &&
       "$evaluation_form" != *'name="language"'*'name="language"'* &&
       "$evaluation_form" != *'name="source"'* && "$evaluation_form" != *'name="sha256"'* ]]
    winpe_form=$("${client[@]}" "$route/media?kind=winpe")
    [[ "$winpe_form" == *'type="file" accept=".zip"'* && "$winpe_form" != *'name="source"'* ]]
    post=(-o /dev/null -w '%{http_code}' -H "Origin: $origin")
    upload="$origin/api/media/upload?kind=windows-iso&sha256=$(printf '%064d' 0)"
    status=$(curl -ksS --max-time 8 --user setup-fixture:fixture-only-password "${post[@]}" \
        -H 'Content-Type: application/octet-stream' --data-binary 'wrong checksum' "$upload")
    test "$status" = 422
    test -z "$(find "$(dirname "$database")/media-uploads" -type f -print -quit)"

    # This file has a verified digest, but its format is intentionally invalid.
    # The worker must identify the failed stage and retain a safe diagnostic.
    install -d -m 0700 "$http/media/inbox"
    broken_iso="$http/media/inbox/windows-fixture.iso"
    printf 'synthetic data, no ISO filesystem\n' > "$broken_iso"
    windows_sha=$(sha256sum "$broken_iso" | cut -d ' ' -f 1)
    test "$("${client[@]}" "${post[@]}" --data "kind=windows-iso&source=windows-fixture.iso&sha256=$windows_sha" \
      "$route/media?kind=windows-iso&source=server")" = 303
    windows_job=$(sqlite3 "$database" "SELECT MAX(id) FROM init_jobs WHERE job_type='media:prepare'")
    queued_windows=$("${client[@]}" "$origin/jobs/$windows_job")
    [[ "$queued_windows" == *'Toutes les tâches'*'<h1>Préparation de Windows</h1>'*'ISO Windows'*'Tâche ajoutée à la file'* &&
       "$queued_windows" != *'<section class="job-list"'* ]]
    [[ "$queued_windows" == *'href="#job-journal"'*'class="windows-task-panel"'*'data-live-part="journal"'* ]]
    HTTP_ROOT="$http" /usr/lib/pxe-tools/pxe-tools-server \
      --run-media-import "$database" "$windows_job" /opt/pxe-tools/scripts
    test "$(sqlite3 "$database" "SELECT status||':'||progress_percent FROM init_jobs WHERE id=$windows_job")" = failed:90
    failed_windows=$("${client[@]}" "$origin/jobs/$windows_job/poll")
    [[ "$failed_windows" == *'Extraction de l’ISO Windows'*'data-stage="failed"'*'Journal de la préparation'*'Échec · Extraction de l’ISO Windows'* ]]
    sqlite3 "$database" "DELETE FROM init_jobs WHERE id=$windows_job;
        DELETE FROM settings WHERE key IN ('windows_media_job_$windows_job','media_import_request_$windows_job')"
    rm -- "$broken_iso"

    # Transfer telemetry is optional for historical tasks and a total can be absent.
    transfer_job=$(sqlite3 "$database" "INSERT INTO init_jobs(job_type,status,progress_percent,message,log)
        VALUES('media:prepare','running',40,'Téléchargement de l’ISO Windows',
            '14:05:01 UTC · Tâche ajoutée à la file' || char(10) || '14:05:02 UTC · Téléchargement de l’ISO Windows') RETURNING id")
    sqlite3 "$database" "INSERT INTO settings(key,value) VALUES ('windows_media_job_$transfer_job',
        '{\"kind\":\"windows-iso\",\"source\":\"Microsoft\",\"transfer\":{\"received\":1073741824,\"total\":4294967296}}')"
    transfer_page=$("${client[@]}" "$origin/jobs/$transfer_job?from=images")
    [[ "$transfer_page" == *'href="/settings/images?view=transfers"'*'1,00 Gio reçus sur 4,00 Gio'*'<strong>25 %</strong>'*'value="25"'* ]]
    capture_page windows-progress "$transfer_page"
    media_transfers=$("${client[@]}" "$route?view=transfers")
    [[ "$media_transfers" == *'1,00 Gio reçus sur 4,00 Gio'*'href="/jobs/'"$transfer_job"'?from=images"'* && "$media_transfers" != *'id="managed-images"'* ]]
    capture_page images-transfers "$media_transfers"
    sqlite3 "$database" "UPDATE settings SET value=json_set(value,'$.transfer.total',NULL)
        WHERE key='windows_media_job_$transfer_job'"
    unknown_transfer=$("${client[@]}" "$origin/jobs/$transfer_job/poll")
    [[ "$unknown_transfer" == *'1,00 Gio reçus · total inconnu'*'aria-label="Téléchargement de l’ISO" max="100"></progress>'* ]]
    sqlite3 "$database" "UPDATE init_jobs SET status='failed',progress_percent=90,
        message='Espace insuffisant pour extraire l’image Windows.',
        log=log || char(10) || '14:05:04 UTC · Échec · Espace insuffisant pour extraire l’image Windows.' WHERE id=$transfer_job"
    storage_failure=$("${client[@]}" "$origin/jobs/$transfer_job/poll")
    [[ "$storage_failure" == *'Voir le stockage PXE'* && "$storage_failure" != *'Vérifier ou remplacer le lien'* ]]
    if [[ "$PXE_CAPTURE_ONBOARDING" == 1 ]]; then
        capture_page windows-failure "$("${client[@]}" "$origin/jobs/$transfer_job?from=images")"
    fi
    sqlite3 "$database" "DELETE FROM init_jobs WHERE id=$transfer_job;
        DELETE FROM settings WHERE key='windows_media_job_$transfer_job'"

    ready_windows="$http/media/windows/$windows_sha"
    install -d -m 0755 "$ready_windows"
    for file in install.wim boot.wim wimboot; do printf 'win' > "$ready_windows/$file"; done
    cat > "$ready_windows/media.json" <<WINDOWS_MEDIA
{"iso_sha256":"$windows_sha","arch":"amd64","editions":[{"index":1,"id":"Professional","label":"Windows 11 Pro de recette"}],
"install_image":"install.wim","install_sha256":"$windows_sha","install_size":3,
"boot_sha256":"$windows_sha","boot_size":3,"wimboot_size":3}
WINDOWS_MEDIA
    library=$("${client[@]}" "$route")
    [[ "$library" == *'ISO Windows x64'*'Prête pour PXE'*'Windows 11 Pro de recette'*'href="/presets/new/windows"'* ]]
    capture_page images-library "$library"
    [[ "$("${client[@]}" "$origin/presets/new/windows")" == *'Windows 11 Pro de recette'* ]]
    rm -- "$ready_windows/"{media.json,install.wim,boot.wim,wimboot}
    rmdir -- "$ready_windows"

    test "$("${client[@]}" "${post[@]}" --data "image=$entry" "$route/add")" = 303
    queued=$(sqlite3 "$database" "SELECT extract_method||'|'||iso_url||'|'||status
      FROM os_images WHERE distro='debian' AND version_full='13.7.0' AND arch='amd64'")
    test "$queued" = "iso_extract|$archive|pending"
    queued_id=$(sqlite3 "$database" "SELECT id FROM os_images
      WHERE distro='debian' AND version_full='13.7.0' AND arch='amd64'")
    image_page=$("${client[@]}" "$route")
    [[ "$image_page" == *'href="/settings/images/add"'* && "$image_page" != *'<table class="catalog-versions"'* ]]
    [[ "$image_page" == *'aria-current="page">Mes images'* && "$image_page" != *"data-image-id=\"$queued_id\""* ]]
    transfers_page=$("${client[@]}" "$route?view=transfers")
    [[ "$transfers_page" == *"data-image-id=\"$queued_id\" data-state=\"pending\" data-image-group=\"downloads\""* ]]
    [[ "$("${client[@]}" "$route/add")" == *"data-catalog-entry=\"$entry\" data-catalog-state=\"pending\""* ]]
    test "$("${client[@]}" "${post[@]}" --data '' "$route/refresh")" = 303
    pending=$("${client[@]}" "$route/refresh-button")
    [[ "$pending" == *'data-catalog-refresh="pending"'* ]]
    sqlite3 "$database" "UPDATE init_jobs SET status='running',progress_percent=42
      WHERE job_type='bootstrap:refresh_catalog_v2' AND status='pending'"
    current=$("${client[@]}" "$route/refresh-button")
    [[ "$current" == *'data-catalog-refresh="running"'* && "$current" == *'<progress value="42"'* ]]
    sqlite3 "$database" "UPDATE init_jobs SET status='success',progress_percent=100
      WHERE job_type='bootstrap:refresh_catalog_v2' AND status='running'"
    finished=$("${client[@]}" "$route/refresh-button")
    [[ "$finished" == *'data-catalog-refresh="success"'* && "$finished" == *'Catalogue à jour'* ]]
    sqlite3 "$database" "DELETE FROM os_images WHERE distro='debian' AND version_full='13.7.0' AND arch='amd64';
      DELETE FROM catalog_entries WHERE id=$entry"
    base="$http/netboot/debian/13.8.0/amd64"
    replacement="$http/netboot/debian/12.15.0/amd64"
    for path in "$base" "$replacement"; do
        install -d -m 0755 "$path"
        printf 'fixture' >"$path/linux"
        printf 'fixture' >"$path/initrd.gz"
    done
    rescue=$(sqlite3 "$database" "INSERT INTO os_images
      (distro,version,version_full,codename,major,arch,extract_method,enabled,status)
      VALUES ('debian','13.8.0','13.8.0','trixie',13,'amd64','direct',1,'downloading') RETURNING id")
    in_progress=$("${client[@]}" "$origin/api/images-status?view=transfers")
    [[ "$in_progress" == *"data-image-id=\"$rescue\" data-state=\"downloading\" data-image-group=\"downloads\""* ]]
    catalogue_in_progress=$("${client[@]}" "$route/add")
    [[ "$catalogue_in_progress" == *'data-catalog-state="downloading"><span class="status-badge status-badge--active">Téléchargement en cours'* ]]
    sqlite3 "$database" "UPDATE os_images SET status='downloaded',progress_percent=100 WHERE id=$rescue"
    completed=$("${client[@]}" "$origin/api/images-status")
    [[ "$completed" == *"data-image-id=\"$rescue\" data-state=\"downloaded\" data-image-group=\"library\""* ]]
    protected=$("${client[@]}" "$route")
    [[ "$protected" == *"data-image-id=\"$rescue\" data-state=\"downloaded\" data-image-group=\"library\""* ]]
    ready=$("${client[@]}" "$route/add")
    [[ "$ready" == *'data-catalog-state="downloaded"><span class="status-badge status-badge--success">Téléchargée'* ]]
    [[ "$ready" != *'name="remove"'* ]]
    [[ "$protected" == *'Dernière image de découverte et de secours pour cette architecture'* ]]
    [[ "$protected" != *"action=\"/settings/images/$rescue\""* ]]
    reply=$("${client[@]}" --no-fail -w '\n%{http_code}' -H "Origin: $origin" \
      --data '_method=DELETE' "$route/$rescue")
    [[ "$reply" == *'Dernière image de découverte et de secours pour cette architecture'*$'\n409' ]]
    alpine_version=$(python3 -c 'import json; print(json.load(open("/opt/pxe-tools/scripts/alpine-release.json"))["version"])')
    alpine_tree="$http/netboot/alpine-service/$alpine_version"
    for arch in amd64 arm64; do
        install -d -m 0755 "$alpine_tree/$arch"
        for file in linux initrd.gz modloop service.apkovl.tar.gz; do
            printf 'fixture' >"$alpine_tree/$arch/$file"
        done
        # An image is only ready when its kernel carries the certificate of the current key.
        cat "$http/MOK.der" >>"$alpine_tree/$arch/linux"
        (cd "$alpine_tree/$arch" && { printf '%s\n' "$alpine_version"
            sha256sum linux initrd.gz modloop service.apkovl.tar.gz; } >.alpine-ready)
    done
    [[ "$("${client[@]}" "$route")" != *"action=\"/settings/images/$rescue\""* ]]
    sqlite3 "$database" "INSERT INTO settings(key,value) VALUES('alpine_boot_menus_version','$alpine_version')"
    [[ "$("${client[@]}" "$route")" == *"action=\"/settings/images/$rescue\""* ]]
    if [[ "$1" == apt ]]; then
        # The unprivileged reservation receives the configured APT root in
        # PXE_HTTP_ROOT only. Never acknowledge staging in this probe.
        test "$("${client[@]}" "${post[@]}" --data '_method=DELETE' "$route/$rescue")" = 303
        deletion=$(sqlite3 "$database" "UPDATE init_jobs SET status='running'
            WHERE job_type='image:delete:$rescue' AND status='pending' RETURNING id")
        [[ "$deletion" =~ ^[1-9][0-9]*$ ]]
        reserve_cmd=(
            env -i LANG=C.UTF-8 "PXE_HTTP_ROOT=$http"
            /usr/bin/setpriv --reuid=www-data --regid=www-data --clear-groups --no-new-privs --
            /usr/lib/pxe-tools/pxe-tools-server --reserve-image-deletion "$rescue" "$deletion" "$database"
        )
        if reservation=$("${reserve_cmd[@]}" < /dev/null 2>"$fixture/reserve-error"); then
            echo 'Deletion reservation unexpectedly committed without staging' >&2
            exit 1
        fi
        [[ "$reservation" == READY ]] || { cat "$fixture/reserve-error" >&2; exit 1; }
        test "$(sqlite3 "$database" "SELECT status FROM os_images WHERE id=$rescue")" = downloaded
        sqlite3 "$database" "DELETE FROM init_jobs WHERE id=$deletion"
    fi
    sqlite3 "$database" "DELETE FROM settings WHERE key='alpine_boot_menus_version'"
    for arch in amd64 arm64; do
        rm -- "$alpine_tree/$arch/"{.alpine-ready,linux,initrd.gz,modloop,service.apkovl.tar.gz}
        rmdir -- "$alpine_tree/$arch"
    done
    rmdir -- "$alpine_tree" "$http/netboot/alpine-service"
    fallback=$(sqlite3 "$database" "INSERT INTO os_images
      (distro,version,version_full,codename,major,arch,extract_method,enabled,status)
      VALUES ('debian','12.15.0','12.15.0','bookworm',12,'amd64','direct',1,'downloaded') RETURNING id")
    [[ "$("${client[@]}" "$route")" == *"action=\"/settings/images/$rescue\""* ]]
    test "$("${client[@]}" "${post[@]}" --data '_method=DELETE' "$route/$rescue")" = 303
    sqlite3 "$database" "DELETE FROM init_jobs WHERE job_type='image:delete:$rescue';
      DELETE FROM os_images WHERE id IN ($rescue,$fallback)"
    for path in "$base" "$replacement"; do
        rm -- "$path/linux" "$path/initrd.gz"
        rmdir -- "$path"
    done
    printf 'Catalog tabs, refresh states and rescue protection passed (%s)\n' "$1"
CATALOG_GUEST
if [[ "$capture_views" == 1 ]]; then
    capture_onboarding "$address:8444"
fi
bash tests/integration/test_server_multinetwork.sh "$container" "$variant"
printf 'Fresh Rust distribution ready for setup over HTTPS (%s)\n' "$variant"
# Package qualification runs natively even on a runner which exposes KVM.
if [[ "$variant" == apt && "${PXE_TEST_ALPINE_KVM:-}" == 1 && "$(uname -m)" == x86_64 && -c /dev/kvm ]]; then
    docker exec -e DEBIAN_FRONTEND=noninteractive "$container" \
        apt-get install -y --no-install-recommends qemu-system-x86 ipxe-qemu
    docker exec -i -e PXE_DISPOSABLE_ALPINE_BOOT=1 "$container" bash -ec '
        set -a
        source /usr/lib/pxe-tools/native/default.env
        source /var/lib/pxe-tools-native/runtime.env
        set +a
        exec python3 -
    ' < tests/integration/test_alpine_service_boot.py
fi

if [[ "$variant" == apt ]]; then
    docker exec -i "$container" bash -es <<'DIRECT_APT_PURGE'
        set -euo pipefail
        wants=/etc/systemd/system/multi-user.target.wants
        systemctl enable pxe-tools.target pxe-tools-admin.target
        for unit in pxe-tools.target pxe-tools-admin.target; do
            test -L "$wants/$unit"
        done
        legacy=pxe-tools-rust-monitor.service
        ln -s "/usr/lib/systemd/system/$legacy" "$wants/$legacy"
        ln -s /var/tmp/other-test.service "$wants/other-test.service"
        packages=(twt-deploy)
        if [[ -f /var/tmp/pxe-tools-ansible.deb ]]; then
            packages+=(twt-deploy-ansible)
        fi
        # The optional module requires the worker to be stopped before dpkg removes it.
        systemctl stop pxe-tools-worker.service
        cat > /etc/systemd/system/pxe-tools-nfs.service <<'NFS_UNIT'
[Service]
Type=oneshot
ExecStart=/bin/sh -c "touch /run/pxe-nfs-test-started; exec sleep infinity"
ExecStopPost=/usr/bin/touch /run/pxe-nfs-test-stopped
NFS_UNIT
        systemctl daemon-reload
        systemctl start --no-block pxe-tools-nfs.service
        for _ in {1..50}; do
            if test -f /run/pxe-nfs-test-started; then break; fi
            sleep 0.1
        done
        test -f /run/pxe-nfs-test-started
        test "$(systemctl show -p ActiveState --value pxe-tools-nfs.service)" = activating
        DEBIAN_FRONTEND=noninteractive apt-get remove -y "${packages[@]}"
        test -f /run/pxe-nfs-test-stopped
        test "$(dpkg-query -W -f='${db:Status-Status}' twt-deploy)" = config-files
        test ! -L "$wants/$legacy"
        ln -s "/usr/lib/systemd/system/$legacy" "$wants/$legacy"
        DEBIAN_FRONTEND=noninteractive apt-get purge -y "${packages[@]}"
        test -z "$(dpkg --audit)"
        test ! -L "$wants/$legacy"
        for unit in pxe-tools.target pxe-tools-admin.target; do
            test ! -L "$wants/$unit"
        done
        test "$(readlink "$wants/other-test.service")" = /var/tmp/other-test.service
        test -s /var/lib/pxe-tools/pxe-tools.sqlite

        # Run the same maintainer script against an offline root, including
        # a historical relative link and an administrator's replacement.
        fixture=$(mktemp -d)
        dpkg-deb --control /var/tmp/pxe-tools.deb "$fixture/control"
        offline="$fixture/root$wants"
        mkdir -p "$offline"
        ln -s ../../../../lib/systemd/system/pxe-tools.target "$offline/pxe-tools.target"
        ln -s /etc/systemd/system/custom-admin.target "$offline/pxe-tools-admin.target"
        DPKG_ROOT="$fixture/root" bash "$fixture/control/postrm" purge
        test ! -L "$offline/pxe-tools.target"
        test "$(readlink "$offline/pxe-tools-admin.target")" = /etc/systemd/system/custom-admin.target
        printf 'Direct APT purge removed the PXE activation links and preserved instance data.\n'
DIRECT_APT_PURGE
    docker rm -fv "$container" >/dev/null
    start_apt_container "$container"
    docker exec -i -e DEBIAN_FRONTEND=noninteractive "$container" bash -es <<'WELCOME_APT'
        apt-get update -qq
        apt-get install -y --no-install-recommends /var/tmp/pxe-tools.deb /var/tmp/pxe-keyring.deb apt-utils gnupg
        systemctl is-active --quiet pxe-tools-pxe-http.service
WELCOME_APT
    docker cp tests/integration/test_apt_console_update.py "$container:/var/tmp/test_apt_console_update.py"
    docker exec "$container" python3 -B /var/tmp/test_apt_console_update.py \
        "${PXE_TEST_APT_VERSION:-0.1.0~guided1}" --welcome
fi
