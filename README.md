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
| Red Hat Enterprise Linux | 9 | 9.9 on amd64, with an earlier beta |
| Windows | 10 and 11, x86-64 | Windows 11 Pro, with an earlier beta |
| Windows Server | 2022 and 2025, x86-64 | 2025 on amd64 (evaluation edition) |
| AlmaLinux, Rocky Linux | 8, 9, 10 | AlmaLinux 10 on amd64 |
| CentOS Stream | 9, 10 | Not tested |
| Proxmox VE | 9.2 and later | Not tested |

“Not tested” means that the feature is in the console, but that no complete
installation is recorded.

- Debian installs in BIOS or UEFI mode. The other systems need a client in UEFI
  mode and a disk that reports a serial number.
- For Secure Boot with Debian, first enroll the key of your server on each x86
  client. Turn Secure Boot off on arm64 clients, and on clients that install
  another Linux system.
- For RHEL, provide the DVD or a Red Hat token. For Windows 10 and 11, provide
  the ISO or a Microsoft link. For Windows Server, TWT Deploy can download the
  evaluation ISO.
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
- With the Ansible module, a playbook can run after a Debian or Windows Server
  installation.

## Install

Start on an isolated test network. Use a Linux host with an interface and a
subnet that reach the PXE clients. Confirm the network and existing DHCP setup
before enabling the PXE service or DHCP proxy. With Docker, the appliance uses
the host network. [Network setup guide](docs/network-onboarding.md)

### APT on Debian 13

Download the [public signing key](https://packages.pxetools.com/pxe-tools-archive-keyring.gpg)
and check its primary fingerprint before using it.

```sh
sudo apt update
sudo apt install --no-install-recommends ca-certificates curl gpg
curl -fsSLo pxe-tools-archive-keyring.gpg https://packages.pxetools.com/pxe-tools-archive-keyring.gpg
gpg --show-keys --fingerprint pxe-tools-archive-keyring.gpg
```

Expected fingerprint

```text
1741 0C3B 457E 5742 5728 1551 CFC3 5C53 6A61 C3CF
```

On a new server, add the signed repository after verifying the fingerprint.
Use these commands once the first TWT Deploy packages are available in the
Stable channel. If the repository is already configured, keep its existing
source and signing key, and start at `sudo apt update`.

```sh
sudo install -D -m 0644 pxe-tools-archive-keyring.gpg /etc/apt/keyrings/pxe-tools-archive-keyring.gpg
sudo tee /etc/apt/sources.list.d/pxe-tools.sources >/dev/null <<'EOF'
Types: deb
URIs: https://packages.pxetools.com/apt
Suites: stable
Components: main
Signed-By: /etc/apt/keyrings/pxe-tools-archive-keyring.gpg
EOF
sudo apt update
sudo apt install --no-install-recommends twt-deploy
sudo twt-deploy setup
```

Open the HTTPS link shown by `setup` and enter the setup code. After
installing the appliance, you can add the [optional Ansible module](modules/ansible/NATIVE.md)
with `sudo apt install --no-install-recommends twt-deploy-ansible`.

### APT Test channel

The Test channel receives a package for each change merged into `main`, before
it is validated. Use it on a test server only. In the existing APT source, set
`Suites: test` in a `.sources` file or replace `stable main` with `test main` in a
`.list` file, then run `sudo apt update`. Keep the repository URL and signing key.
Keep a single source for the package repository. If your console shows **Paramètres →
Mises à jour → Canal de mise à jour**, use that setting instead. Going back to
Stable keeps the installed version until a newer Stable version is available.
[APT channel guide](docs/apt-channels.md)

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
