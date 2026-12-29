#!/bin/bash
# bootstrap-download-image-iso — Téléchargement ISO + extraction kernel/initrd.
#
# Spec catalogue v2 (mai 2026) — utilisé pour les distros dont extract_method
# = 'iso_extract'. Le worker utilise ce script via
# `run_image_download` en lisant os_images.extract_method.
#
# Input : env IMAGE_ID (row os_images).
# Output : kernel + initrd posés dans /srv/http/netboot/<distro>/<version_full>/<arch>/
# Status : UPDATE os_images SET status='downloaded' + size_bytes (succès) ou
#          status='failed' + error_msg (échec).
#
# Publish live progress dans os_images.message + progress_percent via
# side-channel SQLite.
set -euo pipefail

: "${HTTP_ROOT:=/srv/http}"
PXE_DB_PATH=$(python3 "${PXE_APP_DIR:-/app}/database_selection.py")
export PXE_DB_PATH
: "${IMAGE_ID:=}"

# Vérification d'intégrité (F-05) : gpgv + SHA256 de l'ISO/firmware avant extraction.
# shellcheck source=lib-image-verify.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib-image-verify.sh"

if ! [[ "$IMAGE_ID" =~ ^[1-9][0-9]*$ ]]; then
    echo "[download-image-iso] ERREUR : IMAGE_ID non défini" >&2
    exit 2
fi
if [ ! -f "$PXE_DB_PATH" ]; then
    echo "[download-image-iso] DB introuvable : $PXE_DB_PATH" >&2
    exit 2
fi

# Charge la row image — distro/version_full/arch + iso_url + codename/firmware.
# extract_method (COALESCE direct) départage le symlink codename : seul 'direct'
# (la version courante) doit posséder le lien /netboot/<codename>/<arch> que
# consomme le discovery — une archive iso_extract ne doit pas le voler.
row=$(sqlite3 -separator '|' "$PXE_DB_PATH" \
    "SELECT distro, version_full, arch, COALESCE(iso_url,''), COALESCE(codename,''), COALESCE(firmware_url,''), COALESCE(extract_method,'direct')
     FROM os_images WHERE id = $IMAGE_ID")
if [ -z "$row" ]; then
    echo "[download-image-iso] ERREUR : row id=$IMAGE_ID introuvable" >&2
    exit 2
fi
IFS='|' read -r distro version_full arch iso_url codename firmware_url extract_method <<< "$row"

safe_component() { [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._+-]{0,99}$ && "$1" != *..* ]]; }
if ! safe_component "$distro" || ! safe_component "$version_full" || ! safe_component "$arch" \
   || { [ -n "$codename" ] && ! safe_component "$codename"; }; then
    echo '[download-image-iso] ERREUR : identité de catalogue invalide.' >&2; exit 1
fi

start_standalone_download || exit 1
if [ -z "$iso_url" ]; then
    echo "[download-image-iso] ERREUR : iso_url vide pour id=$IMAGE_ID ($distro/$version_full/$arch)" >&2
    sqlite3 "$PXE_DB_PATH" \
        "UPDATE os_images SET status='failed', error_msg='Adresse de téléchargement manquante', updated_at=strftime('%Y-%m-%d %H:%M:%S','now') WHERE id=$IMAGE_ID AND status='downloading'"
    exit 2
fi

label="$distro $version_full $arch"
dest_dir="$HTTP_ROOT/netboot/$distro/$version_full/$arch"
if [ "${PXE_SERVICE_MANAGER:-}" = systemd ] && [ "$distro" != opensuse ]; then
    python3 "$(dirname "${BASH_SOURCE[0]}")/validate-native-runtime.py" http-tree "$HTTP_ROOT" "netboot/$distro/$version_full/$arch"
