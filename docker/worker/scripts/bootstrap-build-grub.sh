#!/bin/bash
# Build GRUB EFI custom : http builtin + grub-early.cfg embedded.
# Chargeurs x86_64 et ARM64 signés MOK selon la configuration.
# Idempotent : skip si binaire existe ET grub-early.cfg pas plus récent.
# REBUILD=1 force la régénération.
set -euo pipefail

# Legacy one-interface settings do not need a separate tree.
if [[ "${PXE_RUST_GUIDED:-0}" == 1 && -z "${PXE_PROFILE_ADDRESS:-}" && -f /etc/pxe-tools/db.conf ]]; then
    if python3 "$(dirname "${BASH_SOURCE[0]}")/boot-network-files.py" grub; then
        exit 0
    else
        status=$?
        if [[ "$status" != 2 ]]; then exit "$status"; fi
    fi
fi

: "${TFTP_ROOT:=/srv/tftp}"
: "${MOK_DIR:=/etc/pxe-tools/mok}"
: "${BOOTSTRAP_TEMPLATES_DIR:=/opt/pxe-tools/templates}"
: "${BOOTSTRAP_SCRIPTS_DIR:=/opt/pxe-tools/bootstrap}"
: "${REBUILD:=0}"

if [ "${PXE_SERVICE_MANAGER:-}" = systemd ]; then
    python3 "$BOOTSTRAP_SCRIPTS_DIR/validate-native-runtime.py" tftp "$TFTP_ROOT"
    python3 "$BOOTSTRAP_SCRIPTS_DIR/validate-native-runtime.py" mok "$MOK_DIR"
fi

# PXE_IP : IP du serveur TWT Deploy (anciennement ORCHESTRATOR_IP). Settings DB en
# priorité (posée par le wizard /init/network), fallback env legacy. Aligné sur
# render-dnsmasq-conf.sh et render_template.py. Sans cette source, on fail proprement.
DB=$(python3 "${PXE_APP_DIR:-/app}/database_selection.py")
if [ -e /etc/pxe-tools/db.conf ] && [ ! -f "$DB" ]; then
    echo '[bootstrap-grub] Base SQLite configurée absente.' >&2
    exit 1
fi
db_ip_present=0
if [ -f "$DB" ]; then
    db_ip=$(sqlite3 "$DB" "SELECT 'present:' || COALESCE(value,'') FROM settings WHERE key='pxe_ip'" 2>/dev/null) || {
        echo '[bootstrap-grub] Lecture de la base impossible.' >&2; exit 1;
    }
    case "$db_ip" in present:*) PXE_IP="${db_ip#present:}"; db_ip_present=1 ;; esac
fi
# Back-compat env vars : si PXE_IP non posée mais ORCHESTRATOR_IP l'est, hériter.
if [ "$db_ip_present" = 0 ]; then PXE_IP="${PXE_IP:-${ORCHESTRATOR_IP:-}}"; fi
PXE_IP="${PXE_PROFILE_ADDRESS:-${PXE_IP:-}}"
# Pas d'IP serveur PXE (bootstrap initial AVANT l'étape réseau du wizard, ou
# après un factory reset qui vide settings) → on SKIP proprement. Le GRUB EFI
# embarque l'IP, donc inutile/impossible de le builder maintenant ; le wizard
# (/init/complete) et applyConfig réenqueuent build_grub une fois l'IP posée.
if [ -z "${PXE_IP:-}" ]; then
    echo "[bootstrap-grub] PXE_IP absente (settings/env) → skip ; build différé après config réseau."
    exit 0
fi
# Export les 2 noms : nouveau (PXE_IP) + legacy (ORCHESTRATOR_IP) pour les
# templates Jinja2 et scripts shell pas encore renommés.
export PXE_IP ORCHESTRATOR_IP="$PXE_IP"

. "$BOOTSTRAP_SCRIPTS_DIR/lib-mok-dir.sh"
enter_mok_dir "$MOK_DIR"
EARLY_CFG=grub-early.cfg

mkdir -p "$TFTP_ROOT"

# Render grub-early.cfg avec PXE_IP courant
echo "[bootstrap-grub] Rendering grub-early.cfg..."
python3 "$BOOTSTRAP_SCRIPTS_DIR/render_template.py" \
    "$BOOTSTRAP_TEMPLATES_DIR/grub-early.cfg.j2" \
    "$EARLY_CFG"

