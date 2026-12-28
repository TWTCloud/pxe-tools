#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Sign a DNF repository with a throwaway key, install and upgrade from it on
# Enterprise Linux 10, and refuse every altered copy. Needs Docker and gpg.
# Services are covered by test_el10_package.sh: this container has no systemd.
# Usage: test_el10_repository.sh DIRECTORY, holding both architectures of
# versions 0.0.1~ci1 and 0.0.1~ci2.
set -euo pipefail
packages=$(realpath "${1:?package directory}")
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
name="pxe-el10-repository-$$"
cleanup() {
    docker rm -fv "$name-client" "$name-server" >/dev/null 2>&1 || true
    docker network rm "$name" >/dev/null 2>&1 || true
    docker image rm "$name-tools" "$name-client" >/dev/null 2>&1 || true
    gpgconf --homedir "$work/gnupg" --kill gpg-agent >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

echo '== Clé jetable, au format du secret de production'
mkdir -m 0700 "$work/gnupg"
export APT_TEST_SIGNING_PASSPHRASE=fixture-only-passphrase
gpg=(gpg --homedir "$work/gnupg" --batch --quiet --pinentry-mode loopback --passphrase "$APT_TEST_SIGNING_PASSPHRASE")
fingerprints() { "${gpg[@]}" --with-colons --list-keys | awk -F: '$1 == "fpr" { print $10 }'; }
"${gpg[@]}" --quick-generate-key 'CI Fixture <fixture@example.invalid>' rsa4096 cert 1d
primary=$(fingerprints)
"${gpg[@]}" --quick-add-key "$primary" rsa4096 sign 1d
signing=$(fingerprints | tail -n 1)
APT_TEST_SIGNING_KEY=$("${gpg[@]}" --armor --export-secret-subkeys "$signing!")
export APT_TEST_SIGNING_KEY
"${gpg[@]}" --export "$primary" > "$work/public.gpg"

export APT_SIGNING_PASSPHRASE="$APT_TEST_SIGNING_PASSPHRASE"
"${gpg[@]}" --quick-generate-key 'Stable fixture <stable@example.invalid>' rsa4096 cert 1d
stable_primary=$("${gpg[@]}" --with-colons --list-keys stable@example.invalid | awk -F: '$1 == "fpr" { print $10 }')
"${gpg[@]}" --quick-add-key "$stable_primary" rsa4096 sign 1d
stable_signing=$("${gpg[@]}" --with-colons --list-keys stable@example.invalid | awk -F: '$1 == "fpr" { print $10 }' | tail -n 1)
APT_SIGNING_KEY=$("${gpg[@]}" --armor --export-secret-subkeys "$stable_signing!")
export APT_SIGNING_KEY
"${gpg[@]}" --export "$stable_primary" > "$work/stable-public.gpg"

docker build --quiet --tag "$name-tools" -f "$root/packaging/rpm/repository.Dockerfile" "$root/packaging/rpm" >/dev/null
tools() {
    docker run --rm --network none --user "$(id -u):$(id -g)" -e APT_TEST_SIGNING_KEY -e APT_TEST_SIGNING_PASSPHRASE \
        -e APT_SIGNING_KEY -e APT_SIGNING_PASSPHRASE -e PYTHONDONTWRITEBYTECODE=1 -v "$root:/source:ro" -v "$work:/work" "$name-tools" "$@"
}
build() {
    local output=$1 suite=$2 pinned_primary=$primary pinned_signing=$signing
    shift 2
    if [[ "$suite" == stable ]]; then
        pinned_primary=$stable_primary
        pinned_signing=$stable_signing
    fi
    tools python3 /source/packaging/rpm/build-repository.py "/work/$output" --channel "$suite" "$@" \
        --primary-fingerprint "$pinned_primary" --signing-fingerprint "$pinned_signing"
}
# The tree of the public site, as the Worker would serve it.
site() {
    local ring=$work/public.gpg pinned_primary=$primary pinned_signing=$signing
    if [[ "$2" == stable ]]; then
        ring=$work/stable-public.gpg
        pinned_primary=$stable_primary
        pinned_signing=$stable_signing
    fi
    PYTHONPATH="$root/packaging/ci" python3 - "$@" "$ring" "$pinned_primary" "$pinned_signing" <<'PYTHON'
from pathlib import Path
import sys
import rpm_channel
assets, name, source, keyring, primary, signing = sys.argv[1:]
rpm_channel.add(Path(assets), name, Path(source), (Path(keyring), primary, signing))
PYTHON
}

echo '== Test : première version, puis la suivante ; Stable : la même, promue'
mkdir "$work/new-1" "$work/new-2" "$work/keep-test" "$work/keep-stable"
cp "$packages"/twt-deploy-0.0.1~ci1.*.rpm "$work/new-1/"
cp "$packages"/twt-deploy-0.0.1~ci2.*.rpm "$work/new-2/"
build test-1 test --sign /work/new-1
cp "$work"/test-1/*/Packages/*.rpm "$work/keep-test/"
build test-2 test --sign /work/new-2 --keep /work/keep-test
for package in "$work"/test-2/*/Packages/*.rpm; do
    if [[ ! -e "$work/keep-test/${package##*/}" ]]; then cp "$package" "$work/keep-stable/"; fi
