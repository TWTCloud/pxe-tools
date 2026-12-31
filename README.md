# TWT Deploy

[Lire en français](README.fr.md) · [Project website](https://www.pxetools.com/)

TWT Deploy is a network installation server. Machines boot over the network,
appear in a web console, and are installed from it. The server includes the PXE
services, the console, and a worker. Ansible is an optional module. The console
is in French.

**Status · Beta.** The server runs on Debian 13, amd64 and arm64, from an APT
package. A Docker image is also published, but it is older than the package.
Installations have been tested in virtual machines only. No test on a physical
machine is recorded yet.

## Systems it can install

| System | Versions | Installed and booted in a virtual machine |
| --- | --- | --- |
| Debian | 12, 13, and testing | Debian 13 on amd64 (BIOS, and UEFI with Secure Boot) and arm64 (UEFI) |
| Ubuntu Server | 22.04, 24.04, 26.04 | 24.04 on amd64, with an earlier beta |
| Red Hat Enterprise Linux | 9 and 10, amd64 and arm64 | 9.9 on amd64, with an earlier beta. 10 not tested |
| Windows | 10 and 11, x86-64 | Windows 11 Pro, with an earlier beta |
| Windows Server | 2022 and 2025, x86-64 | 2025 on amd64 (evaluation edition) |
| AlmaLinux, Rocky Linux | 8, 9, 10 | AlmaLinux 10 on amd64 |
| CentOS Stream | 9, 10 | Not tested |
| openSUSE Leap | 16.1, amd64 and arm64 | Not tested |
| SUSE Linux Enterprise Server | 16.0, amd64 and arm64 | Not tested |
| Oracle Linux | 9.9 and 10.3, amd64 and arm64 | Not tested |
| Proxmox VE | 9.2 and later | Not tested |
| Proxmox Backup Server | 4.1 and later in the 4.x series, amd64 | Not tested |
| XCP-ng | 8.3, amd64 | Not tested |

“Not tested” means that the feature is in the console, but that no complete
installation is recorded.

- Debian installs in BIOS or UEFI mode. The other systems need a client in UEFI
  mode. For Proxmox VE and Proxmox Backup Server, select the disk by serial
  number or WWID.
- With Kickstart, choose the language, keyboard, time zone and SSH keys.
  The installer locates the disk by serial number or WWID. You can choose
  plain partitions, LVM or RAID 1. Installation tracking shows the log when
  Anaconda can send it.
- For XCP-ng, download the verified full ISO from the catalog. Set the root
  password and select a disk by serial number or WWID. Use an untagged PXE
  network. If Secure Boot is active, XCP-ng cannot boot and TWT Deploy does not
  start the installation.
- For Secure Boot with Debian or Oracle Linux, first enroll your server’s key
  on the client. The server must provide a signed PXE chain for the client’s
  architecture. See the Linux installer guide.
- For RHEL 9, provide the DVD or a Red Hat token. For RHEL 10, import the
  official DVD with its SHA-256 from the Red Hat portal. Select the target disk
  by serial number or WWID. RHEL 10 on amd64 requires x86-64-v3. Secure Boot
  remains to be tested on both architectures.
- For openSUSE Leap, select the official offline installer in the catalog.
  For SUSE Linux Enterprise Server, provide the official **Full** ISO and its
  SHA-256 from the SUSE download portal. The Full ISO permits installation without
  registration. An Online ISO requires a registration code and uses a different
  workflow. With Agama, select the disk by serial number or WWID. PXE and disk
  boot with Secure Boot remain to be tested.
- For Windows 10 and 11, provide the ISO or a Microsoft link. For Windows
  Server, TWT Deploy can download the evaluation ISO.
- An installation erases the selected disk. With v0.1.0-beta71 and earlier,
  unplug the disks you want to keep before an automated Proxmox VE installation.
  Its installer can pick the wrong disk if the disk names have changed.

More details are in the [Linux installer guide](docs/installateurs-linux-pxe.md)
and the [Windows Server guide](docs/windows-server.md).

## Features

- Machine discovery and hardware inventory.
- Reusable installation models, which can be synchronized with a Git repository.
- Installation of several Debian machines at once.
- Disk tests, disk erasure, rescue mode, restart, and Wake-on-LAN.
- Network boot next to your existing DHCP server, or with the IPv4 DHCP server
  included in TWT Deploy.
- Accounts with permissions, API tokens, and OpenID Connect sign-in. OpenID
  Connect is tested with Keycloak only.
- With the Ansible module, a playbook can run after installing Debian, Ubuntu,
  Windows Server, AlmaLinux, Rocky Linux, CentOS Stream, Fedora, RHEL or
  Oracle Linux. After a timeout, check on the machine that the task has
  finished before retrying. [Ansible module guide](modules/ansible/NATIVE.md)
- The source tree includes Ansible installations for Nextcloud, Dolibarr and
  DocuSeal on Debian 13, Ubuntu 24.04 and 26.04, and Fedora 43 to 45. On Fedora,
  select applications in the same wizard as Kickstart settings and partitioning.
  All six releases use Docker and Compose from their distribution repositories. [Applications playbook](modules/applications/README.md) ·
  [Install applications through the API](docs/access-api.md#installer-une-application-par-lapi)

## Install

Start on an isolated test network. Use a Linux host with an interface and a
subnet that reach the PXE clients. Confirm the network and existing DHCP setup
before enabling the PXE service or DHCP proxy. With Docker, the appliance uses
the host network. [Network setup guide](docs/network-onboarding.md)

Restrict the installation network to machines you intend to install and people
you trust, because network boot traffic is unencrypted.

### APT on Debian 13

Download the Stable public keyring and compare the displayed fingerprints with
the release’s [primary key](packaging/ci/keys/stable/primary.txt) and
[signing subkey](packaging/ci/keys/stable/signing.txt). During renewal the keyring
may also contain the outgoing subkey for the same channel. Check the SHA-256
against the release’s [Stable binary keyring](packaging/ci/keys/stable/archive.gpg).

```sh
sudo apt update
sudo apt install --no-install-recommends ca-certificates curl gpg
curl -fsSLo twt-deploy-stable-archive-keyring.gpg https://packages.pxetools.com/twt-deploy-stable-archive-keyring.gpg
gpg --show-keys --with-subkey-fingerprint twt-deploy-stable-archive-keyring.gpg
sha256sum twt-deploy-stable-archive-keyring.gpg
```

Once verified, add the source when the packages are available in Stable. The `twt-deploy-archive-keyring` dependency
supplies the keyrings and updates them during APT upgrades.

```sh
sudo install -D -m 0644 twt-deploy-stable-archive-keyring.gpg /usr/share/keyrings/twt-deploy-stable-archive-keyring.gpg
sudo tee /etc/apt/sources.list.d/pxe-tools.sources >/dev/null <<'EOF'
Types: deb
URIs: https://packages.pxetools.com/apt
Suites: stable
Components: main
Signed-By: /usr/share/keyrings/twt-deploy-stable-archive-keyring.gpg
EOF
sudo apt update
sudo apt install --no-install-recommends twt-deploy
sudo twt-deploy setup
```

Open the HTTPS link shown by `setup` and enter the setup code. After
installing the appliance, you can add the [optional Ansible module](modules/ansible/NATIVE.md)
with `sudo apt install --no-install-recommends twt-deploy-ansible`.

The signing key changes with beta 74. On a server that is already installed,
run `curl -fsSL https://www.pxetools.com/install.sh | bash` once more, then
update. Without this step, APT refuses the new versions. Keep the
`bash -s -- --test` option for Test. On ARM64, replace the keyring and the
source with the commands above.

### APT Test channel

Use Test on a validation server. For a fresh manual installation, follow the
Stable commands with `Suites: test` and `twt-deploy-test-archive-keyring.gpg` in the
URL, filename and `Signed-By`. Verify the
[primary key](packaging/ci/keys/test/primary.txt) and
[Test subkey](packaging/ci/keys/test/signing.txt) fingerprints and the SHA-256
of the [Test binary keyring](packaging/ci/keys/test/archive.gpg).

On an installed server, use **Paramètres → Mises à jour → Canal de mise à jour**.
From the command line, change both the suite and the `Signed-By` path in the
existing source, then run `sudo apt update`. Keep one source for this repository.
Switching back to Stable keeps the installed version until a newer Stable
version becomes available. [APT channel guide](docs/apt-channels.md)

### Docker Compose on Linux

The Docker image is published for selected versions. Image v0.1.0-beta59
does not include the DHCP server, OpenID Connect sign-in, or
the Windows Server installation described above. Use APT to get them.

Use the Compose file and the image of the same version. Use the
[historical image](https://github.com/orgs/TWTCloud/packages/container/package/pxe-tools)
for beta 59. For a newer [TWT Deploy image](https://github.com/orgs/TWTCloud/packages/container/package/twt-deploy),
update the version and the image name in the commands below.

```sh
export PXE_TOOLS_VERSION=v0.1.0-beta59
git clone --branch "$PXE_TOOLS_VERSION" --depth 1 https://github.com/TWTCloud/twt-deploy.git
cd twt-deploy
export PXE_TOOLS_IMAGE="ghcr.io/twtcloud/pxe-tools:$PXE_TOOLS_VERSION"
docker pull "$PXE_TOOLS_IMAGE"
docker compose -f compose/docker-compose.yml up -d
```

Once the container has initialized, read its setup code.

```sh
docker compose -f compose/docker-compose.yml exec pxe-tools sh -c 'cat /run/pxe-tools*guided/setup-code'
```

Open `https://<server-ipv4>/admin/` and enter the setup code.

### Updates and backups

TWT Deploy checks for updates at startup. With APT, administrators can install
them from the console, or with `sudo apt update` and `sudo apt upgrade`. With
Docker, the console shows how to update the Compose service from the host.

For the package rename, use `apt upgrade` or `apt full-upgrade`.
`apt-get upgrade` holds the old packages at their installed version.
[Package exchange and recovery](docs/apt-upgrade-lifecycle.md#échange-des-paquets)

Back up the database, the encryption key, and the persistent files together.
[Backup and restore guide](docs/backup-restore.md)

## Releases and sources

- [Latest APT release](https://github.com/TWTCloud/twt-deploy/releases/latest) with release notes, packages, and checksums.
- [All releases](https://github.com/TWTCloud/twt-deploy/releases). The release with the same version as a Docker image holds the source offers of that image.
- GitHub Container Registry with the [TWT Deploy images](https://github.com/orgs/TWTCloud/packages/container/package/twt-deploy) and the [historical images](https://github.com/orgs/TWTCloud/packages/container/package/pxe-tools).
- [Bundled helper sources and relinking materials](https://github.com/TWTCloud/twt-deploy/releases/tag/sources-2026-11-12) for the static utilities included in the distributions.

## Documentation and support

Most guides are in French.

- [Internal names after the rename](docs/noms-internes.md#internal-names) explains the identifiers you will still see on the server.
- [Native installation guide](docs/native-preparation.md) covers the Debian package, its paths, and its limits.
- [Operations guide](docs/operations.md) covers initial setup, networking, updates, media storage, and recovery.
- [NFS ISO sharing](docs/partage-nfs-images.md) covers the read-only export and importing an ISO by HTTPS URL and SHA-256.
- [API and access guide](docs/access-api.md) covers accounts, permissions, and API tokens.
- [OpenID Connect sign-in guide](docs/connexion-oidc.md) covers Keycloak, Authentik, Authelia and Cloudflare Access sign-in, and the break-glass account.
- [Issues](https://github.com/TWTCloud/twt-deploy/issues) for reproducible bugs and project feedback.
- [Security policy](SECURITY.md) for private vulnerability reports.
- [Contributing](CONTRIBUTING.md) for change and test instructions.

## License

Copyright (C) 2026 TWT Cloud

TWT Deploy is open source, under version 3 of the
[GNU Affero General Public License](LICENSE) (`AGPL-3.0-only`). If you convey
TWT Deploy, modified or not, or let people use a modified version over a network,
you must offer them its source code.

- **Additional terms:** the installed systems and the files TWT Deploy puts on
  your machines are not covered by this license, and the console keeps
  "Powered by TWT Cloud". See [the full text](LICENSE_ADDITIONAL_TERMS).
- **Source code:** the console links to the source of the version it runs.
- **Earlier versions:** those already published, up to 0.1.0 beta 71 and the test
  builds that followed it, remain under the GNU LGPL version 3. Their packages
  carry the file `COPYING.LESSER`.
- **Third-party components:** each keeps its own license and notices. See the
  [third-party inventory](THIRD-PARTY.md).
