# PXE Tools

PXE Tools fournit une interface web pour découvrir des machines et installer
Debian par le réseau. Le socle comprend les services PXE, l'interface et son
worker. Ansible reste facultatif et absent du socle. Le [module complémentaire](modules/ansible/NATIVE.md) est disponible dans le
dépôt APT et s’utilise avec le worker existant.

Le serveur PXE Tools prend en charge **Debian 13 amd64 et arm64**. Les essais
couvrent les paquets APT et les images Docker des deux architectures. Le
serveur ARM64 a installé un client Debian 13 BIOS amd64 sur un banc isolé.
Consultez [la documentation native](docs/native-preparation.md) pour les
limites et instructions de sécurité.

La console permet de gérer [les comptes, les droits et les jetons d’API](docs/access-api.md).

## Installation avec APT

Téléchargez la clé publique, puis vérifiez son empreinte avant de l'utiliser :

```sh
sudo apt update
sudo apt install --no-install-recommends ca-certificates curl gpg
curl -fsSLo pxe-tools-archive-keyring.gpg https://packages.pxetools.com/pxe-tools-archive-keyring.gpg
gpg --show-keys --fingerprint pxe-tools-archive-keyring.gpg
```

L'empreinte attendue de la clé principale est :

```text
1741 0C3B 457E 5742 5728 1551 CFC3 5C53 6A61 C3CF
```

Après comparaison, ajoutez le dépôt et installez le paquet :

```sh
sudo install -m 0644 pxe-tools-archive-keyring.gpg /usr/share/keyrings/pxe-tools-archive-keyring.gpg
echo 'deb [signed-by=/usr/share/keyrings/pxe-tools-archive-keyring.gpg] https://packages.pxetools.com/apt/ stable main' | sudo tee /etc/apt/sources.list.d/pxe-tools.list >/dev/null
sudo apt update
sudo apt install --no-install-recommends pxe-tools
```

Pour ajouter le module Ansible facultatif après l’installation du socle :

```sh
sudo apt install --no-install-recommends pxe-tools-ansible
```

Consultez le [guide du module natif](modules/ansible/NATIVE.md) pour préparer
les accès, redémarrer le worker et activer explicitement le module.

À partir de la bêta 14, une instance neuve ouvre la console HTTPS sur
les IPv4 privées actives du serveur. Depuis un autre poste du réseau,
ouvrez `https://<IPv4-du-serveur>/admin/`. Sur le serveur, `sudo pxe-tools setup`
affiche le lien HTTPS et le code tant que l’assistant le demande. Avec la
bêta 14, lisez le code avec `sudo cat /run/pxe-tools-rust-guided/setup-code`.
Le proxy DHCP s’active après votre confirmation de la configuration
réseau dans l’assistant.

À partir de la bêta 18, un administrateur peut ouvrir **Mises à jour** depuis
la console. La vérification à la connexion consulte le dépôt APT officiel signé
au plus une fois toutes les six heures. Vous pouvez aussi vérifier manuellement,
lire les notes de version et confirmer l’installation des paquets proposés.
Si des opérations PXE sont en cours, la console vous invite à réessayer après
leur fin. Elle peut être brièvement indisponible pendant le redémarrage.

Pour Secure Boot, la clé MOK de votre instance doit être enrôlée sur chaque
client x86 concerné avant d'utiliser le chargeur signé par cette instance.

La console HTTPS reconnaît aussi le nom du serveur, son nom complet d’après
la configuration DNS locale et les noms exacts du certificat actif. Le
certificat créé lors d’une installation neuve inclut les noms locaux détectés.
Pour utiliser un nouveau nom avec une instance déjà configurée, vous pouvez
importer ou émettre un certificat qui le couvre depuis **Certificats TLS**.

## Installation avec Docker

L’image PXE Tools est publique sur GHCR pour Linux amd64 et arm64. Le registre
sélectionne l’image adaptée au serveur. Depuis la racine du dépôt sur un hôte
Docker Linux, téléchargez l’image et démarrez l’appliance.

```sh
docker pull ghcr.io/twtcloud/pxe-tools:v0.1.0-beta41
export PXE_TOOLS_IMAGE=ghcr.io/twtcloud/pxe-tools:v0.1.0-beta41
docker compose -f compose/docker-compose.yml up -d
```

Le fichier Compose utilise le réseau de l’hôte pour le PXE. Ouvrez
`https://<IPv4-du-serveur>/admin/` et lisez le code de l’assistant dans
le conteneur.

```sh
docker compose -f compose/docker-compose.yml exec pxe-tools cat /run/pxe-tools-rust-guided/setup-code
```

