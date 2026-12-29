# Installateurs Linux dans TWT Deploy

Dans l’assistant, sélectionnez une image Debian pour la découverte et le
secours. Ubuntu Server, CentOS Stream, Fedora Server, AlmaLinux et Rocky Linux
peuvent être préparés en parallèle. Les images supplémentaires apparaissent
dans le menu **Installateurs Linux** après leur téléchargement.

Réservez le réseau d’installation aux machines à installer et aux personnes de
confiance, car le démarrage par le réseau ne chiffre pas ses échanges.

Ubuntu utilise l’ISO officielle et Autoinstall. TWT Deploy vérifie la signature et
l’empreinte de cette ISO, puis signe le noyau. Les distributions RPM utilisent
le noyau et l’initrd de l’arbre d’installation officiel. TWT Deploy vérifie les
empreintes de ces deux fichiers dans le `.treeinfo` publié en HTTPS par le
miroir, puis signe le noyau avec la clé Secure Boot du serveur. L’installateur
récupère le reste depuis ce miroir. L’actualisation du catalogue prépare de
nouveau les images RPM lorsque le miroir passe à une nouvelle version mineure, et
celles des anciennes versions de TWT Deploy. Après une régénération de la clé
Secure Boot, relancez vous-même leur téléchargement.

Pour programmer un Autoinstall ou un Kickstart depuis la console, inventoriez
d’abord le client en UEFI. Le formulaire d’installation Linux propose les disques
identifiés par leur numéro de série ou, pour un disque virtuel Hyper-V, par son
WWID. Un disque sans l’un ni l’autre n’est proposé que s’il est le seul de la
machine. L’installateur vérifie le disque et la carte réseau avant le
partitionnement ; sans numéro de série ni WWID, il refuse s’il voit un autre
disque, une autre taille ou un identifiant.

## Secure Boot

Le menu PXE reconnaît les noyaux signés par Debian ou par ce serveur. TWT Deploy
signe donc avec la clé Secure Boot du serveur les noyaux d’installation d’Ubuntu,
de Proxmox VE, du DVD RHEL et des distributions RPM, après la vérification de leur
source. L’appareil doit avoir enrôlé cette clé.

Quand l’inventaire indique que Secure Boot est actif, la programmation refuse une
image dont le noyau n’est pas signé par ce serveur, avant tout effacement. C’est le
cas des images d’une ancienne version de TWT Deploy et de celles préparées avant une
régénération de la clé :

- Ubuntu et distributions RPM : relancez le téléchargement de l’image ;
- Proxmox VE : le catalogue affiche « Échec ». Sélectionnez de nouveau l’image. TWT Deploy
  signe le noyau déjà préparé. Il télécharge de nouveau l’ISO seulement si elle a été
  préparée pour d’autres réglages, ou par une version qui n’enregistrait pas encore
  l’empreinte de l’ISO ;
- DVD RHEL : le catalogue affiche « Échec ». Sélectionnez de nouveau le DVD. TWT Deploy
  signe le noyau déjà préparé, sans relire le DVD ni utiliser le jeton ou le fichier
  demandé par le formulaire. Si le DVD est hors catalogue, refaites son import ;
- dépôt RHEL externe : son noyau vient d’un autre serveur et ne peut pas être signé.
  Préparez le DVD RHEL depuis le catalogue.

Sans Secure Boot, ces images restent utilisables telles quelles.

## DVD RHEL 9 et 10

Dans **Systèmes → Catalogue → Red Hat Enterprise Linux → Ajouter**, choisissez
le fichier dans le dossier d’import du serveur ou fournissez un lien HTTPS autorisé.
Pour RHEL 9, vous pouvez aussi utiliser votre jeton pour un DVD du catalogue.

