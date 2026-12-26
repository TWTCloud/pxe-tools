# SPDX-License-Identifier: LGPL-3.0-only
# Signing and indexing tools for build-repository.py. Run it with --network none:
# the signing subkey then only meets the packages it signs.
FROM almalinux:10@sha256:ccf217024b3d5e268cc208d1edb384a1edee6359370cf6ea1ecbc42254e57375
RUN dnf -y install createrepo_c gnupg2 python3 rpm-sign && dnf clean all
