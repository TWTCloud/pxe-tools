ARG BASE=debian:13
FROM ${BASE}

ENV container=docker
RUN if command -v apt-get >/dev/null; then \
        echo 'APT::Install-Recommends "false";' > /etc/apt/apt.conf.d/99-sans-recommandations; \
        apt-get update \
        && apt-get install -y --no-install-recommends \
           ansible-core ca-certificates procps python3-jsonschema python3-requests systemd-sysv \
        && rm -rf /var/lib/apt/lists/*; \
    else \
        dnf install -y ansible-core ca-certificates procps-ng python3-jsonschema \
           python3-libdnf5 python3-requests systemd \
        && dnf clean all; \
    fi
