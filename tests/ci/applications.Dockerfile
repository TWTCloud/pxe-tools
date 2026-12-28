FROM debian:13

ENV container=docker
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ansible-core ca-certificates docker.io docker-compose procps \
        python3-jsonschema python3-requests systemd-sysv \
    && rm -rf /var/lib/apt/lists/*
