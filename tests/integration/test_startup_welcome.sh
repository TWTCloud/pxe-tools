#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Exercise the packaged welcome flow with a disposable version probe.
set -Eeuo pipefail
[[ -f /.dockerenv && $(hostname -s) == pxe-console-fixture && ! -e /etc/pxe-tools/db.conf ]]

origin=https://127.0.0.1
unit=pxe-tools-pxe-http.service
probe=/usr/lib/pxe-tools/native/apt-console-update.py
fixture=$(mktemp -d /var/lib/pxe-tools/welcome-test.XXXXXXXX)
chmod 755 "$fixture"
cp -p "$probe" "$fixture/original"
trap 'cp -p "$fixture/original" "$probe"; rm -rf -- "$fixture"; systemctl restart "$unit"' EXIT
trap 'printf "Welcome fixture failed at line %s\n" "$LINENO" >&2' ERR

cat > "$probe" <<PY
import json
from pathlib import Path
import sys
import time

assert sys.argv[1:] == ["--probe-available"]
state_file = Path("$fixture/state")
state = state_file.read_text().strip()
while state == "pending":
    time.sleep(.1)
    state = state_file.read_text().strip()
if state == "offline":
    raise SystemExit(1)
assert state in ("current", "available")
print(json.dumps({
    "installed": "0.1.0~beta65",
    "candidate": "0.1.0~beta66" if state == "available" else None,
}))
PY

client=(curl -kfsS --max-time 5)
status_endpoint="$origin/init/update-status"
retry_endpoint="$origin/init/update-retry"
pages=/var/tmp/pxe-onboarding-pages
capture() {
    if [[ "${PXE_CAPTURE_ONBOARDING:-0}" == 1 ]]; then
        mkdir -p "$pages"
        printf '%s\n' "$2" > "$pages/welcome-$1.html"
    fi
}
wait_for_result() {
    local marker="$1" result
    for _ in {1..50}; do
        result=$("${client[@]}" "$status_endpoint")
        if [[ "$result" == *"$marker"* ]]; then return; fi
        sleep .1
    done
    printf 'Expected result %s, received %s\n' "$marker" "$result" >&2
    return 1
}
set_state() {
    printf '%s\n' "$1" > "$fixture/next"
    chmod 644 "$fixture/next"
    mv "$fixture/next" "$fixture/state"
}

set_state pending
systemctl restart "$unit"
welcome=$("${client[@]}" "$origin/init/welcome")
test "$("${client[@]}" -o /dev/null -w '%{http_code}' "$status_endpoint")" = 202
[[ "$welcome" == *"Bienvenue dans PXE Tools"* && "$welcome" != *'name="code"'* ]]
capture checking "$welcome"
if [[ "${PXE_CAPTURE_ONBOARDING:-0}" == 1 ]]; then
    "${client[@]}" "$status_endpoint" > "$pages/welcome-pending-fragment.html"
fi

set_state offline
wait_for_result 'Vérification indisponible'
result=$("${client[@]}" "$status_endpoint")
[[ "$result" == *'Réessayer'* && "$result" == *'Passer'* && "$result" != *'Commencer'* ]]
capture unavailable "$("${client[@]}" "$origin/init/welcome")"
test "$(curl -ksS --max-time 5 -o /dev/null -w '%{http_code}' \
    -H 'Origin: https://outside.example' -X POST "$retry_endpoint")" = 403
test "$(curl -ksS --max-time 5 -o /dev/null -w '%{http_code}' "$retry_endpoint")" = 405

set_state available
test "$("${client[@]}" -o /dev/null -w '%{http_code} %{redirect_url}' \
    -H "Origin: $origin" -X POST "$retry_endpoint")" = "303 $origin/init/welcome"
wait_for_result 'Mise à jour disponible'
result=$("${client[@]}" "$status_endpoint")
[[ "$result" == *'Mettre à jour'* && "$result" == *'Passer'* && "$result" == *'0.1.0~beta66'* ]]
[[ "$result" == *'sudo apt install --only-upgrade pxe-tools'* && "$result" != *'Commencer'* ]]
capture available "$("${client[@]}" "$origin/init/welcome")"

set_state current
systemctl restart "$unit"
"${client[@]}" "$origin/init/welcome" >/dev/null
wait_for_result 'PXE Tools est à jour.'
result=$("${client[@]}" "$status_endpoint")
[[ "$result" == *'Commencer'* && "$result" != *'Passer'* && "$result" != *'Mettre à jour'* ]]
capture current "$("${client[@]}" "$origin/init/welcome")"
code_page=$("${client[@]}" "$origin/init/code")
[[ "$code_page" == *'name="code"'* && "$code_page" != *'data-startup-update'* ]]
test ! -e /etc/pxe-tools/db.conf
printf '%s\n' 'Verified packaged welcome, version check, offline retry, upgrade guidance and separate setup code.'
