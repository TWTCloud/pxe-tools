# SPDX-License-Identifier: LGPL-3.0-only
# Pin Chromium and the font packages through the immutable base image.
FROM mcr.microsoft.com/playwright/python:v1.58.0-noble@sha256:678457c4c323b981d8b4befc57b95366bb1bb6aa30057b1269f6b171e8d9975a

RUN apt-get update \
    && apt-get install -y --no-install-recommends lsof=4.95.0-1build3 \
    && rm -rf /var/lib/apt/lists/* \
    && python -m pip install --no-cache-dir playwright==1.58.0

# Chromium can write its config when Docker runs it with the host's numeric UID.
ENV XDG_CONFIG_HOME=/tmp/pxe-ui-config XDG_CACHE_HOME=/tmp/pxe-ui-cache