fi
stage_dir=$(image_stage "${IMAGE_STAGE_ROOT:-/var/tmp}")
iso_stage_dir="$stage_dir"
cleanup() {
    if [ "$iso_stage_dir" != "$stage_dir" ]; then
        rm -rf -- "$iso_stage_dir"
    fi
    rm -rf -- "$stage_dir"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
# L’ISO est vérifiée, puis relue pour l’extraction. Un partage réseau pourrait la changer
# entre les deux : elle n’y est alors déposée qu’au moment de sa conservation.
if [ -n "${PXE_ISO_STORAGE_PATH:-}" ] \
   && python3 "$(dirname "${BASH_SOURCE[0]}")/local_disk.py" "$PXE_ISO_STORAGE_PATH"; then
    iso_stage_dir=$(image_stage "$PXE_ISO_STORAGE_PATH")
fi
iso_path="$iso_stage_dir/.tmp.iso"
publisher="$(dirname "${BASH_SOURCE[0]}")/publish-verified-image.py"

echo "[download-image-iso] ▶ id=$IMAGE_ID $label"
echo "[download-image-iso]   dest_dir=$dest_dir"

sql_quote() { printf "%s" "$1" | sed "s/'/''/g"; }

publish() {
    local message="$1" pct="$2"
    local safe
    safe=$(sql_quote "$message")
    sqlite3 "$PXE_DB_PATH" \
        "UPDATE os_images SET message='$safe', progress_percent=$pct, updated_at=strftime('%Y-%m-%d %H:%M:%S','now')
         WHERE id=$IMAGE_ID AND status IN ('downloading','finalizing')" \
        2>/dev/null || true
}
publish_error() {
    local err="$1"
    local safe
    safe=$(sql_quote "$err")
    sqlite3 "$PXE_DB_PATH" \
        "UPDATE os_images SET status='failed', error_msg='$safe', updated_at=strftime('%Y-%m-%d %H:%M:%S','now')
         WHERE id=$IMAGE_ID AND status IN ('downloading','finalizing')" \
        2>/dev/null || true
}

if ! web_address "$iso_url" || { [ -n "$firmware_url" ] && ! web_address "$firmware_url"; }; then
    publish_error 'Adresse de téléchargement invalide'
    exit 1
fi

human_size() {
    local b="${1:-0}"
    awk -v b="$b" 'BEGIN {
        split("o Ko Mo Go To", u, " "); i = 1;
        while (b >= 1024 && i < 5) { b /= 1024; i++ }
        printf("%.1f %s", b, u[i]);
    }'
}

# Mapping arch → path dans l'ISO selon la distro. Couvre Debian/Ubuntu d-i.
iso_paths_for() {
    case "$distro" in
        debian)
            case "$arch" in
                amd64) echo "install.amd/vmlinuz install.amd/initrd.gz" ;;
                arm64) echo "install.a64/vmlinuz install.a64/initrd.gz" ;;
                *) return 1 ;;
            esac
            ;;
        ubuntu)
            # live-server : casper/vmlinuz + casper/initrd (sans .gz)
            echo "casper/vmlinuz casper/initrd"
            ;;
        oracle) echo "images/pxeboot/vmlinuz images/pxeboot/initrd.img" ;;
        opensuse) echo "Agama" ;;
        xcp-ng) [[ "$version_full/$arch" = 8.3/amd64 ]] && echo "XCP-ng" ;;
        *) return 1 ;;
    esac
}

iso_paths=$(iso_paths_for) || {
    publish_error "Système non pris en charge ($distro $arch)"
    exit 1
}
kernel_in_iso=$(awk '{print $1}' <<< "$iso_paths")
initrd_in_iso=$(awk '{print $2}' <<< "$iso_paths")

# ------------------------------------------------------------------------
# 1. Sonde la taille de l'ISO (pour progress %)
# ------------------------------------------------------------------------
publish "$label · préparation du téléchargement…" 1
iso_protocols=()
if [[ "$distro" = oracle || "$distro" = opensuse || "$distro" = xcp-ng ]]; then
    iso_protocols=(--disable --proto '=https' --proto-redir '=https')
fi
iso_size=$(curl "${iso_protocols[@]}" -ILs --max-time 10 "$iso_url" 2>/dev/null \
    | awk 'tolower($1) == "content-length:" { gsub("\r","",$2); print $2 }' | tail -1 || true)
if [ -z "$iso_size" ] || [ "$iso_size" = "0" ]; then
    # Fallback : certains miroirs ne renvoient pas Content-Length sur HEAD mais
    # honorent une requête Range — Content-Range donne la taille totale sans
    # télécharger l'ISO (bytes 0-0/TOTAL).
    iso_size=$(curl "${iso_protocols[@]}" -sL --max-time 10 -D - -o /dev/null -H "Range: bytes=0-0" "$iso_url" 2>/dev/null \
        | awk 'tolower($1) == "content-range:" { print $NF }' | awk -F/ '{gsub("\r","",$2); print $2}' | tail -1 || true)