# Modules essentiels — équivalent orchestrator_grub_modules dans defaults Ansible
GRUB_MODULES=(all_video boot cat chain configfile echo efifwsetup efinet ext2 fat font gettext gfxmenu gfxterm gzio halt help http iso9660 keystatus linux loadenv loopback ls memdisk minicmd net normal part_gpt part_msdos png reboot regexp search search_fs_file search_fs_uuid search_label sleep test tftp true video)

# build_one_arch <grub_arch> <output_basename> <sign:0|1> <module_directory> [debian_signed_grub]
#   <grub_arch>     : x86_64-efi | arm64-efi (passé à grub-mkimage -O)
#   <output_basename> : grubx64.efi pour le chargeur appelé par shim,
#                       grubaa64.efi avec shim ARM64, grubnetaa64.efi sans shim.
#   L’entrée DHCP x86 grubnetx64.efi est réservée au shim signé Microsoft.
#   <sign>          : 1 → sbsign avec MOK, 0 → laisser non signé
build_one_arch() {
    local grub_arch="$1" out_name="$2" sign="$3"
    local out_path="$TFTP_ROOT/$out_name"
    local unsigned="${out_name}.unsigned"
    local pkg_dir="$4" debian_signed_grub="${5:-}"

    if [ ! -d "$pkg_dir" ]; then
        echo "[bootstrap-grub] WARN: paquet grub $grub_arch absent ($pkg_dir) — skip" >&2
        return 0
    fi

    local needs_rebuild=0
    if [ "$REBUILD" = "1" ]; then
        needs_rebuild=1
    elif [ ! -f "$out_path" ]; then
        needs_rebuild=1
    elif [ "$EARLY_CFG" -nt "$out_path" ]; then
        needs_rebuild=1
    fi

    if [ "$needs_rebuild" = "1" ]; then
        echo "[bootstrap-grub] Building $out_name ($grub_arch, TFTP from $PXE_IP)..."
        local -a sbat_args=() sbat_source_args=()
        if [ "$sign" = "1" ]; then
            if [ -n "$debian_signed_grub" ]; then
                local module_version
                module_version=$(cat "${debian_signed_grub%/*}/grub.version")
                sbat_source_args=(--signed-efi "$debian_signed_grub" --module-version "$module_version")
            fi
            python3 "$BOOTSTRAP_SCRIPTS_DIR/extract-grub-sbat.py" "${sbat_source_args[@]}" > grub-sbat.csv
            sbat_args=(--sbat grub-sbat.csv)
        fi
        "$grub_mkimage" \
            -O "$grub_arch" \
            -d "$pkg_dir" \
            -o "$unsigned" \
            -p "(tftp,$PXE_IP)/grub" \
            -c "$EARLY_CFG" \
            "${sbat_args[@]}" \
            "${GRUB_MODULES[@]}"

        if [ "$sign" = "1" ]; then
            if [ -n "$debian_signed_grub" ]; then
                python3 "$BOOTSTRAP_SCRIPTS_DIR/extract-grub-sbat.py" \
                    --signed-efi "$debian_signed_grub" --match-nx-compat "$unsigned"
            fi
            echo "[bootstrap-grub] Signing $out_name with MOK..."
            sbsign \
                --key MOK.key \
                --cert MOK.pem \
                --output "$out_path" \
                "$unsigned"
            echo "[bootstrap-grub] Verifying signature $out_name..."
            sbverify --cert MOK.pem "$out_path"
        else
            # A move would keep the work directory's SELinux type, unreadable by dnsmasq.
            cp "$unsigned" "$out_path.new"
            mv -f "$out_path.new" "$out_path"
            echo "[bootstrap-grub] $out_name livré non signé (Secure Boot ARM non géré)"
        fi
        rm -f "$unsigned"
    else
        echo "[bootstrap-grub] $out_path à jour, skip rebuild"
    fi

    # Modules runtime de l'arch (chargés par le binaire EFI via TFTP). Ils doivent venir
    # du même paquet GRUB que le binaire qu'on vient de construire : le volume TFTP
    # survit aux changements d'image, et après un changement de version de GRUB (2.06 →
    # 2.12 avec Debian 13) un binaire neuf chargerait sinon les anciens .mod restés là.
    if [ "$needs_rebuild" = "1" ] || [ ! -d "$TFTP_ROOT/grub/$grub_arch" ]; then
        echo "[bootstrap-grub] Copying GRUB runtime modules ($grub_arch)..."
        mkdir -p "$TFTP_ROOT/grub"
        rm -rf "${TFTP_ROOT:?}/grub/$grub_arch"
        cp -r "$pkg_dir" "$TFTP_ROOT/grub/"
    fi
}

