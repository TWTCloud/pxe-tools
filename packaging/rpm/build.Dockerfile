# SPDX-License-Identifier: LGPL-3.0-only
# Build tools for the Enterprise Linux 10 package. The server is compiled here so
# that it only needs this release's glibc; the repository is mounted, not copied.
FROM rust:1.96.0-trixie AS rust

FROM almalinux:10@sha256:ccf217024b3d5e268cc208d1edb384a1edee6359370cf6ea1ecbc42254e57375
RUN dnf -y install gcc git-core python3 rpm-build
COPY --from=rust /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo /usr/local/cargo
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN rustup component add rust-docs
