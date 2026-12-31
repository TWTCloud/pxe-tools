# TWT Deploy

[Read in English](README.md) · [Site du projet](https://www.pxetools.com/)

TWT Deploy est un serveur d’installation par le réseau. Les machines démarrent
par le réseau, apparaissent dans une console web et s’installent depuis
celle-ci. Le serveur réunit les services PXE, la console et un worker. Ansible
est un module facultatif. La console est en français.

**Statut · Bêta.** Le serveur fonctionne sur Debian 13, amd64 et arm64, avec un
paquet APT. Une image Docker est aussi publiée, mais elle est plus ancienne que
le paquet. Les installations ont été essayées sur des machines virtuelles
seulement. Aucun essai sur une machine physique n’est encore consigné.

## Systèmes installables

| Système | Versions | Installé et démarré sur une machine virtuelle |
| --- | --- | --- |
| Debian | 12, 13 et testing | Debian 13 sur amd64 (BIOS, et UEFI avec Secure Boot) et arm64 (UEFI) |
| Ubuntu Server | 22.04, 24.04, 26.04 | 24.04 sur amd64, avec une bêta antérieure |
| Red Hat Enterprise Linux | 9 et 10, amd64 et arm64 | 9.9 sur amd64, avec une bêta antérieure. 10 non essayé |
| Windows | 10 et 11, x86-64 | Windows 11 Pro, avec une bêta antérieure |
| Windows Server | 2022 et 2025, x86-64 | 2025 sur amd64 (édition d’évaluation) |
| AlmaLinux, Rocky Linux | 8, 9, 10 | AlmaLinux 10 sur amd64 |
| CentOS Stream | 9, 10 | Non essayé |
| openSUSE Leap | 16.1, amd64 et arm64 | Non essayé |
| SUSE Linux Enterprise Server | 16.0, amd64 et arm64 | Non essayé |
| Oracle Linux | 9.9 et 10.3, amd64 et arm64 | Non essayé |
| Proxmox VE | 9.2 et suivantes | Non essayé |
| Proxmox Backup Server | À partir de 4.1 dans la série 4, amd64 | Non essayé |
| XCP-ng | 8.3, amd64 | Non essayé |

« Non essayé » signifie que la fonction est dans la console, mais qu’aucune
installation complète n’est consignée.

- Debian s’installe en mode BIOS ou UEFI. Les autres systèmes demandent un
  client en mode UEFI. Pour Proxmox VE et Proxmox Backup Server, choisissez
  le disque par son numéro de série ou son WWID.
- Avec Kickstart, choisissez la langue, le clavier, le fuseau horaire et les
  clés SSH. Le disque est retrouvé par son numéro de série ou son WWID. Vous
  pouvez choisir des partitions simples, le LVM ou le RAID 1. Le suivi propose
  le journal d’installation si Anaconda a pu l’envoyer.
- Pour XCP-ng, téléchargez l’ISO complète vérifiée depuis le catalogue.
  Renseignez le mot de passe de root et choisissez un disque par numéro de série
  ou WWID. Utilisez un réseau PXE sans VLAN marqué. Si Secure Boot est actif,
  XCP-ng ne démarre pas et l’installation n’est pas lancée.
- Pour Secure Boot avec Debian ou Oracle Linux, enrôlez d’abord la clé de votre
  serveur sur le client. Le serveur doit fournir une chaîne PXE signée pour
  l’architecture du client. Consultez le guide des installateurs Linux.
- Pour RHEL 9, fournissez le DVD ou un jeton Red Hat. Pour RHEL 10, importez le
  DVD officiel avec son empreinte SHA-256 relevée sur le portail Red Hat.
  Choisissez le disque cible par numéro de série ou WWID. RHEL 10 demande
  x86-64-v3 sur amd64. Secure Boot reste à essayer sur les deux architectures.
- Pour openSUSE Leap, choisissez l’installateur hors ligne officiel dans le
  catalogue. Pour SUSE Linux Enterprise Server, fournissez l’ISO **Full**
  officielle et son SHA-256 relevé sur le portail SUSE. L’ISO Full permet
  l’installation sans enregistrement. L’ISO Online nécessite une clé
  d’enregistrement et suit un autre parcours. Avec Agama, choisissez le disque
  par numéro de série ou WWID. Les démarrages PXE et sur disque avec Secure Boot
  restent à essayer.
- Pour Windows 10 et 11, fournissez l’ISO ou un lien Microsoft. Pour Windows
  Server, TWT Deploy peut télécharger l’ISO d’évaluation.
- Une installation efface le disque choisi. Avec la version v0.1.0-beta71 et les
  précédentes, débranchez les disques à conserver avant une installation
  automatique de Proxmox VE. Son installateur peut prendre le mauvais disque si
  les noms des disques ont changé.

Les détails sont dans le [guide des installateurs Linux](docs/installateurs-linux-pxe.md)
et le [guide Windows Server](docs/windows-server.md).

## Fonctions

- Découverte des machines et inventaire du matériel.
- Modèles d’installation réutilisables, qui peuvent être synchronisés avec un
  dépôt Git.
- Installation de plusieurs machines Debian à la fois.
- Test et effacement des disques, mode secours, redémarrage et Wake-on-LAN.
- Démarrage réseau à côté de votre serveur DHCP, ou avec le serveur DHCP IPv4
  inclus dans TWT Deploy.
- Comptes avec droits, jetons d’API et connexion OpenID Connect. OpenID Connect
  est essayé avec Keycloak seulement.
- Avec le module Ansible, un playbook peut s’exécuter après l’installation de
  Debian, Ubuntu, Windows Server, AlmaLinux, Rocky Linux, CentOS Stream,
  Fedora, RHEL ou Oracle Linux. Après un dépassement de délai, vérifiez que
  la tâche est terminée sur la machine avant de relancer.
  [Guide du module Ansible](modules/ansible/NATIVE.md)
- Le dépôt fournit des installations Ansible de Nextcloud, Dolibarr et
  DocuSeal sur Debian 13, Ubuntu 24.04 et 26.04, et Fedora 43 à 45. Sur Fedora,
  choisissez les applications dans le même assistant que les réglages Kickstart
  et le partitionnement.
  Les six versions utilisent Docker et Compose des dépôts de leur distribution. [Exécuter le playbook](modules/applications/README.md) ·
  [Installer les applications par l’API](docs/access-api.md#installer-une-application-par-lapi)

## Installation

Commencez sur un réseau de test isolé. Utilisez un hôte Linux avec une
interface et un sous-réseau qui desservent les clients PXE. Confirmez le réseau
et la configuration DHCP existante avant d’activer le service PXE ou le proxy
DHCP. Avec Docker, l’appliance utilise le réseau de l’hôte.
[Guide de configuration réseau](docs/network-onboarding.md)

### APT sur Debian 13

Téléchargez le trousseau public Stable et comparez toutes les empreintes
affichées aux fichiers [clé principale](packaging/ci/keys/stable/primary.txt)
et [sous-clé de signature](packaging/ci/keys/stable/signing.txt) de la version.
Lors d’un renouvellement, le trousseau peut également contenir la sous-clé
sortante du même canal. Vérifiez aussi que la somme SHA-256 correspond au
[fichier binaire Stable](packaging/ci/keys/stable/archive.gpg) du dépôt à cette version.

```sh
sudo apt update
sudo apt install --no-install-recommends ca-certificates curl gpg
curl -fsSLo twt-deploy-stable-archive-keyring.gpg https://packages.pxetools.com/twt-deploy-stable-archive-keyring.gpg
gpg --show-keys --with-subkey-fingerprint twt-deploy-stable-archive-keyring.gpg
sha256sum twt-deploy-stable-archive-keyring.gpg
```

Après vérification, ajoutez la source dès que les paquets sont disponibles sur Stable. Le paquet `twt-deploy-archive-keyring`,
installé avec `twt-deploy`, fournit les trousseaux et les met à jour lors des
mises à niveau APT.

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

Ouvrez le lien HTTPS affiché par `setup` et saisissez le code de
configuration. Après l’installation du socle, vous pouvez ajouter le
[module Ansible facultatif](modules/ansible/NATIVE.md) avec
`sudo apt install --no-install-recommends twt-deploy-ansible`.

La clé de signature change avec la bêta 74. Sur un serveur déjà installé,
relancez une fois `curl -fsSL https://www.pxetools.com/install.sh | bash`, puis
mettez à jour. Sans cette étape, APT refuse les nouvelles versions. Pour Test,
conservez l’option `bash -s -- --test`. Sur ARM64, remplacez le trousseau et la
source avec les commandes ci-dessus.

### Canal APT Test

Utilisez Test sur un serveur d’essai. Pour une installation manuelle neuve,
reprenez les commandes Stable avec `Suites: test` et
`twt-deploy-test-archive-keyring.gpg` dans l’URL, le nom de fichier et
`Signed-By`. Vérifiez les empreintes de la
[clé principale](packaging/ci/keys/test/primary.txt) et de la
[sous-clé Test](packaging/ci/keys/test/signing.txt), ainsi que la somme du
[fichier binaire Test](packaging/ci/keys/test/archive.gpg).

Sur un serveur déjà installé, utilisez **Paramètres → Mises à jour → Canal de
mise à jour**. En ligne de commande, modifiez ensemble la suite et le chemin
`Signed-By` dans la source existante, puis lancez `sudo apt update`. Gardez une
seule source pour ce dépôt. Le retour à Stable conserve la version installée
jusqu’à la disponibilité d’une version Stable plus récente.
[Guide des canaux APT](docs/operations.md#canaux-apt-et-promotion)

### Docker Compose sur Linux

L’image Docker est publiée pour certaines versions. L’image v0.1.0-beta59 ne
contient ni le serveur DHCP, ni la connexion OpenID Connect, ni l’installation
de Windows Server décrits plus haut. Utilisez APT pour les obtenir.

Utilisez le fichier Compose et l’image de la même version. Utilisez
[l’image historique](https://github.com/orgs/TWTCloud/packages/container/package/pxe-tools)
pour la bêta 59. Pour une [image TWT Deploy](https://github.com/orgs/TWTCloud/packages/container/package/twt-deploy)
plus récente, adaptez la version et le nom de l’image dans les commandes ci-dessous.

```sh
export PXE_TOOLS_VERSION=v0.1.0-beta59
git clone --branch "$PXE_TOOLS_VERSION" --depth 1 https://github.com/TWTCloud/twt-deploy.git
cd twt-deploy
export PXE_TOOLS_IMAGE="ghcr.io/twtcloud/pxe-tools:$PXE_TOOLS_VERSION"
docker pull "$PXE_TOOLS_IMAGE"
docker compose -f compose/docker-compose.yml up -d
```

Une fois le conteneur initialisé, lisez son code de configuration.

```sh
docker compose -f compose/docker-compose.yml exec pxe-tools sh -c 'cat /run/pxe-tools*guided/setup-code'
```

Ouvrez `https://<IPv4-du-serveur>/admin/` et saisissez le code de
configuration.

### Mises à jour et sauvegardes

Pour le changement de nom des paquets, utilisez `apt upgrade` ou `apt full-upgrade`.
`apt-get upgrade` garde les anciens paquets à leur version installée.
[Échange des paquets et reprise](docs/apt-upgrade-lifecycle.md#échange-des-paquets)

TWT Deploy recherche les mises à jour au démarrage. Avec APT, un administrateur
peut les installer depuis la console, ou avec `sudo apt update` et
`sudo apt upgrade`. Avec Docker, la console indique comment mettre à jour le
service Compose depuis l’hôte.

Sauvegardez ensemble la base de données, la clé de chiffrement et les fichiers
persistants. [Guide de sauvegarde et de restauration](docs/backup-restore.md)

## Versions et sources

- [Dernière version APT](https://github.com/TWTCloud/twt-deploy/releases/latest) avec notes de version, paquets et empreintes.
- [Toutes les versions](https://github.com/TWTCloud/twt-deploy/releases). La version de même numéro qu’une image Docker contient les offres de sources de cette image.
- GitHub Container Registry avec les [images TWT Deploy](https://github.com/orgs/TWTCloud/packages/container/package/twt-deploy) et les [images historiques](https://github.com/orgs/TWTCloud/packages/container/package/pxe-tools).
- [Sources et matériaux de reliage des utilitaires embarqués](https://github.com/TWTCloud/twt-deploy/releases/tag/sources-2026-11-12) pour les outils statiques inclus dans les distributions.

## Documentation et assistance

La plupart des guides sont en français.

- [Noms internes après le renommage](docs/noms-internes.md) pour les identifiants que vous verrez encore sur le serveur.
- [Guide d’installation native](docs/native-preparation.md) pour le paquet Debian, ses chemins et ses limites.
- [Guide d’exploitation](docs/operations.md) pour la configuration initiale, le réseau, les mises à jour, le stockage des médias et le secours.
- [Partage des ISO en NFS](docs/partage-nfs-images.md) pour le partage en lecture seule et l’ajout d’une ISO par URL HTTPS et empreinte SHA-256.
- [Guide des accès et de l’API](docs/access-api.md) pour les comptes, les droits et les jetons d’API.
- [Guide de connexion OpenID Connect](docs/connexion-oidc.md) pour la connexion par Keycloak, Authentik, Authelia ou Cloudflare Access, et le compte de secours.
- [Issues](https://github.com/TWTCloud/twt-deploy/issues) pour les bugs reproductibles et les retours sur le projet.
- [Politique de sécurité](SECURITY.md) pour signaler une vulnérabilité en privé.
- [Contribution](CONTRIBUTING.md) pour proposer et tester un changement.

## Licence

Copyright (C) 2026 TWT Cloud

TWT Deploy est libre et open source, sous
[GNU Affero General Public License](LICENSE) version 3 (`AGPL-3.0-only`). Si vous
transmettez TWT Deploy, modifié ou non, ou si vous faites utiliser une version
modifiée par le réseau, vous devez en proposer le code source.

- **Conditions supplémentaires** : les systèmes installés et les fichiers que
  TWT Deploy place sur vos machines ne sont pas soumis à cette licence, et la console garde la
  mention « Propulsé par TWT Cloud ». Voir [le texte complet](LICENSE_ADDITIONAL_TERMS).
- **Code source** : la console renvoie vers le code de la version utilisée.
- **Versions précédentes** : celles déjà publiées, jusqu’à la 0.1.0 bêta 71 et aux
  versions de test qui l’ont suivie, restent sous GNU LGPL version 3. Leurs
  paquets contiennent le fichier `COPYING.LESSER`.
- **Composants tiers** : chacun garde sa licence et ses notices. Voir
  l’[inventaire des composants tiers](THIRD-PARTY.md).
