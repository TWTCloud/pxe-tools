FROM debian:13

ENV container=docker
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ansible-core ca-certificates docker.io docker-cli docker-compose procps \
        python3-jsonschema python3-requests systemd-sysv \
    && for program in docker docker-compose tar python3 systemctl ps; do command -v "$program" || exit 1; done \
    && rm -rf /var/lib/apt/lists/*
