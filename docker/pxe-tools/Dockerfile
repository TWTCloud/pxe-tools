# PXE Tools — image appliance unique
# Les services PXE et le worker tournent sous s6-overlay v3 dans un conteneur,
# network_mode: host. Rust sert le trafic HTTP et HTTPS.
# Construction locale et candidat de publication multiarchitecture.

FROM debian:trixie-slim AS appliance

ENV DEBIAN_FRONTEND=noninteractive

# ----------------------------------------------------------------------------
# Paquets système — tout ce que faisaient les 4 images custom précédentes
# ----------------------------------------------------------------------------
RUN set -eu; \
    case "$(dpkg --print-architecture)" in \
        amd64) set -- grub-efi-amd64-bin grub-efi-amd64-signed shim-signed ;; \
        arm64) set -- grub-efi-arm64-bin ;; \
        *) echo 'Supported server architectures are amd64 and arm64.' >&2; exit 1 ;; \
    esac; \
    apt-get update && apt-get install -y --no-install-recommends \
    # DHCP/TFTP
    dnsmasq \
    iproute2 \
    # Worker runtime
    python3 \
    python3-jinja2 \
    # libsodium bindings pour app/crypto.py (déchiffrement vault_password)
    python3-nacl \
    # zone.tab : contrôle des fuseaux horaires saisis.
    tzdata \
    # Les runtimes Ansible sont installés séparément par choix explicite.
    openssh-client \
    sshpass \
    sqlite3 \
    # Git client utilisé par les fonctions de synchronisation configurées
    git \
    # Téléchargements & crypto
    wget \
    curl \
    ca-certificates \
    openssl \
    # gpgv : vérif d'intégrité des images OS (F-05, lib-image-verify.sh).
    gpgv \
    # debian-archive-keyring (F-05) : fournit /usr/share/keyrings/debian-archive-keyring.gpg
    # qui signe l'InRelease des suites → racine de confiance du netboot Debian.
    debian-archive-keyring \
    # ISO extraction pour catalogue v2 (Debian/Ubuntu netinst → vmlinuz+initrd).
    # Fournit `7z` ; p7zip-full n'est plus qu'un paquet de transition vers 7zip.
    7zip xorriso wimtools \
    # Templates / envsubst
    gettext-base \
    # GRUB EFI signé MOK
    "$@" \
    sbsigntool \
    mokutil \
    # PXE BIOS bootloader + modules
    pxelinux \
    syslinux-common \
    syslinux-efi \
    # Spec H — iPXE chainload (HTTP boot natif). Fournit ipxe.efi (UEFI),
    # undionly.kpxe (BIOS PXE legacy), ipxe.lkrn (kernel chargeable depuis
    # pxelinux). Optionnel runtime : activé via Setting ipxe_enabled.
    ipxe \
    # Manipulation initrd
    cpio \
    # Décompression s6-overlay tarball
    xz-utils \
    && rm -rf /var/lib/apt/lists/*

# Aucun Ansible ni collection n’est inclus dans cette image de base.

# ----------------------------------------------------------------------------
# s6-overlay v3 — process supervisor multi-service
# ----------------------------------------------------------------------------
ARG S6_OVERLAY_VERSION=3.2.0.0
# SHA256 épinglés (release officielle v3.2.0.0). On FIGE le hash dans l'image
# versionnée au lieu de re-télécharger le .sha256 voisin de la release : un
# attaquant capable de substituer le tarball (asset GitHub compromis, MITM du
# réseau CI, cache GitHub Actions empoisonné) substituerait aussi son .sha256
# → vérif au vert. Le hash figé, lui, casse le build dans ces trois cas.
# Au bump de S6_OVERLAY_VERSION, vérifier les empreintes officielles des trois archives.
ARG S6_OVERLAY_NOARCH_SHA256=4b0c0907e6762814c31850e0e6c6762c385571d4656eb8725852b0b1586713b6
ARG S6_OVERLAY_X86_64_SHA256=ad982a801bd72757c7b1b53539a146cf715e640b4d8f0a6a671a3d1b560fe1e2
ARG S6_OVERLAY_AARCH64_SHA256=868973e98210257bba725ff5b17aa092008c9a8e5174499e38ba611a8fc7e473
ADD https://github.com/just-containers/s6-overlay/releases/download/v${S6_OVERLAY_VERSION}/s6-overlay-noarch.tar.xz /tmp/
RUN set -eu; \
    case "$(dpkg --print-architecture)" in \
        amd64) s6_arch=x86_64; s6_sha="$S6_OVERLAY_X86_64_SHA256" ;; \
        arm64) s6_arch=aarch64; s6_sha="$S6_OVERLAY_AARCH64_SHA256" ;; \
        *) exit 1 ;; \
    esac; \
    archive="/tmp/s6-overlay-$s6_arch.tar.xz"; \
    curl --proto '=https' --proto-redir '=https' -fsSL \
        "https://github.com/just-containers/s6-overlay/releases/download/v$S6_OVERLAY_VERSION/s6-overlay-$s6_arch.tar.xz" \
        -o "$archive"; \
    echo "${S6_OVERLAY_NOARCH_SHA256}  /tmp/s6-overlay-noarch.tar.xz" | sha256sum -c - \
    && echo "$s6_sha  $archive" | sha256sum -c - \
    && tar -C / -Jxpf /tmp/s6-overlay-noarch.tar.xz \
    && tar -C / -Jxpf "$archive" \
    && rm /tmp/s6-overlay-*.tar.xz

# Licences et notices des composants redistribués avec cette image.
COPY LICENSE LICENSE_ADDITIONAL_TERMS THIRD-PARTY.md /usr/share/doc/pxe-tools/
COPY third_party/licenses/ /usr/share/doc/pxe-tools/licenses/

# s6-overlay env :
#   S6_KEEP_ENV=1                 → propage les vars d'env depuis docker run vers les services
#   S6_BEHAVIOUR_IF_STAGE2_FAILS=2 → si un oneshot fail, arrête le container (au lieu de continuer en zombie)
#   S6_CMD_WAIT_FOR_SERVICES_MAXTIME=0 → s6 attend indéfiniment les longruns (pas de timeout boot)
ENV S6_KEEP_ENV=1 \
    S6_BEHAVIOUR_IF_STAGE2_FAILS=2 \
    S6_CMD_WAIT_FOR_SERVICES_MAXTIME=0 \
    S6_VERBOSITY=1

# Les clés MOK sont générées par instance, jamais lors du build de l'image.

# ----------------------------------------------------------------------------
# Binaires statiques (smartctl, badblocks, dmidecode) — servis sous
# /static-bin/ et téléchargés par discover.sh / disktest.sh / wipe.sh dans le
# busybox d-i (qui n'a aucun de ces outils en natif).
# ----------------------------------------------------------------------------
COPY docker/pxe-tools/static-bin/ /srv/http/static-bin/
RUN find /srv/http/static-bin/ -type f ! -name '*.md' -exec chmod +x {} \; \
    && chown -R root:root /srv/http/static-bin/ \
    && chmod -R go-w /srv/http/static-bin/

# ----------------------------------------------------------------------------
# Keyrings de confiance pour la vérif d'intégrité des images OS (F-05) : clés CD
# Debian/Ubuntu officielles, épinglées et dé-armurées (committées), qui signent
# les SHA256SUMS des ISO/firmware. Le netboot Debian utilise debian-archive-keyring
# (apt, ci-dessus). Provenance + fingerprints : docker/pxe-tools/keyrings/README.md.
COPY docker/pxe-tools/keyrings/*.gpg /usr/share/keyrings/pxe/

# ----------------------------------------------------------------------------
# Config dnsmasq (template envsubst, repris du Dockerfile dnsmasq actuel)
# Le .tmpl vit hors de /etc/dnsmasq.d/ pour ne pas être lu par dnsmasq
# (qui charge tous les fichiers du dir, peu importe l'extension).
# render-dnsmasq-conf.sh substitue puis écrit /etc/dnsmasq.d/pxe.conf.
# ----------------------------------------------------------------------------
COPY docker/dnsmasq/pxe.conf.tmpl /opt/pxe-tools/dnsmasq/pxe.conf.tmpl
COPY docker/dnsmasq/dhcp-hook.sh  /usr/local/bin/dhcp-hook.sh
COPY docker/dnsmasq/dnsmasq-tail.sh /usr/local/bin/dnsmasq-tail.sh
RUN chmod +x /usr/local/bin/dhcp-hook.sh /usr/local/bin/dnsmasq-tail.sh
RUN cat > /etc/dnsmasq.conf <<'EOF'
conf-dir=/etc/dnsmasq.d/
EOF

# ----------------------------------------------------------------------------
# Volumes persistants (mountés via docker-compose)
# ----------------------------------------------------------------------------
RUN mkdir -p \
        /var/lib/pxe-tools \
        /var/lib/pxe-tools/tls \
        /var/lib/pxe-tools/postboot \
        /etc/pxe-tools/mok \
        /srv/http \
        /srv/http/netboot \
        /srv/tftp \
    && chown -R www-data:www-data /var/lib/pxe-tools \
    && chown root:root /srv/http /srv/http/netboot \
    && chmod 0755 /srv/http /srv/http/netboot \
    && printf 'pxe-netboot-root-v1\n' > /srv/http/.pxe-netboot-root-v1 \
    && chmod 0644 /srv/http/.pxe-netboot-root-v1 \
    && chmod 0750 /var/lib/pxe-tools/postboot
# Note : /srv/tftp reste root:root. Le container tourne déjà en root pour pouvoir
# bind dnsmasq sur :67/:69 via network_mode: host, donc pas besoin de drop privs.

# ----------------------------------------------------------------------------
# Env defaults — peuvent être override par docker-compose
# ----------------------------------------------------------------------------
ENV PXE_DB_PATH=/var/lib/pxe-tools/pxe-tools.sqlite \
    PXE_TOOLS_DATA_DIR=/var/lib/pxe-tools \
    BOOTSTRAP_SCRIPTS_DIR=/opt/pxe-tools/scripts \
    BOOTSTRAP_TEMPLATES_DIR=/opt/pxe-tools/templates \
    MOK_DIR=/etc/pxe-tools/mok \
    TLS_DIR=/var/lib/pxe-tools/tls \
    TFTP_ROOT=/srv/tftp \
    HTTP_ROOT=/srv/http \
    PXE_SERVICE_MANAGER=s6 \
    ANSIBLE_WORKDIR=/home/ansible/ansible \
    WORKER_POLL_S=5 \
    PYTHONUNBUFFERED=1 \
    DEBIAN_DEFAULT_VERSION=trixie \
    DEBIAN_ARCH=amd64 \
    DEBIAN_MIRROR=http://deb.debian.org/debian \
    DEBIAN_FIRMWARE_BASE=https://cdimage.debian.org/cdimage/firmware \
    KERNEL_OPTS="language=fr country=FR locale=fr_FR.UTF-8 keymap=fr ipv6.disable=1" \
    BIOS_BOOTLOADER=lpxelinux.0 \
    UEFI_BOOTLOADER=grubnetx64.efi \
    UEFI_ENABLED=true
# Lot 3 Spec B : DEBIAN_VERSIONS et DHCP_MODE retirés — gérés en DB respectivement
# via la table os_images et la setting dhcp_proxy_enabled.

# Compte conservé pour les données et fonctions facultatives existantes. Le container tourne en root
# pour permettre s6-overlay de lancer dnsmasq (bind :67) et le serveur HTTP (bind :80).
ARG ANSIBLE_UID=1001
ARG ANSIBLE_GID=1001
RUN groupadd -g "${ANSIBLE_GID}" ansible \
    && useradd -m -u "${ANSIBLE_UID}" -g ansible -s /bin/bash ansible \
    && mkdir -p /home/ansible/.ssh /home/ansible/ansible \
    && chown -R ansible:ansible /home/ansible \
    && useradd --system --user-group --no-create-home --home-dir /nonexistent \
        --shell /usr/sbin/nologin --comment 'PXE Tools remote SSH' pxe-tools-remote

# Ports déclaratifs. Compose utilise directement le réseau de l’hôte.
EXPOSE 80 67/udp 69/udp 4011/udp

# Healthcheck : PXE HTTP, admin HTTP et admin TLS lorsqu'il est activé.
# start_period long car bootstrap-debian-images peut télécharger ~1.5 GB au 1er boot.
HEALTHCHECK --interval=30s --timeout=10s --start-period=600s --retries=3 \
    CMD /opt/pxe-tools/init/healthcheck.sh || exit 1

# s6-overlay init system
ENTRYPOINT ["/init"]

# The built interface is the same for every architecture.
FROM --platform=$BUILDPLATFORM node:26-trixie-slim AS console-build
WORKDIR /source/console
COPY console/package.json console/package-lock.json ./
RUN npm ci
COPY console/ ./
COPY modules/applications/catalogue/ /source/modules/applications/catalogue/
RUN npm run build

FROM rust:1.96.0-trixie AS rust-build
WORKDIR /source
COPY server/ server/
COPY modules/applications/ modules/applications/
COPY tools/windows-pxe/start.cmd tools/windows-pxe/bootstrap.cmd tools/windows-pxe/winpeshl.ini tools/windows-pxe/unattend.xml tools/windows-pxe/pxe-tools-ssh.ps1 tools/windows-pxe/
COPY app/db/schema.sqlite.sql app/db/schema.sqlite.sql
COPY app/public/favicon.svg app/public/favicon.svg
COPY app/public/fonts/mona-sans-latin-wght-normal.woff2 app/public/fonts/
COPY app/public/img/distros/*.svg app/public/img/distros/
COPY docker/worker/templates/preseed-base.cfg.j2 docker/worker/templates/
COPY docker/pxe-tools/keyrings/pxe-proxmox-release.gpg docker/pxe-tools/keyrings/
COPY packaging/ci/collect-rust-notices.py /source/collect-rust-notices.py
RUN apt-get update && apt-get install -y --no-install-recommends python3 && rm -rf /var/lib/apt/lists/*
RUN rustup component add rust-docs
COPY --from=console-build /source/console/dist/ console/dist/
RUN PXE_TOOLS_REQUIRE_CONSOLE=1 cargo build --locked --release --manifest-path server/Cargo.toml \
    && strip server/target/release/pxe-tools-server \
    && python3 /source/collect-rust-notices.py /source/rust-notices

# Only the assembled runtime is copied into the distributable image. The
# reference implementation never enters a layer of the final image.
FROM appliance AS server-runtime-files
WORKDIR /source
COPY app/ app/
COPY docker/worker/ docker/worker/
COPY docker/pxe-tools/init/ docker/pxe-tools/init/
COPY docker/pxe-tools/s6-rc/ docker/pxe-tools/s6-rc/
COPY server/packaging/ server/packaging/
COPY server/assets/pxe/alpine-* server/assets/pxe/
RUN python3 server/packaging/stage-runtime.py /source /runtime \
    && chmod -R go-w /runtime

FROM debian:trixie-slim AS windows-pxe-build
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64-posix \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /source
COPY tools/windows-pxe/build.sh tools/windows-pxe/pxe-winpe.c tools/windows-pxe/
RUN bash tools/windows-pxe/build.sh /pxe-winpe.exe

FROM appliance AS guided
ENV PXE_RUST_GUIDED=1 PXE_RUST_DIRECT_HTTP=1 TLS_DIR=/var/lib/pxe-tools-tls
COPY packaging/ci/release-version.txt /usr/lib/pxe-tools/release-version.txt
RUN install -d -o root -g root -m 0700 /var/lib/pxe-tools-tls
VOLUME ["/var/lib/pxe-tools-tls"]
COPY --from=rust-build /source/server/target/release/pxe-tools-server /usr/lib/pxe-tools/pxe-tools-server
COPY --from=windows-pxe-build --chmod=0644 /pxe-winpe.exe /srv/http/static-bin/pxe-winpe.exe
COPY --from=rust-build /source/rust-notices/ /usr/share/doc/pxe-tools/rust/
COPY --chmod=0755 server/packaging/start-guided.sh /usr/lib/pxe-tools/start-guided.sh
COPY --from=server-runtime-files /runtime/ /
COPY --from=rust-build /source/modules/applications/ /usr/share/pxe-tools/applications/
RUN cd /usr/share/pxe-tools/applications && sha256sum --strict -c files.sha256 && chmod -R a-w .
EXPOSE 443

FROM guided AS default
ARG PXE_SOURCE_COMMIT=
ENV PXE_SOURCE_COMMIT=$PXE_SOURCE_COMMIT
LABEL org.opencontainers.image.licenses="AGPL-3.0-only"
