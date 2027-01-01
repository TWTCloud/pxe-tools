#!/bin/bash
# lib-image-verify.sh — vérification d'intégrité cryptographique des artefacts OS
# (kernel/initrd/ISO/firmware) AVANT de les promouvoir comme servables.
#
# F-05 : sans ça, un MITM — ou le DNS LAN empoisonné du homelab — peut substituer
# un kernel/initrd/ISO malveillant servi en PXE à TOUT le parc (exécution de code
# au 1er boot). On exige donc une chaîne de confiance cryptographique. Tout échec
# est FAIL-CLOSED (rc≠0) : l'appelant marque l'image 'failed' et ne sert rien.
#
# Sourcé par bootstrap-download-image.sh et bootstrap-download-image-iso.sh.
# Vérification de la signature puis des empreintes des artefacts.
#
# Convention : chaque fonction echo un diagnostic sur STDERR et rend rc≠0 à
# l'échec (le mapping vers un message UI + publish_error reste à l'appelant).
# Le corps tourne dans un sous-shell (trap EXIT confiné → cleanup du tmp sans
# fuite ; set +e local → contrôle de flux explicite quel que soit le set -e
# de l'appelant). Le rc du sous-shell devient le rc de la fonction.

# Keyrings de confiance. Chemins par défaut = image (COPY Dockerfile + apt) ;
# overridables par env pour les tests hors-conteneur.
: "${DEBIAN_ARCHIVE_KEYRING=/usr/share/keyrings/debian-archive-keyring.gpg}"
: "${DEBIAN_CD_KEYRING:=/usr/share/keyrings/pxe/pxe-debian-cd.gpg}"
: "${UBUNTU_CD_KEYRING:=/usr/share/keyrings/pxe/pxe-ubuntu-cd.gpg}"
: "${ORACLE_CD_KEYRING:=/usr/share/keyrings/pxe/pxe-oracle-ol9.gpg}"

# Téléchargement robuste : suit les redirects, retries, -fsS échoue sur HTTP≥400.
_iv_fetch() { ( bounded_download 16384 600 curl -fsL --retry 3 --retry-delay 2 --max-time 120 -o "$2" "$1" ); }