fi
[[ "$iso_size" =~ ^[1-9][0-9]{0,14}$ ]] || iso_size=0
echo "[download-image-iso]   taille upstream : $(human_size "$iso_size")"
if [ "$iso_size" -gt "$(( $(stat -f -c '%a*%S' "$iso_stage_dir") ))" ]; then
    publish_error "Espace insuffisant pour télécharger l’image ($(human_size "$iso_size") nécessaires)"
    exit 1
fi

# ------------------------------------------------------------------------
# 2. Download avec progress live (50% du job)
# ------------------------------------------------------------------------
publish "$label · téléchargement…" 2
# Les DVD Oracle contiennent les dépôts de paquets complets.
if [[ "$distro" = oracle || "$distro" = opensuse || "$distro" = xcp-ng ]]; then
    ( bounded_download 67108864 43200 curl --disable -fsSL --proto '=https' --proto-redir '=https' \
        --retry 3 --connect-timeout 10 -o "$iso_path" "$iso_url" ) &
else
    ( bounded_download 16777216 43200 \
        wget --tries=3 --timeout=60 --connect-timeout=10 -q -O "$iso_path" "$iso_url" ) &
fi
wget_pid=$!

while kill -0 "$wget_pid" 2>/dev/null; do
    # Abandon si la row a disparu (factory reset / suppression pendant le DL) — le
    # worker est mono-thread et GELÉ sur ce wget. COUNT(*) (pas SELECT 1) : sur lock
    # SQLite transitoire la sortie est vide ≠ "0" → pas de coupure par faux positif.
    if [ "$(sqlite3 "$PXE_DB_PATH" "SELECT COUNT(*) FROM os_images WHERE id=$IMAGE_ID" 2>/dev/null)" = "0" ]; then
        kill "$wget_pid" 2>/dev/null || true
        wait "$wget_pid" 2>/dev/null || true
        rm -f "$iso_path"
        echo "[download-image-iso] row $IMAGE_ID disparue (reset/suppression) → abandon"
        exit 0
    fi
    got=0
    [ -f "$iso_path" ] && got=$(stat -c%s "$iso_path" 2>/dev/null || echo 0)
    if [ "$iso_size" -gt 0 ]; then
        # 2..50 % linéaire sur la phase DL
        pct=$(( 2 + got * 48 / iso_size ))
        [ "$pct" -gt 50 ] && pct=50
        publish "$label · $(human_size "$got") / $(human_size "$iso_size")" "$pct"
    else
        publish "$label · $(human_size "$got") téléchargés" 25
    fi
    sleep 1
done

if ! wait "$wget_pid"; then
    rm -f "$iso_path"
    publish_error "Impossible de télécharger l’image depuis $(download_host "$iso_url")."
    echo "[download-image-iso] ✗ wget failed" >&2
    exit 1
fi

iso_real_size=$(stat -c%s "$iso_path" 2>/dev/null || echo 0)
echo "[download-image-iso]   ✓ ISO téléchargé ($(human_size "$iso_real_size"))"

# ------------------------------------------------------------------------
# 2b. Vérification d'intégrité de l'ISO (F-05) — AVANT toute extraction.
#     SHA256SUMS à signature détachée (Debian, Ubuntu) ou empreintes signées
#     en clair (Oracle), puis SHA256 de l'ISO.
# ------------------------------------------------------------------------
publish "$label · vérification d'intégrité…" 52
verify_downloaded_iso() {
    if [ "$distro" = opensuse ]; then
        [[ "${OPENSUSE_ISO_SHA512:-}" =~ ^[0-9a-f]{128}$ ]] \
            && printf '%s  %s\n' "$OPENSUSE_ISO_SHA512" "$iso_path" | sha512sum --strict -c -
    elif [ "$distro" = xcp-ng ]; then
        [[ "${XCP_NG_ISO_SHA256:-}" =~ ^[0-9a-f]{64}$ ]] \
            && printf '%s  %s\n' "$XCP_NG_ISO_SHA256" "$iso_path" | sha256sum --strict -c -
    else
        verify_iso_gpg "$iso_path" "$iso_url" "$distro"
    fi
}
verify_downloaded_iso || {
    publish_verification_error "$?" "${ORACLE_CHECKSUM_URL:-$iso_url}" \
        "La vérification de l’intégrité de l’image a échoué."
    rm -f "$iso_path"
    echo "[download-image-iso] ✗ id=$IMAGE_ID intégrité ISO INVALIDE" >&2
    exit 1
}

