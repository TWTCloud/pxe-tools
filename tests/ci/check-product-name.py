#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OLD_NAME = re.compile(r"\bpxe(?:\s+|&nbsp;|&#160;|&#xa0;)tools\b", re.IGNORECASE)
EXCLUDED = (
    # Published release notes preserve the name used at release.
    "docs/releases/**",
    # Packaging, published changelogs and installation scripts belong to the separate rollout.
    "packaging/**",
    "server/packaging/**",
    "docker/pxe-tools/Dockerfile",
    "docker/pxe-tools/init/render-dnsmasq-conf.sh",
    "docker/worker/scripts/docker-update.py",
    "docker/worker/templates/preseed.php.j2",
    "docker/worker/templates/pxe-postboot.service.j2",
    "server/assets/pxe/esp-sync.sh",
    "server/assets/pxe/first-boot.sh",
    "server/assets/pxe/target-primary.sh",
    "server/src/preseed.rs",
    "server/src/preseed/network.rs",
    "tests/support/windows-pxe/install-fixture.ps1",
    "tests/support/windows-pxe/prepare-winpe.ps1",
    "tools/windows-pxe/bootstrap.cmd",
    "tools/windows-pxe/pxe-tools-ssh.ps1",
    "tools/windows-pxe/pxe-winpe.c",
    "tools/windows-pxe/start.cmd",
    "tools/windows-pxe/unattend.xml",
    # This file contains the literal exceptions listed below.
    "tests/ci/check-product-name.py",
)
ALLOWED = {
    # Certificate subjects, firewall ownership and Git author identity must stay stable.
    "docker/worker/scripts/bootstrap-generate-mok.sh": ("PXE Tools MOK",),
    "docker/worker/scripts/manage-pxe-pki.py": ("PXE Tools Local Root",),
    "docker/worker/scripts/iso-share.py": ("'PXE Tools NFS'",),
    "app/repository_scope.py": ("user.name=PXE Tools",),
    # Package-maintainer metadata and fixtures describing legacy ownership or signed metadata.
    ".github/workflows/apt-package-candidate.yml": ("--maintainer 'PXE Tools <security@pxetools.com>'",),
    "tests/integration/test_native_ansible_systemd.py": ("'PXE Tools <security@pxetools.com>'",),
    "tests/integration/test_apt_release_candidate.sh": ("s/PXE Tools release candidate/PXE Tools modified candidate/",),
    "tests/unit/test_native_ownership_provenance.py": ("PXE Tools remote SSH",),
    "tests/unit/test_remote_ssh_packaging.py": ("PXE Tools remote SSH",),
    "tests/unit/test_rpm_package.py": ("PXE Tools remote SSH",),
    "tests/unit/test_iso_share.py": ("'PXE Tools NFS'", "any('PXE Tools' in rule"),
    # Both sides of the visual comparison use the same synthetic media digest.
    "tools/ui-audit/seed.py": ("Synthetic Windows Server ISO for the PXE Tools UI audit",),
}

files = subprocess.run(
    ["git", "grep", "--untracked", "-zilI", "pxe", "--", ".",
     *(f":(exclude,glob){path}" for path in EXCLUDED)],
    cwd=ROOT, capture_output=True,
)
if files.returncode not in (0, 1):
    sys.exit(files.stderr.decode(errors="replace").strip())

failed = False
for name in filter(None, files.stdout.decode().split("\0")):
    source = (ROOT / name).read_text(errors="replace")
    for allowed in ALLOWED.get(name, ()):
        source = source.replace(allowed, " " * len(allowed))
    for match in OLD_NAME.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        print(f"{name}:{line}: use TWT Deploy", file=sys.stderr)
        failed = True

sys.exit(failed)