x86_modules=/usr/lib/grub/x86_64-efi
grub_stage=''
arm_stage=''
tmp_shim=''
cleanup() {
    if [[ -n "$grub_stage" ]]; then rm -rf -- "$grub_stage"; fi
    if [[ -n "$arm_stage" ]]; then rm -rf -- "$arm_stage"; fi
    if [[ -n "$tmp_shim" ]]; then rm -f -- "$tmp_shim"; fi
}
trap cleanup EXIT
x86_signed_grub=''
host_arch=$(dpkg --print-architecture)
host_suite=''
if [ "${PXE_SERVICE_MANAGER:-}" = systemd ]; then
    host_suite=$(/bin/sh "$BOOTSTRAP_SCRIPTS_DIR/host-base.sh" --detect)
fi
grub_mkimage=$(command -v grub-mkimage || command -v grub2-mkimage || echo grub-mkimage)
# Neither ARM64 nor RPM hosts carry x86 boot files that trust Debian kernels.
if [ "$host_arch" = arm64 ] || [[ "$host_suite" == rpm:* ]]; then
    : "${DEBIAN_ARCHIVE_KEYRING=/usr/share/keyrings/debian-archive-keyring.gpg}"
    grub_stage=$(mktemp -d /run/pxe-grub-amd64.XXXXXXXX)
    python3 "$BOOTSTRAP_SCRIPTS_DIR/prepare-debian-shim.py" "$grub_stage" "$DEBIAN_ARCHIVE_KEYRING" --with-grub
    x86_modules="$grub_stage/x86_64-efi"
    x86_signed_grub="$grub_stage/grubnetx64.efi.signed"
fi

# Keep shim at the DHCP entry point and the MOK-signed GRUB at the name shim
# expects. Older builds put GRUB at the shim path; restore shim only after the
# new loader has been built and signed successfully.
build_one_arch x86_64-efi grubx64.efi 1 "$x86_modules" "$x86_signed_grub"
if [ ! -f "$TFTP_ROOT/grubx64.efi" ]; then
    echo '[bootstrap-grub] ERREUR : GRUB signé indisponible.' >&2
    exit 1
fi
if [ -n "$grub_stage" ]; then
    python3 "$BOOTSTRAP_SCRIPTS_DIR/prepare-debian-shim.py" --publish-pair "$grub_stage" "$TFTP_ROOT"
elif [[ "$host_suite" == ubuntu:* ]]; then
    : "${DEBIAN_ARCHIVE_KEYRING=/usr/share/keyrings/debian-archive-keyring.gpg}"
    python3 "$BOOTSTRAP_SCRIPTS_DIR/prepare-debian-shim.py" "$TFTP_ROOT" "$DEBIAN_ARCHIVE_KEYRING"
else
    shim=/usr/lib/shim/shimx64.efi.signed
    if [ ! -f "$shim" ]; then
        echo '[bootstrap-grub] ERREUR : shim indisponible.' >&2
        exit 1
    fi
    tmp_shim=$(mktemp "$TFTP_ROOT/.shim.XXXXXXXX")
    cp "$shim" "$tmp_shim"
    chmod 0644 "$tmp_shim"
    mv -f -- "$tmp_shim" "$TFTP_ROOT/grubnetx64.efi"
    tmp_shim=''
fi

arm_secure_boot="${PXE_ARM64_SECURE_BOOT:-}"
if [[ -z "$arm_secure_boot" && "${PXE_RUST_GUIDED:-0}" == 1 && "$host_arch" == arm64 ]]; then
    arm_secure_boot=1
fi
if [[ "$arm_secure_boot" == 1 ]]; then
    : "${DEBIAN_ARCHIVE_KEYRING=/usr/share/keyrings/debian-archive-keyring.gpg}"
    arm_stage=$(mktemp -d /run/pxe-grub-arm64.XXXXXXXX)
    python3 "$BOOTSTRAP_SCRIPTS_DIR/prepare-debian-shim.py" "$arm_stage" "$DEBIAN_ARCHIVE_KEYRING" \
        --architecture arm64 --with-grub
    build_one_arch arm64-efi grubaa64.efi 1 "$arm_stage/arm64-efi" "$arm_stage/grubnetaa64.efi.signed"
    sbverify --cert MOK.pem "$TFTP_ROOT/grubaa64.efi"
    python3 "$BOOTSTRAP_SCRIPTS_DIR/prepare-debian-shim.py" --publish-pair "$arm_stage" "$TFTP_ROOT" \
        --architecture arm64
else
    build_one_arch arm64-efi grubnetaa64.efi 0 /usr/lib/grub/arm64-efi
fi

echo "[bootstrap-grub] OK"