publish "$label · extraction du système depuis l'image téléchargée…" 55

if [ "$distro" = oracle ]; then
    publish "$label · téléchargement de l’ISO de démarrage…" 55
    boot_iso="$iso_stage_dir/boot.iso"
    if ! ( bounded_download 4194304 7200 curl --disable -fsSL --proto '=https' --proto-redir '=https' \
            --retry 3 --connect-timeout 10 -o "$boot_iso" "${ORACLE_BOOT_URL:?}" ); then
        publish_error "Impossible de télécharger l’image de démarrage depuis $(download_host "$ORACLE_BOOT_URL")."
        exit 1
    fi
    verify_iso_gpg "$boot_iso" "$ORACLE_BOOT_URL" oracle || {
        publish_verification_error "$?" "$ORACLE_CHECKSUM_URL" "La vérification de l’image de démarrage Oracle Linux a échoué."
        exit 1
    }
    begin_image_finalization || exit 1
    publish "$label · extraction du DVD et de l’ISO de démarrage…" 65
    size_file="$stage_dir/oracle-size"
    python3 "$(dirname "${BASH_SOURCE[0]}")/prepare-pxe-media.py" --oracle \
        "$iso_path" "$boot_iso" "$HTTP_ROOT" "$version_full" "$arch" >"$size_file" &
    extract_pid=$!
    while kill -0 "$extract_pid" 2>/dev/null; do
        publish "$label · extraction du DVD et de l’ISO de démarrage…" 65
        sleep 5
    done
    if ! wait "$extract_pid"; then
        error=$(cat "$size_file")
        publish_error "${error:-Échec de la préparation du média Oracle Linux.}"
        exit 1
    fi
    size=$(cat "$size_file")
    [[ "$size" =~ ^[1-9][0-9]*$ ]] || exit 1
elif [[ "$distro" = opensuse || "$distro" = xcp-ng ]]; then
    begin_image_finalization || exit 1
    preparation=--agama
    if [ "$distro" = xcp-ng ]; then
        preparation=--xcp-ng
    fi
    size_file="$stage_dir/media-size"
    python3 "$(dirname "${BASH_SOURCE[0]}")/prepare-pxe-media.py" "$preparation" \
        "$iso_path" "$HTTP_ROOT" "$arch" "$version_full" >"$size_file" &
    extract_pid=$!
    while kill -0 "$extract_pid" 2>/dev/null; do
        publish "$label · préparation du média…" 65
        sleep 5
    done
    if ! wait "$extract_pid"; then
        publish_error "$(cat "$size_file")"
        exit 1
    fi
    size=$(cat "$size_file")
    [[ "$size" =~ ^[1-9][0-9]*$ ]] || exit 1
else

# ------------------------------------------------------------------------
# 3. Extraction via 7z (50..90 %)
#
# 7z n'expose pas de progression exploitable ici (extraction ciblée de 2
# fichiers dans une ISO de plusieurs centaines de Mo à quelques Go) — mais
# c'est une opération bloquante qui peut dépasser 30s sur une grosse image
# (Ubuntu live-server). Sans heartbeat, updated_at ne bouge plus pendant toute
# la durée → l'UI affichait à tort "aucune progression reçue : forcer la
# relance ?" alors que l'extraction travaillait normalement. On la passe donc
# en tâche de fond et on republie le même message toutes les 5s pour garder
# updated_at frais (même pattern que le monitoring wget ci-dessus).
# ------------------------------------------------------------------------
extract_tmp=$(mktemp -d "$stage_dir/extract.XXXXXXXX")
7z e -y "-o$extract_tmp" "$iso_path" "$kernel_in_iso" "$initrd_in_iso" >/dev/null 2>&1 &
extract_pid=$!
while kill -0 "$extract_pid" 2>/dev/null; do
    publish "$label · extraction du système depuis l'image téléchargée…" 55
    sleep 5
