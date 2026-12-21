# PXE Tools

[Lire en français](README.fr.md) · [Project website](https://www.pxetools.com/)

PXE Tools provides a web console for discovering machines and provisioning
Debian over the network. The appliance includes PXE services, the console,
and a worker. Ansible is available as an optional module.

**Status · Beta.** The server packages are tested on Debian 13 amd64 and
arm64. The Docker images are built and tested for Linux amd64 and arm64.
An isolated arm64 server has provisioned an amd64 BIOS client with Debian 13.
See the [native installation guide](docs/native-preparation.md) for the tested
scope and Secure Boot requirements.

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

After verifying the fingerprint, add the signed repository and install the
package. Stable is the default channel and currently distributes beta releases.

```sh
sudo install -m 0644 pxe-tools-archive-keyring.gpg /usr/share/keyrings/pxe-tools-archive-keyring.gpg
echo 'deb [signed-by=/usr/share/keyrings/pxe-tools-archive-keyring.gpg] https://packages.pxetools.com/apt/ stable main' | sudo tee /etc/apt/sources.list.d/pxe-tools.list >/dev/null
sudo apt update
sudo apt install --no-install-recommends pxe-tools
sudo pxe-tools setup
```

Open the HTTPS link shown by `setup` and enter the setup code. After
installing the appliance, you can add the [optional Ansible module](modules/ansible/NATIVE.md)
with `sudo apt install --no-install-recommends pxe-tools-ansible`.

### APT Test channel

Once Test is available, select it on a validation host under **Paramètres →
Mises à jour → Canal de mise à jour** in a console version with the selector. To subscribe
through the command line, change the existing PXE Tools source from
`stable main` to `test main` (or use `Suites: test` in a `.sources` file).
Keep the repository URL and `signed-by` key, and run `sudo apt update`.
Use a single PXE Tools suite in the system APT sources. Switching the console
back to Stable keeps the installed version until a newer Stable is available.

For a release candidate, install its exact Debian version with
`sudo apt install "pxe-tools=VERSION"`. If you use Ansible, request
`"pxe-tools-ansible=VERSION"` in the same command. After validation, William
runs **Promote APT version** on `main` with that exact version. The workflow
publishes the tested packages to Stable and creates the GitHub release.
[APT channel guide](docs/apt-channels.md)

### Docker Compose on Linux

Use the Compose file and image from the same beta release.

```sh
git clone --branch v0.1.0-beta57 --depth 1 https://github.com/TWTCloud/pxe-tools.git
cd pxe-tools
export PXE_TOOLS_IMAGE=ghcr.io/twtcloud/pxe-tools:v0.1.0-beta57
docker pull "$PXE_TOOLS_IMAGE"
docker compose -f compose/docker-compose.yml up -d
```

Once the container has initialized, read its setup code.

```sh
docker compose -f compose/docker-compose.yml exec pxe-tools cat /run/pxe-tools-guided/setup-code
```

Open `https://<server-ipv4>/admin/` and enter the setup code. Store backups
of the database, encryption key, and persistent files together.
[Backup and restore guide](docs/backup-restore.md)

PXE Tools checks for updates at startup. The setup assistant can show a newer
version before the first account is created. For APT it offers the server
commands, and administrators can also use **Settings → Updates** after signing in.
For Docker, the console proposes an image published for the host architecture
and shows how to update the existing Compose service from the Docker host.

## Releases and sources

- [Latest APT release](https://github.com/TWTCloud/pxe-tools/releases/latest) with release notes, packages, and checksums.
- [Docker source offers for v0.1.0-beta57](https://github.com/TWTCloud/pxe-tools/releases/tag/v0.1.0-beta57) for the published container images.
- [GitHub Container Registry](https://github.com/orgs/TWTCloud/packages/container/package/pxe-tools) with the published images.
- [Bundled helper sources and relinking materials](https://github.com/TWTCloud/pxe-tools/releases/tag/sources-2026-11-12) for the static utilities included in the distributions.

## Documentation and support

- [Operations guide](docs/operations.md) covers initial setup, networking, updates, media storage, and recovery.
- [API and access guide](docs/access-api.md) covers accounts, permissions, and API tokens.
- [OpenID Connect sign-in guide](docs/connexion-oidc.md) (in French) covers Keycloak, Authentik, Authelia and Cloudflare Access sign-in, and the break-glass account.
- [Issues](https://github.com/TWTCloud/pxe-tools/issues) for reproducible bugs and project feedback.
- [Security policy](SECURITY.md) for private vulnerability reports.
- [Contributing](CONTRIBUTING.md) for change and test instructions.

## License

The PXE Tools core is licensed under the [GNU LGPL version 3](COPYING.LESSER),
read together with the [GNU GPL version 3](COPYING). Bundled third-party
components keep their respective licenses and notices.
[Third-party inventory](THIRD-PARTY.md)