# Une adresse web complète, sans espace.
web_address() { [[ "$1" =~ ^https?://[^[:space:][:cntrl:]]+$ ]]; }

download_host() {
    python3 -c 'import sys; from urllib.parse import urlsplit; print(urlsplit(sys.argv[1]).hostname or "l’hôte indiqué")' \
        "$1" 2>/dev/null || printf '%s\n' 'l’hôte indiqué'
}

image_stage() {
    if [ -n "${IMAGE_STAGE_NAME:-}" ]; then
        local stage="$1/$IMAGE_STAGE_NAME"
        mkdir -m 700 -- "$stage" || return 1
        printf '%s\n' "$stage"
    else
        mktemp -d "$1/pxe-image.XXXXXXXX"
    fi
}

start_standalone_download() {
    [ -n "${IMAGE_STAGE_NAME:-}" ] && return 0
    [ "$(sqlite3 -cmd '.timeout 5000' "$PXE_DB_PATH" \
        "UPDATE os_images SET status='downloading'
         WHERE id=$IMAGE_ID AND status NOT IN ('cancelling','finalizing'); SELECT changes();")" = 1 ]
}

begin_image_finalization() {
    # L’annulation et la publication se disputent la même ligne SQLite.
    [ "$(sqlite3 -cmd '.timeout 5000' "$PXE_DB_PATH" \
        "UPDATE os_images SET status='finalizing', updated_at=CURRENT_TIMESTAMP
         WHERE id=$IMAGE_ID AND status='downloading'; SELECT changes();")" = 1 ]
}

publish_verification_error() {
    if [ "$1" = 3 ]; then
        publish_error "Impossible de télécharger les fichiers de vérification depuis $(download_host "$2")."
    else
        publish_error "$3"
    fi
}

# Le worker traite une tâche à la fois : un téléchargement s'arrête de lui-même au-delà de la
# taille (Kio) ou de la durée (s) prévues. À lancer dans un sous-shell, qu'il remplace.
bounded_download() {
    ulimit -f "$1"
    # Le worker doit pouvoir arrêter le transfert avec le reste du groupe.
    if [ -n "${IMAGE_STAGE_NAME:-}" ]; then
        exec timeout --foreground "$2" "${@:3}"
    fi
    exec timeout "$2" "${@:3}"
}

# SHA256 hex d'un fichier (1er champ).
_iv_sha256() { sha256sum "$1" 2>/dev/null | cut -d' ' -f1; }

# Anaconda trees publish both boot file hashes in .treeinfo over HTTPS.
verify_rpm_netboot() {
    local dir="$1" repository="$2" path file want
    curl -fsSL --proto '=https' --proto-redir '=https' --retry 2 --max-time 30 \
        --max-filesize 262144 -o "$dir/.treeinfo" "$repository/.treeinfo" || return 3
    for path in vmlinuz initrd.img; do
        case "$path" in
            vmlinuz) file=linux ;;
            initrd.img) file=initrd.gz ;;
        esac
        want=$(awk -F ' *= *' -v p="images/pxeboot/$path" '
            /^\[/ { checksums=($0 ~ /^\[checksums\][[:space:]]*$/) }
            checksums && $1==p { sub(/^sha256:/, "", $2); sub(/\r$/, "", $2); print $2 }
        ' "$dir/.treeinfo") || return 1
        [[ "$want" =~ ^[0-9a-f]{64}$ && "$(_iv_sha256 "$dir/$file")" = "$want" ]] || return 1
    done
}

# gpgv générique. Détaché : <kr> <sig> <data>. Clearsigned/inline : <kr> <fichier>.
_iv_gpgv() {
    local kr="$1"; shift
    command -v gpgv >/dev/null 2>&1 || { echo "[verify] gpgv absent de l'image" >&2; return 11; }
    [ -f "$kr" ] || { echo "[verify] keyring introuvable : $kr" >&2; return 10; }
    gpgv --keyring "$kr" "$@" >/dev/null 2>&1
}

# verify_debian_netboot <dest_dir> <kernel_url> <arch>
# Chaîne apt-secure : InRelease signé (debian-archive-keyring) → SHA256 du
# SHA256SUMS de l'installer → SHA256 de linux + initrd.gz locaux. Transport-
# agnostique (la signature GPG fait foi, que le miroir soit HTTP ou HTTPS).
verify_debian_netboot() {
    local dest_dir="$1" kernel_url="$2" arch="$3" tmp
    tmp="$(mktemp -d "${stage_dir:-${TMPDIR:-/tmp}}/verify.XXXXXXXX")" || return 1
    (
        trap 'rm -rf "$tmp"' EXIT; set +e

        # kernel_url = …/dists/<cn>/main/installer-<arch>/current/images/netboot/debian-installer/<arch>/linux
        local left images_url inrel_url sha_url rel_sha
        left="${kernel_url%%/main/installer-*}"                 # …/dists/<cn>
        images_url="${kernel_url%/netboot/debian-installer/*}"  # …/current/images
        if [ "$left" = "$kernel_url" ] || [ "$images_url" = "$kernel_url" ]; then
            echo "[verify] Adresse du noyau Debian inattendue." >&2; exit 1
        fi
        inrel_url="$left/InRelease"
        sha_url="$images_url/SHA256SUMS"
        rel_sha="main/installer-$arch/current/images/SHA256SUMS"

        # (1) InRelease signé par la clé d'archive Debian.
        _iv_fetch "$inrel_url" "$tmp/InRelease" || exit 3
        _iv_gpgv "$DEBIAN_ARCHIVE_KEYRING" --output "$tmp/Release" "$tmp/InRelease" || { echo "[verify] signature InRelease INVALIDE" >&2; exit 1; }
        # Read only the plaintext emitted after successful signature validation.
        # Debian stable may omit Valid-Until; the helper applies a 180-day
        # project limit in that case and refuses ambiguous or future dates.
        python3 "$(dirname "${BASH_SOURCE[0]}")/debian-release-freshness.py" "$tmp/Release" || exit 1

        # (2) SHA256 attendu du SHA256SUMS, lu dans la section SHA256: de l'InRelease.
        local exp_sums
        exp_sums="$(awk -v w="$rel_sha" '/^SHA256:/{s=1;next} /^[^ ]/{s=0} s&&$3==w{print $1;exit}' "$tmp/Release")"
        [ -n "$exp_sums" ] || { echo "[verify] $rel_sha absent de l'InRelease signé" >&2; exit 1; }
        _iv_fetch "$sha_url" "$tmp/SHA256SUMS" || exit 3
        [ "$(_iv_sha256 "$tmp/SHA256SUMS")" = "$exp_sums" ] \
            || { echo "[verify] SHA256SUMS ne correspond pas à l'InRelease signé" >&2; exit 1; }

        # (3) linux + initrd.gz locaux vs le SHA256SUMS désormais vérifié.
        local f rel want have
        for f in linux initrd.gz; do
            rel="./netboot/debian-installer/$arch/$f"
            want="$(awk -v p="$rel" '$2==p{print $1;exit}' "$tmp/SHA256SUMS")"
            [ -n "$want" ] || { echo "[verify] $rel absent du SHA256SUMS" >&2; exit 1; }
            have="$(_iv_sha256 "$dest_dir/$f")"
            [ "$have" = "$want" ] \
                || { echo "[verify] hash $f local ≠ upstream signé (attendu $want, obtenu ${have:-vide})" >&2; exit 1; }
        done
        echo "[verify] ✓ Debian netboot $arch : InRelease GPG + SHA256 linux/initrd OK" >&2
        exit 0
    )
}

# verify_iso_gpg <iso_path> <iso_url> <distro>
# SHA256SUMS à signature détachée (Debian, Ubuntu) ou empreintes signées en
# clair (Oracle), vérifiés avec le trousseau officiel, puis SHA256 de l'ISO.
verify_iso_gpg() {
    local iso_path="$1" iso_url="$2" distro="$3" tmp
    tmp="$(mktemp -d "${stage_dir:-${TMPDIR:-/tmp}}/verify.XXXXXXXX")" || return 1
    (
        trap 'rm -rf "$tmp"' EXIT; set +e

        local dir base sums_url sig_url keyring
        dir="${iso_url%/*}"; base="${iso_url##*/}"
        sums_url="$dir/SHA256SUMS"
        case "$distro" in
            debian) sig_url="$dir/SHA256SUMS.sign"; keyring="$DEBIAN_CD_KEYRING" ;;
            ubuntu) sig_url="$dir/SHA256SUMS.gpg";  keyring="$UBUNTU_CD_KEYRING" ;;
            oracle) keyring="$ORACLE_CD_KEYRING" ;;
            *) echo "[verify] distro ISO non couverte par la vérif : $distro" >&2; exit 2 ;;
        esac

        if [ "$distro" = oracle ]; then
            [ -n "${ORACLE_CHECKSUM_URL:-}" ] || exit 1
            ( bounded_download 128 120 curl --disable -fs --proto '=https' --retry 3 \
                -o "$tmp/oracle.checksum" "$ORACLE_CHECKSUM_URL" ) || exit 3
            _iv_gpgv "$keyring" --homedir "$tmp" --output "$tmp/SHA256SUMS" "$tmp/oracle.checksum" || exit 1
        else
            _iv_fetch "$sums_url" "$tmp/SHA256SUMS" || exit 3
            _iv_fetch "$sig_url" "$tmp/SHA256SUMS.sig" || exit 3
            _iv_gpgv "$keyring" "$tmp/SHA256SUMS.sig" "$tmp/SHA256SUMS" \
                || { echo "[verify] signature SHA256SUMS ISO INVALIDE (clé CD $distro)" >&2; exit 1; }
        fi

        # Ligne du fichier : "<sha>  name" ou "<sha> *name" (marqueur binaire) ; tolère ./.
        local want have
        want="$(awk -v f="$base" '{n=$2; sub(/^[*]/,"",n); sub(/^\.\//,"",n); if(n==f){print $1; exit}}' "$tmp/SHA256SUMS")"
        [[ "$want" =~ ^[0-9a-f]{64}$ ]] || { echo "[verify] empreinte SHA-256 invalide ou absente pour $base" >&2; exit 1; }
        have="$(_iv_sha256 "$iso_path")"
        [ "$have" = "$want" ] \
            || { echo "[verify] hash ISO ≠ upstream signé (attendu $want, obtenu ${have:-vide})" >&2; exit 1; }
        echo "[verify] ✓ ISO $distro : signature CD + SHA256 OK" >&2
        exit 0
    )
}