done
if ! wait "$extract_pid"; then
    rm -rf "$extract_tmp"
    rm -f "$iso_path"
    publish_error "Échec de la préparation du système"
    echo "[download-image-iso] ✗ 7z extract failed (paths $kernel_in_iso, $initrd_in_iso)" >&2
    exit 1
fi

kernel_basename=$(basename "$kernel_in_iso")
initrd_basename=$(basename "$initrd_in_iso")
extracted_kernel="$extract_tmp/$kernel_basename"
extracted_initrd="$extract_tmp/$initrd_basename"

if [ ! -s "$extracted_kernel" ] || [ ! -s "$extracted_initrd" ]; then
    rm -rf "$extract_tmp"
    rm -f "$iso_path"
    publish_error "Échec de la préparation du système"
    exit 1
fi

# Normalise les noms : on stocke en /srv/http/netboot/<distro>/<version_full>/<arch>/
# avec linux + initrd.gz pour rester compatible avec render_template (legacy convention).
mv "$extracted_kernel" "$stage_dir/linux"
# initrd.gz pour debian (déjà .gz). Pour ubuntu (casper/initrd non-.gz), on
# renomme en initrd.gz quand même pour conserver une convention unique côté
# templates GRUB. Le contenu est gzip-compressé dans les 2 cas.
mv "$extracted_initrd" "$stage_dir/initrd.gz"
rm -rf "$extract_tmp"

# Le shim Debian du menu PXE reconnaît les noyaux de Debian, pas ceux d’Ubuntu.
if [ "$distro" = ubuntu ] \
   && ! bash "$(dirname "${BASH_SOURCE[0]}")/sign-kernel.sh" "$stage_dir/linux"; then
    publish_error "Le noyau n’a pas pu être signé avec la clé Secure Boot de ce serveur."
    exit 1
fi

extracted_size=$(( $(stat -c%s "$stage_dir/linux") + $(stat -c%s "$stage_dir/initrd.gz") ))
publish "$label · noyau et initrd extraits ($(human_size "$extracted_size"))" 88

# ------------------------------------------------------------------------
# 3b. Firmware non-free (firmware.cpio.gz) — 2e initrd chargé par TOUS les
#     menus GRUB/PXE. Sans lui, GRUB échoue sur fichier manquant au boot.
#     Non-fatal : absent pour les distros sans firmware_url (non-Debian).
# ------------------------------------------------------------------------
firmware_absent=false
if [ -n "${firmware_url:-}" ]; then
    publish "$label · téléchargement des pilotes réseau…" 90
    if ( bounded_download 2097152 14400 \
            wget -q --tries=3 --timeout=60 --connect-timeout=10 -O "$stage_dir/firmware.cpio.gz" "$firmware_url" ); then
        # F-05 : le firmware est un 2e initrd chargé au boot → un cpio trafiqué =
        # exécution de code en initramfs. Vérif obligatoire ; échec = fatal.
        verify_firmware "$stage_dir/firmware.cpio.gz" "$firmware_url" || {
            publish_verification_error "$?" "$firmware_url" "La vérification des pilotes réseau a échoué."
            echo "[download-image-iso] ✗ id=$IMAGE_ID intégrité firmware INVALIDE" >&2
            exit 1
        }
    else
        rm -f "$stage_dir/firmware.cpio.gz"
        firmware_absent=true
        echo "[download-image-iso]   Pilotes réseau indisponibles sur $(download_host "$firmware_url")."
    fi
fi
begin_image_finalization || exit 1
if [ "$firmware_absent" = true ]; then
    python3 "$publisher" --remove "$dest_dir/firmware.cpio.gz"
fi

# ------------------------------------------------------------------------
# 3c. Symlink codename → version_full. Les menus discovery/install/rescue
#     (grub.php, boot.ipxe) construisent /netboot/<codename>/<arch>/ alors que
#     l'extraction pose en /netboot/<distro>/<version_full>/<arch>/. Sans ce
#     lien, le boot discovery 404 sur le kernel/initrd.
#
#     HYBRIDE : le lien codename ne pointe que vers la version COURANTE
#     ('direct'). Une point release archivée (iso_extract) qui le créerait
#     ferait dévier le discovery vers un kernel/initrd figé (skew anna). On le
#     réserve donc à extract_method='direct'.
# ------------------------------------------------------------------------
publish "$label · finalisation…" 95

