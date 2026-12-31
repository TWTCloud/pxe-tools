# Réception des systèmes serveurs installés par TWT Deploy

Relevé des 29 et 31 décembre 2026 pour le [plan des systèmes serveurs](plan-systemes-serveurs.md).
Le tableau indique le dernier point atteint dans les recettes de VM. Une
installation reçue comprend un premier démarrage depuis le disque choisi. Les
preuves concernent le paquet ou la tête cités dans chaque recette.

## Systèmes historiques

| Système | AMD64 sur Hyper-V | ARM64 sur Mac mini | Preuve |
| --- | --- | --- | --- |
| Debian 13 | Debian 13.8 installé en BIOS et UEFI Secure Boot depuis Fedora 45 hébergeant TWT Deploy | Installé selon le plan historique | [AMD64](https://github.com/TWTCloud/twt-deploy/pull/463#issuecomment-8065927941) · [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Debian 12.15 | Installé en PXE sous Secure Boot, premier démarrage et connexion SSH reçus avec le binaire `4bb416f1` | Installation automatisée à essayer | [Correctif et recette](https://github.com/TWTCloud/twt-deploy/pull/560) |
| Debian testing | Installation automatisée à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Ubuntu Server 24.04.5 et 26.04.1 | Installés sous Secure Boot avec DHCP intégré dynamique, premier démarrage reçu et menu PXE `local` vérifié | ISO, signature du noyau et distribution HTTP vérifiées, démarrage du client à essayer | [AMD64](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8119696662) · [ARM64](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8114394875) |
| Ubuntu Server 22.04 | Installation interactive consignée, automatisation à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Proxmox VE 9.2-1 | Installé sous Secure Boot depuis le serveur RPM, premier démarrage reçu et menu PXE `local` vérifié | — | [Recette](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8119696662) |
| Proxmox VE 9.3 | Installation automatisée à essayer | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| AlmaLinux 10.3 | Installé en PXE avec et sans Secure Boot, connexion SSH et premier démarrage reçus | Installé après chargement EFI sur ISO, premier démarrage reçu | [Recette](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8105059415) |
| AlmaLinux 9 | Installation consignée dans le plan historique | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| AlmaLinux 8.10 | Installation automatisée à essayer | Noyau gzip officiel décompressé et signé sur le banc, démarrage et installation à essayer | [Préparation du noyau](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8059060851) |
| Rocky Linux 9.9 | Installé en PXE avec et sans Secure Boot, connexion SSH et premier démarrage reçus | Installé après chargement EFI de l’ISO, avec étape Anaconda sur ISO et premier démarrage reçu | [Recette](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8105059415) |
| Rocky Linux 8 et 10 | Installation automatisée à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Fedora Server 44 | Installé avec l’environnement Anaconda `custom-environment`, connexion et premier démarrage reçus | Installation automatisée à essayer | [Recette](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8060475580) |
| Fedora Server 45 | Installé en UEFI avec Secure Boot désactivé sur le disque retrouvé par WWID, premier démarrage et connexion SSH reçus avec le binaire `004e11cd` | Installation automatisée à essayer | [Recette sur la branche de #547](https://github.com/TWTCloud/twt-deploy/pull/563) |
| CentOS Stream 9 et 10 | Installation automatisée à essayer | Installation automatisée à essayer | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Windows Server 2025 | Installation consignée dans le plan historique | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Windows Server 2022 et Windows 10 | Installation automatisée à essayer avec média autorisé | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| Windows 11 Pro | Installation avec une ancienne bêta, rejeu à faire avec média autorisé | — | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) |
| RHEL 9 | RHEL 9.9 avec une ancienne bêta, rejeu à faire avec média autorisé | Installation automatisée à essayer avec média autorisé | [Plan historique](plan-systemes-serveurs.md#ce-qui-existe) · [Métadonnées des DVD](https://github.com/TWTCloud/twt-deploy/pull/446#issuecomment-8061045224) |

Autres preuves Kickstart sur Hyper-V. La coupure du dépôt a été signalée par
Anaconda. Une inversion inattendue des noms de disques a arrêté l’installation
avant écriture. Un essai avec les deux disques identifiés a installé le système
sur la cible et conservé l’empreinte du témoin. Une recette ultérieure a
confirmé sur AlmaLinux 10.3 le français, le clavier AZERTY et le fuseau
Europe/Paris après démarrage. [Disques et dépôt](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8060475580) · [Réglages régionaux](https://github.com/TWTCloud/twt-deploy/pull/465#issuecomment-8120844296)

## Nouveaux systèmes en cours de réception

Les recettes ci-dessous utilisent des candidats de la branche de la
[PR #547](https://github.com/TWTCloud/twt-deploy/pull/547), en attente d’intégration à `main`.

| Système | AMD64 sur Hyper-V | ARM64 sur Mac mini | Preuve |
| --- | --- | --- | --- |
| Proxmox Backup Server 4.2-1 | Premier démarrage et réponse HTTPS reçus avec le binaire `ad6c099a`. Le disque choisi a été retrouvé par WWID après permutation et le témoin est resté vierge. | — | [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547) |
| Oracle Linux 10.3 | Installé en PXE sous UEFI avec Secure Boot désactivé. Après permutation, le disque choisi par WWID a démarré, SSH a répondu et le témoin est resté vierge. Binaire `dbafb9d5`. | Installation automatisée à essayer | [PR #569](https://github.com/TWTCloud/twt-deploy/pull/569) |
| openSUSE Leap 16.1 | Installé par Agama sous UEFI avec Secure Boot désactivé. Premier démarrage reçu avec le paquet `ad6c099a` et témoin resté vierge. | Installation automatisée à essayer | [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547) |
| XCP-ng 8.3 | Média préparé. Avec Secure Boot désactivé sur Hyper-V Gen2, Xen démarre par PXE puis s’arrête faute de minuterie de plateforme. Premier démarrage à essayer sur une machine AMD64 UEFI dédiée. | — | [PR #570](https://github.com/TWTCloud/twt-deploy/pull/570) |

Pour Proxmox Backup Server, Oracle Linux, Leap et XCP-ng, utiliser les médias
officiels avec leur empreinte approuvée. Pour RHEL 10 et SLES 16, attendre un
DVD ou une ISO Full officielle autorisée et l’empreinte de l’éditeur. Pour un
essai de démarrage complet, inscrire dans la recette le commit du paquet,
l’architecture, l’état de Secure Boot, le WWID ou le numéro de série du disque,
le premier démarrage reçu par TWT Deploy et la version observée dans l’invité.
