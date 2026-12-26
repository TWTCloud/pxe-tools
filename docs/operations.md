# Exploitation de PXE Tools

Choisissez une installation APT ou Docker en suivant le
[guide de démarrage](../README.fr.md#installation). Pour l’installation APT,
le [module Ansible natif](../modules/ansible/NATIVE.md) reste facultatif.

## Configuration initiale et mises à jour APT

À partir de la bêta 14, une instance neuve ouvre la console HTTPS sur
les IPv4 privées actives du serveur. Depuis un autre poste du réseau,
ouvrez `https://<IPv4-du-serveur>/admin/`. Sur le serveur, `sudo pxe-tools setup`
affiche le lien HTTPS et le code tant que l’assistant le demande. Avec la
bêta 14, lisez le code avec `sudo cat /run/pxe-tools-guided/setup-code`.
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

### Canaux APT et promotion

Stable est le canal par défaut. Sur une instance de validation qui dispose du
réglage, sélectionnez **Test** dans **Paramètres → Mises à jour → Canal de mise à
jour**, puis enregistrez le canal. La console vérifie les offres dans la suite
sélectionnée. Le retour à Stable conserve la version installée jusqu’à la
publication d’une version Stable plus récente.

Pour utiliser APT directement, modifiez la source PXE Tools existante sur le
serveur de validation. Remplacez `stable main` par `test main` dans un fichier
`.list` ou modifiez le champ `Suites` dans un fichier `.sources`. Gardez
l’URL `https://packages.pxetools.com/apt/` et le trousseau approuvé.
Le réglage de la console s’applique à ses propres opérations APT. Utilisez le
sélecteur pour préserver la preuve de propriété d’une source installée
par `setup`.

```sh
sudo apt update
apt list --all-versions pxe-tools
sudo apt install "pxe-tools=VERSION"
```

Remplacez `VERSION` par le numéro exact du candidat. Pour tester le module
Ansible, ajoutez `"pxe-tools-ansible=VERSION"` à la même commande. Si vous
utilisez le terminal pour revenir à Stable, rétablissez la suite `stable` dans
la source et actualisez les index. Une installation d’une version inférieure
demande une décision explicite et une commande distincte.

L’équipe prépare et fusionne une PR de version. Le numéro exact paraît d’abord
dans Test. Après l’avoir validé, William lance **Promote APT version** sur
`main` et saisit ce numéro. Le workflow publie les trois fichiers testés
dans Stable et met en avant la release GitHub avec les notes du socle.
[Procédure de publication et de secours](../packaging/ci/README.md#parcours-ordinaire)

## Installation et configuration avec Docker

Installez l’image et le fichier Compose de la même version en suivant le
[guide de démarrage Docker](../README.fr.md#docker-compose-sur-linux).
L’appliance utilise le réseau de l’hôte. Configurez une interface et un
sous-réseau de test conformément au [guide réseau](network-onboarding.md).

Le paquet APT et l’image Docker utilisent le serveur HTTP et HTTPS intégré au
binaire Rust. Les nouvelles configurations PXE utilisent
`/pxe/grub.cfg`, `/pxe/bios.cfg` et `/pxe/preseed.cfg`. Le serveur répond aussi aux anciens
chargeurs qui pointent vers `/grub.php` et `/preseed.php`.

En BIOS, `lpxelinux.0` lit le fichier TFTP par MAC. Pour les machines en état
`configured` ou `installing`, ce fichier charge `/pxe/bios.cfg` par HTTP.
Le serveur vérifie l'action et le disque cible. Le chargement de l'entrée
d'installation consomme ensuite la sélection une seule fois depuis l'adresse
IP de la session de démarrage, avant le chargement du noyau Debian.
Sans action éligible, `LOCALBOOT 0` rend la main au firmware si le démarrage
local est autorisé. Le BIOS doit alors poursuivre sur le disque dans son ordre
de démarrage. Les autres machines retombent sur la découverte.
Pour lancer une installation, programmez-la depuis la console.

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
en veille](backup-restore.md) est disponible en ligne de commande. Une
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
la même URL PXE. Changer de volume ne déplace pas les images déjà préparées :
elles restent à leur emplacement, tant que leur volume est monté. Le bouton
**Parcourir** est disponible dans les paramètres et dans l’assistant initial. Il ouvre les
dossiers de stockage et les volumes visibles par PXE Tools. Vous pouvez aussi
saisir le chemin d’un dossier préparé sur le serveur. Sur l’hôte, préparez un
dossier dédié et son sous-dossier
`inbox`. Le dossier, ses parents et le fichier lisible
`.pxe-iso-storage-v1` doivent appartenir à root et être protégés en écriture.
Le fichier contient `pxe-iso-storage-v1` suivi d’un retour à la ligne.
Avec Docker, renseignez le chemin tel qu’il apparaît dans le conteneur.

PXE Tools vérifie une ISO puis la relit pour l’extraire. Il ne fait confiance
à un volume pour garder le fichier inchangé entre les deux que s’il s’agit d’un
disque local (ext2 à ext4, XFS, Btrfs, ZFS, F2FS ou tmpfs). Sur un partage
réseau (NFS, SMB), un montage FUSE ou un autre système de fichiers, il copie
d’abord le fichier importé dans le stockage PXE, ou le télécharge directement
sur le serveur : dans `/var/tmp` pour Debian et Ubuntu, sous la racine HTTP pour
les autres médias. Prévoyez-y la taille de l’ISO, en plus de l’extraction. Cette
copie ne protège pas la racine HTTP, où PXE Tools extrait et signe : ne la
placez pas sur un partage que quelqu’un d’autre administre.

PXE Tools réserve `inbox` à root (mode `0700`). Un serveur NFS qui applique
`root_squash` le refuse : le dossier garde alors son mode, et c’est à vous de
limiter l’accès au partage. PXE Tools y lit comme un utilisateur sans droits :
donnez le mode `0755` au dossier `inbox` et `0644` aux fichiers. Il ne peut rien
y écrire : pour conserver les ISO Ubuntu et Proxmox sur ce volume, exportez-le
avec `no_root_squash` vers le seul serveur PXE Tools.

Les ISO conservées pour Ubuntu et Proxmox restent sur le volume choisi. PXE
Tools garde sur le serveur l’empreinte de chaque mégaoctet du fichier vérifié et
la contrôle avant de l’envoyer à un installateur. Si l’ISO change sur le volume,
le transfert s’arrête, l’installation échoue et le journal du serveur indique
que l’ISO diffère de celle qui a été vérifiée. Préparez alors de nouveau le
système : **Relancer le téléchargement** pour Ubuntu ; pour Proxmox VE,
supprimez `source.iso` sur le volume, puis sélectionnez de nouveau la version.
Une ISO conservée sur un volume par une version antérieure n’a pas d’empreintes :
elle n’est plus servie. Ubuntu s’affiche alors « Fichiers manquants » et Proxmox
VE « Échec », jusqu’à ce que vous les sélectionniez de nouveau.

Un volume qui ne répond pas pendant 15 secondes n’est plus attendu : ses ISO ne
sont plus servies ni proposées dans les menus, et le reste du serveur continue de
répondre. Elles reviennent dès que le volume répond. Une suppression d’image
Ubuntu lancée pendant la panne échoue et se relance depuis **Tâches**.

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