# ------------------------------------------------------------------------
# 4. Cleanup ISO (par défaut on supprime ; option keep_iso=on conserve)
# ------------------------------------------------------------------------
keep_iso=$(sqlite3 "$PXE_DB_PATH" "SELECT value FROM settings WHERE key='keep_iso'" 2>/dev/null || echo "")
if [ "$distro" = ubuntu ] && [ "${PXE_RUST_GUIDED:-0}" = 1 ]; then
    # Casper needs the matching live-server ISO after booting the kernel.
    keep_iso=on
fi
retained_iso_bytes=0
if [ "$keep_iso" = "on" ]; then
    mv "$iso_path" "$iso_stage_dir/source.iso"
    if [ "$distro" = ubuntu ] && [ -n "${PXE_ISO_STORAGE_PATH:-}" ]; then
        if ! python3 "$(dirname "$publisher")/retained_iso.py" \
            "$iso_stage_dir/source.iso" "$HTTP_ROOT" "$distro" "$version_full" "$arch"; then
            publish_error "L’ISO n’a pas pu être conservée sur le stockage choisi. Vérifiez ses droits et son espace libre."
            exit 1
        fi
        echo '[download-image-iso]   ISO conservée sur le volume configuré.'
    else
        python3 "$publisher" "$iso_stage_dir/source.iso" "$dest_dir/source.iso"
        if [ "$distro" = ubuntu ]; then
            python3 "$publisher" --remove "$dest_dir/.pxe-retained-iso-v1"
        fi
    fi
    retained_iso_bytes=$iso_real_size
else
    rm -f "$iso_path"
    echo "[download-image-iso]   cleanup ISO (.tmp.iso supprimé)"
fi

# Every published boot artifact has passed its signature and checksum checks.
python3 "$publisher" "$stage_dir/linux" "$dest_dir/linux"
python3 "$publisher" "$stage_dir/initrd.gz" "$dest_dir/initrd.gz"
if [ -s "$stage_dir/firmware.cpio.gz" ]; then
    python3 "$publisher" "$stage_dir/firmware.cpio.gz" "$dest_dir/firmware.cpio.gz"
fi
if [ -n "${codename:-}" ] && [ "$extract_method" = "direct" ]; then
    if [ "${PXE_SERVICE_MANAGER:-}" = systemd ]; then
        python3 "$(dirname "${BASH_SOURCE[0]}")/validate-native-runtime.py" http-tree "$HTTP_ROOT" "netboot/$codename"
    fi
    python3 "$publisher" --alias "../$distro/$version_full/$arch" "$HTTP_ROOT/netboot/$codename/$arch"
    echo "[download-image-iso]   symlink netboot/$codename/$arch → ../$distro/$version_full/$arch"
fi

# ------------------------------------------------------------------------
# 5. Mark downloaded and report the total size retained for this image.
# ------------------------------------------------------------------------
size=$(( $(stat -c%s "$stage_dir/linux" 2>/dev/null || echo 0) \
      + $(stat -c%s "$stage_dir/initrd.gz" 2>/dev/null || echo 0) \
      + $(stat -c%s "$stage_dir/firmware.cpio.gz" 2>/dev/null || echo 0) + retained_iso_bytes ))
fi
# Commit the completed image and a subsequent menu render together. A render
# already running may have read the old image state, so only a pending render
# can be reused.
sqlite3 -cmd ".timeout 5000" "$PXE_DB_PATH" <<SQL
BEGIN IMMEDIATE;
UPDATE os_images SET status='downloaded', downloaded_at=CURRENT_TIMESTAMP, size_bytes=$size, error_msg=NULL, progress_percent=100, message=NULL, updated_at=strftime('%Y-%m-%d %H:%M:%S','now') WHERE id=$IMAGE_ID AND status='finalizing';
INSERT INTO init_jobs(job_type, status, message)
SELECT 'bootstrap:render_templates', 'pending', 'Mise à jour des menus après téléchargement'
WHERE changes() = 1 AND NOT EXISTS (
    SELECT 1 FROM init_jobs WHERE job_type = 'bootstrap:render_templates' AND status = 'pending'
);
COMMIT;
SQL

echo "[download-image-iso]   ✓ id=$IMAGE_ID ok ($(human_size "$size") sur disque)"
exit 0
