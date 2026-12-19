# PXE Tools

[Read in English](README.md) · [Site du projet](https://www.pxetools.com/)

PXE Tools fournit une console web pour découvrir des machines et installer
Debian par le réseau. L’appliance réunit les services PXE, la console et un
worker. Ansible est disponible sous forme de module facultatif.

**Statut · Bêta.** Les paquets serveur sont testés sur Debian 13 amd64 et
arm64. Les images Docker sont construites et testées pour Linux amd64 et
arm64. Sur un banc isolé, un serveur arm64 a installé Debian 13 sur un client
BIOS amd64. Le [guide d’installation native](docs/native-preparation.md) indique
le périmètre testé et les prérequis de Secure Boot.

## Installation

Commencez sur un réseau de test isolé. Utilisez un hôte Linux avec une
interface et un sous-réseau qui desservent les clients PXE. Confirmez le réseau
et la configuration DHCP existante avant d’activer le service PXE ou le proxy
DHCP. Avec Docker, l’appliance utilise le réseau de l’hôte.
[Guide de configuration réseau](docs/network-onboarding.md)

### APT sur Debian 13

Téléchargez la [clé publique de signature](https://packages.pxetools.com/pxe-tools-archive-keyring.gpg)
et vérifiez son empreinte principale avant de l’utiliser.

```sh
sudo apt update
sudo apt install --no-install-recommends ca-certificates curl gpg
curl -fsSLo pxe-tools-archive-keyring.gpg https://packages.pxetools.com/pxe-tools-archive-keyring.gpg
gpg --show-keys --fingerprint pxe-tools-archive-keyring.gpg
```

Empreinte attendue

```text
1741 0C3B 457E 5742 5728 1551 CFC3 5C53 6A61 C3CF
```

Après vérification de l’empreinte, ajoutez le dépôt signé et installez le
paquet. Stable est le canal par défaut et distribue actuellement des bêtas.

```sh
sudo install -m 0644 pxe-tools-archive-keyring.gpg /usr/share/keyrings/pxe-tools-archive-keyring.gpg
echo 'deb [signed-by=/usr/share/keyrings/pxe-tools-archive-keyring.gpg] https://packages.pxetools.com/apt/ stable main' | sudo tee /etc/apt/sources.list.d/pxe-tools.list >/dev/null
sudo apt update
sudo apt install --no-install-recommends pxe-tools
sudo pxe-tools setup
```

Ouvrez le lien HTTPS affiché par `setup` et saisissez le code de
configuration. Après l’installation du socle, vous pouvez ajouter le
[module Ansible facultatif](modules/ansible/NATIVE.md) avec
`sudo apt install --no-install-recommends pxe-tools-ansible`.

### Canal APT Test

Une fois le canal Test ouvert, sélectionnez-le sur un serveur de validation
dans **Paramètres → Mises à jour → Canal de mise à jour** si votre version
de la console propose ce réglage. En ligne de commande, remplacez `stable main` par `test main`
dans la source PXE Tools existante, ou indiquez `Suites: test` dans un fichier
`.sources`. Conservez l’URL et le trousseau `signed-by`, puis lancez
`sudo apt update`. Déclarez une seule suite PXE Tools dans les sources APT
système. Le retour à Stable dans la console conserve la version installée
jusqu’à ce qu’une version Stable plus récente soit disponible.

Pour valider un candidat, installez sa version Debian exacte avec
`sudo apt install "pxe-tools=VERSION"`. Si vous utilisez Ansible, ajoutez
`"pxe-tools-ansible=VERSION"` à la commande. Après validation, William lance
**Promote APT version** sur `main` avec ce numéro. Le workflow publie les
paquets testés dans Stable et crée la release GitHub.
[Guide d’exploitation](docs/operations.md#canaux-apt-et-promotion)

### Docker Compose sur Linux

Utilisez le fichier Compose et l’image de la même version bêta.

```sh
git clone --branch v0.1.0-beta49 --depth 1 https://github.com/TWTCloud/pxe-tools.git
cd pxe-tools
export PXE_TOOLS_IMAGE=ghcr.io/twtcloud/pxe-tools:v0.1.0-beta49
docker pull "$PXE_TOOLS_IMAGE"
docker compose -f compose/docker-compose.yml up -d
```

Une fois le conteneur initialisé, lisez son code de configuration.

```sh
docker compose -f compose/docker-compose.yml exec pxe-tools cat /run/pxe-tools-guided/setup-code
```

Ouvrez `https://<IPv4-du-serveur>/admin/` et saisissez le code de
configuration. Sauvegardez ensemble la base de données, la clé de chiffrement
et les fichiers persistants. [Guide de sauvegarde et de restauration](docs/backup-restore.md)

## Versions et sources

- [Dernière version APT](https://github.com/TWTCloud/pxe-tools/releases/latest) avec notes de version, paquets et empreintes.
- [Offres de sources Docker pour v0.1.0-beta49](https://github.com/TWTCloud/pxe-tools/releases/tag/v0.1.0-beta49) pour les images publiées.
- [GitHub Container Registry](https://github.com/orgs/TWTCloud/packages/container/package/pxe-tools) avec les images publiées.
- [Sources et matériaux de reliage des utilitaires embarqués](https://github.com/TWTCloud/pxe-tools/releases/tag/sources-2026-11-12) pour les outils statiques inclus dans les distributions.

## Documentation et assistance

- [Guide d’exploitation](docs/operations.md) pour la configuration initiale, le réseau, les mises à jour, le stockage des médias et le secours.
- [Guide des accès et de l’API](docs/access-api.md) pour les comptes, les droits et les jetons d’API.
- [Guide de connexion OpenID Connect](docs/connexion-oidc.md) pour la connexion par Keycloak, Authentik, Authelia ou Cloudflare Access, et le compte de secours.
- [Issues](https://github.com/TWTCloud/pxe-tools/issues) pour les bugs reproductibles et les retours sur le projet.
- [Politique de sécurité](SECURITY.md) pour signaler une vulnérabilité en privé.
- [Contribution](CONTRIBUTING.md) pour proposer et tester un changement.

## Licence

Le socle de PXE Tools est sous [GNU LGPL version 3](COPYING.LESSER), à lire
avec le texte de la [GNU GPL version 3](COPYING). Les composants tiers
embarqués conservent leurs licences et notices respectives.
[Inventaire des composants tiers](THIRD-PARTY.md)