# verify_firmware <file> <firmware_url>
# firmware.cpio.gz vérifié via SHA256SUMS + .sign du dossier cdimage/firmware/
# (signés par la clé CD Debian). Un cpio firmware trafiqué = code en initramfs.
verify_firmware() {
    local file="$1" fw_url="$2" tmp
    tmp="$(mktemp -d "${stage_dir:-${TMPDIR:-/tmp}}/verify.XXXXXXXX")" || return 1
    (
        trap 'rm -rf "$tmp"' EXIT; set +e

        local dir base sums_url sig_url
        dir="${fw_url%/*}"; base="${fw_url##*/}"
        sums_url="$dir/SHA256SUMS"; sig_url="$dir/SHA256SUMS.sign"

        _iv_fetch "$sums_url" "$tmp/SHA256SUMS" || exit 3
        _iv_fetch "$sig_url" "$tmp/SHA256SUMS.sig" || exit 3
        _iv_gpgv "$DEBIAN_CD_KEYRING" "$tmp/SHA256SUMS.sig" "$tmp/SHA256SUMS" \
            || { echo "[verify] signature firmware SHA256SUMS INVALIDE" >&2; exit 1; }

        local want have
        want="$(awk -v f="$base" '{n=$2; sub(/^[*]/,"",n); sub(/^\.\//,"",n); if(n==f){print $1; exit}}' "$tmp/SHA256SUMS")"
        [ -n "$want" ] || { echo "[verify] Pilotes absents du SHA256SUMS signé." >&2; exit 1; }
        have="$(_iv_sha256 "$file")"
        [ "$have" = "$want" ] \
            || { echo "[verify] hash firmware ≠ upstream signé (attendu $want, obtenu ${have:-vide})" >&2; exit 1; }
        echo "[verify] ✓ firmware : signature CD + SHA256 OK ($base)" >&2
        exit 0
    )
}