Les offres de sources accompagnent la [release bêta 41](https://github.com/TWTCloud/pxe-tools/releases/tag/v0.1.0-beta41).

Le paquet APT et l’image Docker utilisent le serveur HTTP et HTTPS intégré au
binaire Rust. Les nouvelles configurations PXE utilisent
`/pxe/grub.cfg` et `/pxe/preseed.cfg`. Le serveur répond aussi aux anciens
chargeurs qui pointent vers `/grub.php` et `/preseed.php`.

## Découverte, secours et opérations disque

Dans les versions qui incluent Alpine, le serveur prépare automatiquement son
image de service amd64 et arm64 à partir des archives Alpine LTS signées. Suivez
la préparation dans **Images PXE**. Une instance déjà configurée utilise ses
médias Debian de service le temps que les fichiers Alpine soient préparés.
Les images Debian restent disponibles pour installer Debian. Une fois la
transition terminée, elles peuvent être supprimées depuis **Images PXE** si
aucune opération ne les utilise.

Le client PXE exécute Alpine en RAM. Il récupère les fichiers de démarrage
auprès du serveur PXE et les paquets d’outillage signés auprès du dépôt Alpine.
Pour un réseau isolé, configurez `PXE_ALPINE_REPOSITORY` dans l’environnement du
serveur PXE et du worker avec l’adresse d’un miroir de la même branche Alpine
accessible aux clients. Le mode secours fournit un terminal local sans monter
les disques. Les opérations disque lancées depuis la console ciblent toujours
les disques sélectionnés par leur identité.

## Données et limites

La base SQLite, la clé de chiffrement et les fichiers persistants doivent être
sauvegardés ensemble. Une procédure de [sauvegarde chiffrée et restauration
en veille](docs/backup-restore.md) est disponible en ligne de commande. Une
désinstallation du paquet conserve les données.
MySQL et MariaDB sont actuellement désactivés : une configuration existante
est conservée mais n'est pas migrée automatiquement.

### Stockage des ISO

Sur une installation APT neuve, les médias préparés sont sous
`/var/lib/pxe-tools-http`. Certaines installations plus anciennes utilisent
`/var/lib/pxe-tools/http`. Avec Docker, le volume HTTP est monté dans le
conteneur sur `/srv/http`. Les fichiers à importer sont déposés dans
`media/inbox` sous cette racine par défaut. Debian et Ubuntu téléchargent
leurs ISO dans `/var/tmp` avant l’extraction. Les ISO nécessaires à
l’installation d’Ubuntu et de Proxmox restent par défaut sous `netboot`.

**Images PXE → Stockage des ISO** affiche les chemins actifs et permet de
choisir un volume monté pour les fichiers à importer, les téléchargements
temporaires et les ISO conservées pour Ubuntu et Proxmox. Les nouvelles ISO
préparées vont dans `pxe-netboot-iso` sur le volume choisi. Le chargeur utilise
la même URL PXE. Les images déjà préparées restent utilisables à leur
emplacement tant que leur volume est monté. Le bouton **Parcourir** est
disponible dans les paramètres et dans l’assistant initial. Il ouvre les
dossiers de stockage et les volumes visibles par PXE Tools. Vous pouvez aussi
saisir le chemin d’un dossier préparé sur le serveur. Sur l’hôte, préparez un
dossier dédié et son sous-dossier
`inbox`. Le dossier, ses parents et le fichier lisible
`.pxe-iso-storage-v1` doivent appartenir à root et être protégés en écriture.
Le fichier contient `pxe-iso-storage-v1` suivi d’un retour à la ligne.
Avec Docker, renseignez le chemin tel qu’il apparaît dans le conteneur.

Pendant la configuration initiale, vous pouvez activer le module Ansible et
choisir un dépôt Git pour les modèles. Les deux réglages peuvent être utilisés
séparément. La console ouvre dès validation. Pour un réseau PXE, la préparation
d’Alpine et l’activation sont suivies dans **Tâches**. Ajoutez ensuite vos
systèmes depuis **Images PXE**.

Pour déporter aussi les médias prêts à servir, placez le volume à la racine
HTTP affichée dans l’interface en y transférant le contenu existant pendant
un arrêt planifié. Conservez les permissions et les liens physiques du
stockage, notamment ceux de Windows. Avec Compose, utilisez un volume ou un
montage lié qui cible `/srv/http`. Les fichiers du dépôt d’import précédent
peuvent être repris en les plaçant dans le nouvel `inbox`.

Le code du socle est distribué sous [LGPL-3.0](COPYING.LESSER). Les composants
tiers et leurs notices sont recensés dans [THIRD-PARTY.md](THIRD-PARTY.md).
Les sources et matériaux de reliage des utilitaires embarqués sont disponibles
dans [la notice et les archives correspondantes](https://github.com/williamboglietti/pxe-tools/releases/tag/sources-2026-11-12).