Pour RHEL 10, téléchargez le DVD officiel amd64 ou arm64 depuis le
[portail Red Hat](https://access.redhat.com/downloads/). Saisissez l’empreinte SHA-256
du DVD affichée après connexion et confirmez son origine. TWT Deploy vérifie le DVD
avant d’extraire les fichiers d’amorçage et les dépôts de paquets. Le même import
convient à un DVD RHEL 9 dont l’empreinte est inconnue du logiciel. Si vous laissez
l’empreinte vide, le serveur compare le fichier aux empreintes RHEL 9 de la
[page publique de Red Hat](https://developers.redhat.com/products/rhel/download).

L’API de la console expose les versions et architectures à importer dans
`GET /admin/api/catalog` (`rhel_import`). Pour indiquer la source du DVD et son
empreinte, utilisez `POST /admin/api/media` avec `kind: "rhel9"` et
`confirmed: true`, y compris pour RHEL 10.

Pour RHEL 10, choisissez un disque par numéro de série ou WWID. Le Kickstart
vérifie l’identifiant avant le partitionnement et signale le premier démarrage.
Sur amd64, l’inventaire permet d’écarter un processeur antérieur à x86-64-v3.
L’installation complète, le premier démarrage et le démarrage avec Secure Boot
restent à essayer sur amd64 et arm64.

## AlmaLinux, Rocky Linux, CentOS Stream et Fedora

Par défaut, choisissez un disque entier. L’installation l’efface et crée
un LVM automatique. Elle installe le système minimal avec une adresse DHCP,
un compte administrateur du groupe `wheel` et `root` verrouillé.

La programmation est refusée avant tout effacement dans deux cas :

- le processeur est trop ancien : la version 9 d’AlmaLinux, de Rocky Linux et de
  CentOS Stream demande x86-64-v2, la version 10 x86-64-v3. Le contrôle s’appuie sur
  l’inventaire : refaites-le pour un appareil inventorié par une ancienne version ;
- Secure Boot est actif et l’image n’est pas signée (voir plus haut).

Si le contrôle du disque ou l’installateur échoue, l’installation passe en échec
dans la console et ses événements donnent la raison transmise par l’appareil.

### Partitionnement des installations Kickstart

Sur l’étape **Disque**, ouvrez **Partitionner à la main**. Vous pouvez choisir
les tailles de vos volumes LVM, créer des partitions simples ou utiliser
deux disques en RAID 1, avec ou sans LVM. Partez d’un exemple et vérifiez
les disques et les tailles. XFS est proposé par défaut. Vous pouvez aussi
choisir ext4 et créer un espace d’échange.

Démarrez en UEFI. Prévoyez une partition EFI par disque. Avec RAID, le
chargeur est installé sur la première. Le chiffrement, la conservation de
partitions et les autres niveaux de RAID sont refusés à la programmation.

Vérifiez les identifiants dans le récapitulatif et confirmez la liste des
disques à effacer. Au démarrage, l’installateur retrouve chaque disque par
son numéro de série ou son WWID. Si le disque a changé de nom, la recette
utilise le nouveau nom. Sans identifiant, le disque doit rester seul,
au même chemin et à la même taille, sauf pour RHEL 10 qui exige un identifiant.
Si une identité manque ou apparaît plusieurs fois, l’installation s’arrête avant
l’effacement.

### Réglages des installations Kickstart

Ces réglages s’appliquent à AlmaLinux, Rocky Linux, CentOS Stream, Fedora, Oracle
Linux et Red Hat Enterprise Linux.

Dans **Nom et réglages**, ouvrez **Réglages régionaux** pour choisir la langue,
le clavier et le fuseau horaire. Vous pouvez saisir un fuseau comme `Europe/Paris`.
Un champ vide garde la valeur du modèle. Sans valeur enregistrée, le système utilise
l’anglais, le clavier américain et UTC.

Dans **Clés SSH publiques**, collez une clé par ligne pour le compte créé. Laissez
le champ vide pour reprendre celles du modèle. Vous pouvez enregistrer ces clés
dans la fiche du modèle.

Avec le droit d’exécuter Ansible et le module actif, ouvrez **Avancé : configuration
Ansible**. Vous pouvez suivre le modèle, choisir un playbook et ses variables, ou
installer sans Ansible. Renseignez la clé publique du module et assurez-vous que
l’inventaire Ansible contient le nom de l’appareil. Le Kickstart prépare l’accès
du compte technique. Le serveur attend le signal du premier démarrage du système
installé avant de lancer sa configuration. Si l’approbation des variables
est requise, relisez-les dans les réglages Ansible.

Sur Fedora 43 à 45, l’étape **Applications** permet de choisir une application
avec les mêmes réglages et le partitionnement choisi.

En cas d’échec, ouvrez **Comprendre** sur la fiche, puis **Journal d’installation**
dans le suivi. L’appareil peut y joindre un extrait des journaux d’Anaconda.
L’extrait est limité aux dernières lignes utiles et filtré avant son envoi.
L’installation passe en échec même si l’extrait est indisponible.

## Oracle Linux 9 et 10

Dans **Systèmes → Catalogue**, choisissez Oracle Linux 9.9 ou 10.3, sur
amd64 ou arm64. TWT Deploy télécharge depuis Oracle le DVD et l’ISO de
démarrage de la même version. Il vérifie leurs SHA-256 dans le fichier signé
avec la clé publique livrée, puis prépare l’installateur et les dépôts de
paquets sur le serveur PXE. Prévoyez l’espace pour les deux ISO et le contenu
extrait pendant la préparation.

Sur amd64, l’ISO `boot` démarre le noyau compatible Red Hat (RHCK). Sur arm64,
Oracle publie l’ISO `boot-uek`, qui démarre UEK. Oracle Linux 10 demande
x86-64-v3 sur amd64. Le Kickstart vérifie le disque entier choisi et le
suivi attend le premier démarrage sur ce disque.

Pour Secure Boot, utilisez la chaîne PXE signée de TWT Deploy pour
l’architecture du client et enrôlez la clé du serveur. Le démarrage sur
disque passe ensuite par le shim installé par Oracle. L’installation
complète et le démarrage Secure Boot restent à essayer sur les deux
architectures.

## XCP-ng 8.3

Dans **Images → Ajouter des images**, choisissez **XCP-ng 8.3** sur amd64.
Le serveur extrait l’ISO complète officielle après contrôle du SHA-256
publié dans le relevé signé de XCP-ng. Prévoyez de la place pour l’ISO et
le dépôt extrait pendant la préparation.

Inventoriez l’appareil en UEFI sur un réseau PXE sans VLAN marqué.
Si Secure Boot est actif, XCP-ng ne démarre pas et l’installation n’est pas
lancée. Depuis la fiche de l’appareil dans la
nouvelle console, programmez l’installation avec le mot de passe de
`root` et un disque entier identifié par son numéro de série ou son WWID.
Le générateur du fichier de réponses s’arrête si cet identifiant
est absent, en double, ou désigne un autre chemin. Il transmet à
l’installateur le lien persistant du disque. Le système et le stockage
local des VM occupent ce même disque. Le réseau de gestion utilise DHCP
sur la carte de démarrage.

Le GRUB x86-64 du serveur charge son module `multiboot2` via TFTP.
Il lit ensuite `boot/xen.gz`, `boot/vmlinuz` et `install.img` via HTTP.
L’installateur lit le dépôt et la réponse générée sur le réseau PXE.
La réponse est liée à la session et à l’adresse de l’appareil.
Le suivi distingue la fin de l’installation et la confirmation du
premier démarrage depuis le disque.

Sur Hyper-V, les essais du chargement Xen, de l’installation et du retour
par le chargeur `EFI/xenserver` restent à faire.
[Documentation XCP-ng](https://docs.xcp-ng.org/installation/install/)

## Proxmox VE

Dans **Images → Ajouter des images → Proxmox VE**, cochez les versions et
architectures à préparer, puis cliquez sur **Télécharger la sélection**.
**Actualiser le catalogue** et l’actualisation automatique lisent l’index
signé de Proxmox. Les ISO VE de cet index sont regroupées par série. Les
versions antérieures à 9.2-1 sont visibles quand elles figurent dans l’index.
Leur assistant ne propose pas la préparation PXE. Si
l’index est indisponible ou sa signature invalide, les dernières entrées
vérifiées restent affichées avec un message. Les médias déjà préparés restent
utilisables.

TWT Deploy prend l’ISO et l’assistant sur `download.proxmox.com`, vérifie leurs
empreintes, puis prépare le noyau, l’initrd et l’ISO avec `prepare-iso --pxe`.
La page de suivi indique la progression du téléchargement de l’ISO et
l’étape en cours jusqu’à l’enregistrement du média.
Prévoyez au moins 8 Gio libres sur le serveur et 6 Gio de mémoire sur le client
pour charger l’ISO en RAM.

Le menu **Installateurs Linux** propose une installation interactive.
Pour une installation automatisée, inventoriez le client en UEFI, puis
ouvrez **Installation automatique Linux** sur sa fiche. Choisissez
Proxmox VE et le disque à effacer, identifié par son numéro de série ou son
WWID. L’installateur de Proxmox VE ne sait ni compter les disques ni comparer
leur taille : un disque sans identifiant n’est pas proposé, même s’il est seul.
La réponse désigne le disque par son seul identifiant, jamais par son chemin ;
s’il est introuvable, l’installation s’arrête.
Saisissez un nom complet (par exemple `pve01.exemple.fr`), un e-mail et le mot
de passe de `root`. Ce parcours utilise la configuration réseau reçue via
DHCP, le format ext4 et les paramètres régionaux France.

TWT Deploy fournit le fichier de réponse en HTTPS à l’installateur du client
sélectionné. L’ISO préparée référence l’empreinte du certificat TLS du serveur.
Sélectionnez de nouveau l’ISO et cliquez sur **Télécharger la sélection**
après un changement de certificat, de port HTTPS ou d’adresse PXE. Le suivi distingue la fin de l’installation et
le premier démarrage du système, signalé après le lancement de `pveproxy`
sur le port 8006.

### Média préparé à l’extérieur

Les médias préparés avec `proxmox-auto-install-assistant prepare-iso --pxe`
peuvent aussi être placés dans `netboot/proxmox/<version>/<arch>/` sous les noms
`linux` (vmlinuz), `initrd.gz` (initrd.img) et `source.iso`. Pour ajouter
l’entrée automatique externe, placez la ligne `http` dans `.external-answer`
et utilisez une ISO préparée avec un serveur de réponses HTTPS. Le serveur
externe doit autoriser uniquement les clients prévus et imposer une sélection
explicite du disque. Les clients PXE peuvent lire les trois fichiers de média,
donc gardez les mots de passe, les jetons et les réponses sur le serveur HTTPS.

[ISO officielles Proxmox VE](https://download.proxmox.com/iso/) ·
[Assistant Proxmox et préparation PXE](https://github.com/proxmox/pve-installer/tree/master/proxmox-auto-install-assistant)

## Proxmox Backup Server 4

Dans la nouvelle console, ouvrez **Images → Ajouter des images → Proxmox Backup
Server**. Actualisez le catalogue, puis sélectionnez une ISO amd64 de la série 4
à partir de 4.1. TWT Deploy vérifie l’index signé de Proxmox et l’empreinte de
l’ISO officielle avant sa préparation PXE. Prévoyez 8 Gio libres sur le serveur
et au moins 6 Gio de mémoire sur l’appareil.

Inventoriez l’appareil en UEFI, puis choisissez **Proxmox Backup Server** dans
l’assistant d’installation. Saisissez un nom DNS complet, une adresse e-mail et
le mot de passe de `root`. Sélectionnez le disque entier par son numéro de série
ou son WWID. L’installateur utilise ext4 et les paramètres réseau fournis par DHCP.
Le suivi confirme le premier démarrage quand `proxmox-backup-proxy` est actif et
répond en HTTPS sur le port 8007. Après un changement d’adresse PXE, de certificat
ou de port HTTPS du serveur TWT Deploy, préparez le média de nouveau.

[Installation automatique de Proxmox Backup Server](https://pbs.proxmox.com/docs/installation.html#install-proxmox-backup-server-unattended)

## openSUSE Leap 16.1 et SUSE Linux Enterprise Server 16.0

Dans **Systèmes → Catalogue**, choisissez openSUSE Leap 16.1 sur amd64 ou
arm64. TWT Deploy récupère l’ISO hors ligne Build60.2 chez openSUSE et vérifie
son SHA-512 officiel avant d’en extraire le noyau et l’initrd. [ISO openSUSE Leap](https://download.opensuse.org/distribution/leap/16.1/offline/)

Pour SUSE Linux Enterprise Server, téléchargez l’ISO **Full** 16.0 de
l’architecture voulue et relevez son SHA-256. Placez le fichier dans le dossier
d’import du serveur, puis choisissez **Ajouter** dans la ligne SUSE Linux
Enterprise Server. Saisissez son nom et son empreinte et confirmez que
l’empreinte vient de SUSE. Avec l’ISO Full, vous pouvez enregistrer le système
après l’installation pour accéder aux mises à jour. L’ISO Online requiert un
code d’enregistrement et ce formulaire attend l’ISO Full. [Portail SUSE](https://www.suse.com/download/sles/)

L’API expose `opensuse` et `sles_import` dans `GET /admin/api/catalog`. Après
import, le DVD apparaît sous `sles` dans `GET /admin/api/systems`. Pour préparer
le DVD, envoyez à `POST /admin/api/media` `kind: "sles"`, `source` (nom du fichier
local), `sha256` et `confirmed: true`.

Inventoriez votre appareil en UEFI. Choisissez un disque entier par numéro de
série ou WWID, puis programmez l’installation. TWT Deploy sert la réponse
seulement à la session PXE prévue. Sur le réseau PXE isolé, Agama vérifie de
nouveau l’architecture, la carte réseau et le disque, puis charge le profil JSON
qui contient le mot de passe haché. La présence d’un identifiant unique et d’un
lien persistant vers le disque est nécessaire. Si le disque fait partie d’un
assemblage visible, par exemple un RAID ou un LVM actif, la préparation du
profil s’arrête. Le partitionnement par défaut
d’Agama s’applique à ce seul disque. Le suivi distingue la fin de l’installation
et le premier démarrage du système.

Prévoyez la place pour l’ISO d’origine et sa copie publiée pendant la
préparation. Le client charge l’ISO par HTTP en mémoire. L’installation
complète, le chargement de l’ISO et le démarrage du système restent à essayer
sur amd64 et arm64. La programmation est refusée si l’inventaire indique
Secure Boot actif. Le démarrage PXE avec une chaîne signée et le démarrage
sur disque avec Secure Boot restent à valider. [Installation automatique Agama](https://documentation.suse.com/sles/16.0/html/SLES-x86-64-agama-automated-installation/index.html)