done
refusal=$(build wrong-stable stable --keep /work/keep-stable 2>&1 || true)
[[ "$refusal" == *'not signed by the expected key'* ]]
build stable stable --sign /work/keep-stable
site "$work/first" test "$work/test-1"
site "$work/second" test "$work/test-2"
site "$work/second" stable "$work/stable"
for package in "$work"/stable/*/Packages/*.rpm; do
    relative=${package#"$work/"}
    signature=$(tools rpm -qp --qf '%{RSAHEADER:pgpsig}' "/work/$relative")
    [[ "${signature^^}" == *"${stable_signing: -16}" ]]
done
refusal=$(build unsigned test --keep /work/new-1 2>&1 || true)
[[ "$refusal" == *'not signed by the expected key'* ]]

docker build --quiet --tag "$name-client" - >/dev/null <<'DOCKERFILE'
FROM almalinux:10@sha256:ccf217024b3d5e268cc208d1edb384a1edee6359370cf6ea1ecbc42254e57375
RUN dnf -y install epel-release && dnf clean all
DOCKERFILE
docker network create "$name" >/dev/null
mkdir "$work/served"
docker run -d --name "$name-server" --network "$name" --network-alias packages.pxetools.com \
    -v "$work/served:/served:ro" "$name-tools" python3 -m http.server --directory /served 80 >/dev/null
docker run -d --name "$name-client" --network "$name" "$name-client" sleep infinity >/dev/null
guest() { docker exec "$name-client" bash -euo pipefail -c "$1"; }
serve() { rm -rf "$work/served/rpm"; cp -r "$1/rpm" "$work/served/rpm"; }
installed() { [[ "$(guest 'rpm -q --qf "%{VERSION}" twt-deploy')" == "$1" ]]; }

echo '== Installation depuis le dépôt signé'
serve "$work/first"
# Same address, without TLS: only the transport differs from the published file.
# shellcheck disable=SC2016
add='curl -fsS "http://packages.pxetools.com/rpm/el10/$1.repo" | sed "s|https://|http://|" > "/etc/yum.repos.d/$1.repo"'
guest "set -- pxe-tools-test; $add; cat /etc/yum.repos.d/pxe-tools-test.repo"
# EPEL mirrors lag behind the announced index for some minutes after each push.
guest 'for _ in {1..10}; do if dnf -y -q makecache >/dev/null 2>&1; then break; fi; sleep 30; done'
output=$(guest 'dnf -y install twt-deploy' 2>&1) || { printf '%s\n' "$output" >&2; exit 1; }
# The administrator compares this fingerprint before accepting the key.
grep -E 'Userid|Fingerprint' <<<"$output"
[[ "${output// /}" == *"Fingerprint:$primary"* ]]
installed '0.0.1~ci1'
signature=$(guest 'rpm -q --qf "%{RSAHEADER:pgpsig}" twt-deploy')
echo "$signature"
[[ "${signature^^}" == *"${signing: -16}" ]]

# Every altered copy must fail for its own reason and leave the installed version.
# The cache goes first: an index verified earlier would otherwise be reused.
upgrade='dnf -q clean all; dnf -y --disablerepo="*" --enablerepo=pxe-tools-test upgrade twt-deploy'
refused() {
    local output
    serve "$work/altered"
    if output=$(guest "$upgrade" 2>&1); then
        printf 'Accepté à tort : %s\n%s\n' "$1" "$output" >&2
        exit 1
    fi
    grep -E "$2" <<<"$output" || { printf 'Refus inattendu : %s\n%s\n' "$1" "$output" >&2; exit 1; }
    installed '0.0.1~ci1'
    rm -rf "$work/altered"
}
alter() { cp -r "$work/second" "$work/altered"; }
each_architecture() { local base; for base in "$work"/altered/rpm/el10/test/*; do "$1" "$base"; done; }

echo '== Paquet altéré'
flip_last_byte() {
    python3 - "$1"/Packages/*.rpm <<'PYTHON'
import sys
for path in sys.argv[1:]:
    with open(path, 'r+b') as package:
        package.seek(-1, 2)
        last = package.read(1)[0]
        package.seek(-1, 2)
        package.write(bytes([last ^ 255]))
PYTHON
}
alter
each_architecture flip_last_byte
refused 'paquet altéré' "checksum doesn't match"

echo '== Index altéré'
change_index() { echo >> "$1/repodata/repomd.xml"; }
alter
each_architecture change_index
refused 'index altéré' 'repomd.xml GPG signature verification error'

echo '== Index sans signature'
drop_signature() { rm "$1/repodata/repomd.xml.asc"; }
alter
each_architecture drop_signature
refused 'index sans signature' 'GPG verification is enabled'

echo '== Paquet non signé dans un index signé'
unsigned_package() {
    rm -r "$1/Packages" "$1/repodata"
    mkdir "$1/Packages"
    cp "$work/new-2"/*."${1##*/}".rpm "$1/Packages/"
    tools createrepo_c --quiet "/work/${1#"$work/"}"
    "${gpg[@]}" --local-user "$signing!" --armor --detach-sign "$1/repodata/repomd.xml"
}
alter
each_architecture unsigned_package
refused 'paquet non signé' 'is not signed'

echo '== Mise à niveau'
serve "$work/second"
guest "$upgrade"
installed '0.0.1~ci2'

echo '== Stable'
guest "set -- pxe-tools; $add"
[[ "$(guest 'dnf -y -q --disablerepo="*" --enablerepo=pxe-tools repoquery --qf "%{version}\n" twt-deploy')" == '0.0.1~ci2' ]]
echo 'Dépôt DNF : installation et mise à niveau signées, copies altérées refusées.'
