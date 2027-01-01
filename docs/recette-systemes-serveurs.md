# Réception des systèmes serveurs installés par TWT Deploy

Relevé des 29 et 31 décembre 2026 pour le [plan des systèmes serveurs](plan-systemes-serveurs.md).
Le tableau indique le dernier point atteint dans les recettes de VM. Une
installation reçue comprend un premier démarrage depuis le disque choisi. Les
preuves concernent le paquet ou la tête cités dans chaque recette.

## Systèmes historiques

| Système | AMD64 sur Hyper-V | ARM64 sur Mac mini | Preuve |
| --- | --- | --- | --- |
| Debian 13 | Debian 13.8 installé en BIOS et UEFI Secure Boot depuis Fedora 45 hébergeant TWT Deploy | Installé selon le plan historique | [AMD64](https://github.com/TWTCloud/twt-deploy/pull/463#issuecomment-8065927941) · [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Debian 12.15 | Installé en PXE sous Secure Boot, premier démarrage et connexion SSH reçus avec le binaire `4bb416f1` | Installé après amorçage EFI local. Retour de fin et premier démarrage reçus, accès SSH confirmé et empreinte du disque témoin inchangée. | [Recette AMD64](https://github.com/TWTCloud/twt-deploy/pull/560) · [Recette ARM64](#debian-1215-sur-arm64) |
| Debian testing Forky | Démarre par PXE. Installation et premier démarrage réussis après ajout du DVD netinst. Sans DVD, arrêt à la détection du média. | Installation automatisée à essayer | [Recette Forky](#debian-testing-forky) |
| Ubuntu Server 24.04.5 et 26.04.1 | Installés sous Secure Boot avec DHCP intégré dynamique, premier démarrage reçu et menu PXE `local` vérifié | ISO, signature du noyau et distribution HTTP vérifiées, démarrage du client à essayer | [AMD64](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8119696662) · [ARM64](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8114394875) |
| Ubuntu Server 22.04 | Installation interactive consignée, automatisation à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Proxmox VE 9.2-1 | Installé sous Secure Boot depuis le serveur RPM, premier démarrage reçu et menu PXE `local` vérifié | — | [Recette](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8119696662) |
| Proxmox VE 9.3 | Installation automatisée à essayer | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| AlmaLinux 10.3 | Installé en PXE avec et sans Secure Boot, connexion SSH et premier démarrage reçus | Installé après chargement EFI sur ISO, premier démarrage reçu | [Recette](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8105059415) |
| AlmaLinux 9 | Installation consignée dans le plan historique | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| AlmaLinux 8.10 | Installé en PXE sous UEFI avec 6 Gio et Secure Boot désactivé sur le disque retrouvé par WWID après permutation. Premier démarrage automatique reçu, SSH confirmé et témoin intégralement nul. Binaire `ed257ca6` de la branche #547. | Noyau gzip officiel décompressé et signé sur le banc, démarrage et installation à essayer | [Recette AMD64](https://github.com/TWTCloud/twt-deploy/pull/582) · [Préparation du noyau ARM64](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8059060851) |
| Rocky Linux 9.9 | Installé en PXE avec et sans Secure Boot, connexion SSH et premier démarrage reçus | Installé après chargement EFI de l’ISO, avec étape Anaconda sur ISO et premier démarrage reçu | [Recette](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8105059415) |
| Rocky Linux 8 | Installation automatisée à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Fedora Server 44 | Installé avec l’environnement Anaconda `custom-environment`, connexion et premier démarrage reçus | Installation automatisée à essayer | [Recette](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8060475580) |
| Fedora Server 45 | Installé en UEFI avec Secure Boot désactivé sur le disque retrouvé par WWID, premier démarrage et connexion SSH reçus avec le binaire `004e11cd` | Installation automatisée à essayer | [Recette sur la branche de #547](https://github.com/TWTCloud/twt-deploy/pull/563) |
| CentOS Stream 9 et 10 | Installation automatisée à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Windows Server 2025 | Standard Evaluation installé en PXE depuis AlmaLinux 10.3 RPM avec SELinux `Enforcing`. Premier démarrage reçu en UEFI avec Secure Boot désactivé. `C:` sur le disque retrouvé par WWID après permutation. | — | [Recette RPM](plan-serveur-rpm.md#windows) |
| Windows Server 2022 et Windows 10 | Installation automatisée à essayer avec média autorisé | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Windows 11 Pro | Installation avec une ancienne bêta, rejeu à faire avec média autorisé | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| RHEL 9 | RHEL 9.9 avec une ancienne bêta, rejeu à faire avec média autorisé | Installation automatisée à essayer avec média autorisé | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) · [Métadonnées des DVD](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8061045224) |

Autres preuves Kickstart sur Hyper-V. La coupure du dépôt a été signalée par
Anaconda. Une inversion inattendue des noms de disques a arrêté l’installation
avant écriture. Un essai avec les deux disques identifiés a installé le système
sur la cible et conservé l’empreinte du témoin. Une recette ultérieure a
confirmé sur AlmaLinux 10.3 le français, le clavier AZERTY et le fuseau
Europe/Paris après démarrage. [Disques et dépôt](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8060475580) · [Réglages régionaux](https://github.com/TWTCloud/twt-deploy/pull/465#issuecomment-8120844296)

### Debian 12.15 sur ARM64

Le 31 décembre 2026 sur Mac mini, le DEB ARM64 `0.1.0~beta75` de `f232baed`
a servi l’installation. L’EFI local a lancé le noyau et l’initrd dont les
octets correspondent à ceux authentifiés par le worker. Le banc a ajouté
une archive d’amorçage contenant le pilote signé `virtio_blk` de la version
exacte du noyau.

Le garde disque a confirmé la cible. TWT Deploy a reçu le rapport de fin
par connexion directe, puis le premier démarrage depuis le disque et a
clôturé l’action en `success`. Le miroir a continué à utiliser son proxy.
SSH avec l’empreinte déclarée a confirmé Debian 12.15 `aarch64` en EFI et
la racine ext4 sur LVM sur la cible. Les 4 Gio du témoin ont gardé leur
empreinte SHA-256 intégrale. Le démarrage PXE au micrologiciel sur ARM64
physique et Secure Boot restent à essayer.
[Correctif #590](https://github.com/TWTCloud/twt-deploy/pull/590) ·
[Artefact ARM64](https://github.com/TWTCloud/twt-deploy/actions/runs/53039860816/artifacts/18361416178)

### Debian testing Forky

Le 31 décembre 2026 sur Hyper-V AMD64, le RPM `ci2` de `5374d0a7` a servi le
noyau et l’initrd extraits du netinst hebdomadaire officiel. Sans DVD, Debian
Installer s’est arrêté à la détection du média, avant la réception du preseed.
Avec le même netinst monté à chaud et la détection relancée, l’installateur a
reçu le preseed et le garde disque a confirmé la cible. TWT Deploy a reçu le
premier démarrage. SSH a confirmé le noyau `7.3.11+deb14-amd64` et la racine ext4
sur LVM sur le disque retrouvé par WWID après permutation. Le client UEFI
avait Secure Boot désactivé.

Le netboot de l’archive Forky contient un installateur d’août 2025 avec le
noyau `6.12.38+deb13`. Les index de composants d’installation authentifiés de
Forky proposent les modules de `7.3.11+deb14` sur AMD64 et ARM64. Rejouer le
PXE sans DVD quand l’archive publiera un netboot dont le noyau et les modules
correspondent. [Builds Debian Installer](https://www.debian.org/devel/debian-installer/builds) ·
[Composants du netboot AMD64](https://deb.debian.org/debian/dists/forky/main/installer-amd64/current/images/udeb.list)

## Recettes de la branche des systèmes serveurs

Les recettes ci-dessous utilisent des candidats de la branche de la
[PR #547](https://github.com/TWTCloud/twt-deploy/pull/547), en attente d’intégration à `main`.

| Système | AMD64 sur Hyper-V | ARM64 sur Mac mini | Preuve |
| --- | --- | --- | --- |
| Proxmox Backup Server 4.2-1 | Premier démarrage et réponse HTTPS reçus avec le binaire `ad6c099a`. Le disque choisi a été retrouvé par WWID après permutation et le témoin est resté vierge. | — | [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547) |
| Rocky Linux 10.3 | Installé en PXE sous UEFI avec 8 Gio et Secure Boot désactivé. Premier démarrage, deux clés SSH, AZERTY et Europe/Paris confirmés. Le menu PXE `local` redémarre le disque retrouvé par WWID après permutation. Le témoin reste RAW et ses 18 Gio gardent la même empreinte sectorielle. Binaire `d682d920`. | Installé après amorçage EFI local. Premier démarrage vers le shim Rocky sur l’ESP de la cible, accès SSH confirmé et empreinte du disque témoin inchangée. | [Recette AMD64](https://github.com/TWTCloud/twt-deploy/pull/579) · [Recette ARM64](#rocky-linux-103-sur-arm64) |
| Oracle Linux 9.9 | Installé en PXE sous UEFI avec 8 Gio et Secure Boot désactivé. Le premier démarrage et SSH confirment le disque retrouvé par WWID après permutation. Le VHDX témoin a gardé son empreinte et reste RAW. Binaire `708f4a8c`. | Installation automatisée à essayer | [PR #577](https://github.com/TWTCloud/twt-deploy/pull/577) |
| Oracle Linux 10.3 | Installé en PXE sous UEFI avec Secure Boot désactivé. Après permutation, le disque choisi par WWID a démarré, SSH a répondu et le témoin est resté vierge. Binaire `dbafb9d5`. | Installation automatisée à essayer | [PR #569](https://github.com/TWTCloud/twt-deploy/pull/569) |
| openSUSE Leap 16.1 | Installé par Agama sous UEFI avec Secure Boot désactivé. Premier démarrage reçu avec le paquet `ad6c099a` et témoin resté vierge. | Installé par Agama après amorçage EFI local. Premier démarrage reçu, trois partitions GPT sur la cible et empreinte du témoin inchangée. | [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547) · [Recette ARM64](#opensuse-leap-161-sur-arm64) |
| XCP-ng 8.3 | Média préparé. Avec Secure Boot désactivé sur Hyper-V Gen2, Xen démarre par PXE puis s’arrête faute de minuterie de plateforme. Premier démarrage à essayer sur une machine AMD64 UEFI dédiée. | — | [PR #570](https://github.com/TWTCloud/twt-deploy/pull/570) |

Pour Proxmox Backup Server, Oracle Linux, Leap et XCP-ng, utiliser les médias
officiels avec leur empreinte approuvée. Pour RHEL 10 et SLES 16, attendre un
DVD ou une ISO Full officielle autorisée et l’empreinte de l’éditeur. Pour un
essai de démarrage complet, inscrire dans la recette le commit du paquet,
l’architecture, l’état de Secure Boot, le WWID ou le numéro de série du disque,
le premier démarrage reçu par TWT Deploy et la version observée dans l’invité.

### openSUSE Leap 16.1 sur ARM64

Le 31 décembre 2026 sur Mac mini, le serveur a utilisé le DEB ARM64
`0.1.0~beta76` de `2903f4a4`. Le worker a vérifié le SHA-512 du DVD
officiel. Un petit média EFI local a lancé le noyau et l’initrd dont les
empreintes correspondent à celles des fichiers publiés par le worker.
Le client a chargé le profil Agama et le DVD par HTTP depuis TWT Deploy.

Le garde disque a accepté la cible. TWT Deploy a reçu le rapport de fin
puis `os_first_boot` et a clôturé l’action en `success` à 21 h 47 min
58 s UTC. La cible a trois partitions GPT, une ESP, une partition Linux
et une partition swap. Le témoin est resté sans partition et ses 8 Gio
ont gardé leur empreinte SHA-256 intégrale. Le démarrage PXE au
micrologiciel sur ARM64 physique et Secure Boot restent à essayer.
[Artefact ARM64](https://github.com/TWTCloud/twt-deploy/actions/runs/53037664459/artifacts/18359778321)

### Rocky Linux 10.3 sur ARM64

Le 31 décembre 2026 sur Mac mini, le garde disque a refusé la poursuite avec
le paquet `2903f4a4`. Le serveur avait reçu le chargement du Kickstart. Les
deux disques sont restés sans partition.

Le rejeu a utilisé le DEB ARM64 `0.1.0~beta76` de `4191ebb3`, une cible
vierge de 32 Gio et le même disque témoin de 4 Gio. Le client a validé
l’entrée d’installation dans le vrai menu. Le média EFI local a lancé le
noyau et l’initrd vérifiés du worker, avec le dépôt HTTPS officiel et
`rd.live.ram=1`. Le garde a accepté le partitionnement à 22 h 16 min 16 s UTC.

TWT Deploy a reçu `os_first_boot` et clôturé l’action en `success` à 22 h 18
min 56 s UTC. SSH a confirmé Rocky Linux 10.3, `aarch64` et SELinux
`Enforcing`. L’entrée EFI active est le shim Rocky de l’ESP de la cible.
Le même disque porte `/boot` et la racine XFS sur LVM. Après arrêt, les deux
tables GPT de la cible ont été vérifiées. Le témoin est resté sans partition
et ses 4 Gio ont gardé leur empreinte SHA-256 intégrale. Le PXE au micrologiciel
sur ARM64 physique et Secure Boot restent à essayer.
[Correctif](https://github.com/TWTCloud/twt-deploy/pull/593) ·
[Artefact ARM64](https://github.com/TWTCloud/twt-deploy/actions/runs/53045269611/artifacts/18364100221)

### Rocky Linux 10.3, RAID 1 Kickstart

Le 31 décembre 2026 sur Hyper-V AMD64 Gen2, le binaire `ed257ca6` a servi le
Kickstart à un client avec 8 Gio et Secure Boot désactivé. La revue a confirmé
deux disques par WWID et désigné le premier pour le chargeur. Après permutation
des ports, le garde a retrouvé les deux cibles et Anaconda a installé la racine
XFS sur `md0`. TWT Deploy a reçu le premier démarrage. SSH a confirmé le RAID 1
avec ses deux membres actifs (`[UU]`). Le micrologiciel a chargé l’ESP du
premier disque. La deuxième ESP a été formatée et ne contenait aucun chargeur.
Les relevés avant et après identifient les trois disques. Les 18 Gio du témoin
sont restés entièrement nuls et sans partition.

Un second jeu de VHDX vierges a servi à la recette de refus. Après revue, le
second membre a été détaché. Son ancien chemin Linux désignait désormais le
disque primaire, dont le WWID était différent. Le garde a signalé le membre
manquant et arrêté Anaconda avant de produire la recette de partitionnement.
Le relevé hors ligne a retrouvé les trois VHDX RAW, sans partition.
