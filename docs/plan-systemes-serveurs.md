# Plan : systèmes serveurs à compléter et à ajouter

Décidé le 27 décembre 2026 : ajouter tous les systèmes de ce plan, XCP-ng et SUSE compris.
Le propriétaire a levé l’attente de la nouvelle console. Le lot 6 passe avant XCP-ng.

## Ce qui existe

« Essayé » veut dire installé puis démarré depuis son disque, dans une machine virtuelle. Les résultats marqués
« version de test » viennent du canal APT Test, d'un paquet de PR ou d'un binaire de recette
compilé depuis la révision indiquée.
Aucun essai sur une machine physique n'est encore consigné.

| Système | Téléchargement par TWT Deploy | Essayé |
| --- | --- | --- |
| Debian 13 | Automatique | Oui, amd64 et arm64 |
| Debian 12.15 | Automatique | Oui, amd64 avec Secure Boot, binaire `4bb416f1` de la [PR #560](https://github.com/TWTCloud/twt-deploy/pull/560) |
| Debian testing | Automatique | Non consigné |
| Ubuntu Server 24.04, 26.04 | Automatique | Oui, version de test, amd64 |
| Ubuntu Server 22.04 | Automatique | Installation interactive seulement |
| Proxmox VE 9.2 | Automatique | Oui, version de test, amd64 |
| Proxmox VE 9.3 | Automatique | Non consigné |
| Proxmox Backup Server 4.1 | Automatique, amd64 | Non essayé |
| Proxmox Backup Server 4.2-1 | Automatique, amd64 | Oui, Hyper-V, binaire `ad6c099a` de la [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547) |
| XCP-ng 8.3 | Automatique, amd64 | Démarrage PXE tenté sur Hyper-V Gen2. Xen échoue avant l’installateur. |
| AlmaLinux 10 | Automatique | Oui, version de test, amd64 et arm64 |
| AlmaLinux 9 | Automatique | Oui, version de test, amd64 |
| Rocky Linux 9 | Automatique | Oui, version de test, amd64 et arm64 |
| AlmaLinux 8, Rocky Linux 8 et 10 | Automatique | Non consigné |
| Fedora Server 44 | Automatique | Oui, version de test, amd64 |
| Fedora Server 45 | Automatique | Oui, amd64 en UEFI avec Secure Boot désactivé, binaire `004e11cd` de la [PR #563](https://github.com/TWTCloud/twt-deploy/pull/563) |
| CentOS Stream 9 et 10 | Automatique | Non consigné |
| openSUSE Leap 16.1 | Automatique, amd64 et arm64 | Oui, amd64 en UEFI avec Secure Boot désactivé sur le paquet de recette de #547 |
| SUSE Linux Enterprise Server 16.0 | ISO Full et SHA-256 à fournir, amd64 et arm64 | Non essayé |
| Oracle Linux 9.9 | Automatique | Non essayé |
| Oracle Linux 10.3 | Automatique | Oui, amd64 en UEFI avec Secure Boot désactivé, binaire `dbafb9d5` |
| Windows Server 2025 | Évaluation de 180 jours, ou ISO à fournir | Oui, version de test |
| Windows Server 2022 | Évaluation de 180 jours, ou ISO à fournir | Non consigné |
| Red Hat Enterprise Linux 9 | Jeton Red Hat ou DVD à fournir | 9.9, avec une ancienne bêta |
| Red Hat Enterprise Linux 10 | DVD officiel et SHA-256 à fournir, amd64 et arm64 | Non essayé |
| Windows 11 | Lien Microsoft valable 24 heures, ou ISO | Pro, avec une ancienne bêta |
| Windows 10 | Lien Microsoft valable 24 heures, ou ISO | Non consigné |

### Écart avec Debian

| Fonction | Debian | Autres Linux |
| --- | --- | --- |
| Démarrage BIOS | Oui | Non, UEFI demandé |
| Choix des partitions, RAID | Oui | Kickstart en UEFI, avec RAID 1 sur deux disques |
| Plusieurs machines à la fois | Oui | Non |
| Playbook Ansible après l'installation | Oui, comme Windows Server | Oui pour Kickstart |

Pour AlmaLinux, Rocky Linux, CentOS Stream et Fedora, cet écart se réduit avec les lots 2 à 4 de
[leur plan](plan-appareils-rpm.md). Ubuntu et Proxmox VE n'ont pas encore de lot pour cela.

## Lots

| Lot | Contenu | Pourquoi dans cet ordre |
| --- | --- | --- |
| 1 | Essayer chaque ligne « Non consigné », puis refaire Red Hat 9 et Windows 11 sur la version actuelle | Aucun code, sauf défaut trouvé |
| 2 | Red Hat Enterprise Linux 10 | Même installateur que la version 9 |
| 3 | Proxmox Backup Server 4 | Même index signé et même outil de préparation que Proxmox VE |
| 4 | Oracle Linux 9 et 10 | Même Kickstart qu'AlmaLinux, autre source de médias |
| 6 | openSUSE Leap 16, puis SUSE Linux Enterprise Server 16 | Nouvel installateur (Agama), nouveau format de réponses |
| 5 | XCP-ng 8.3 | Fichier de réponses et démarrage différents |

Chaque lot livre le téléchargement vérifié, l'installation automatique d'une machine, le suivi jusqu'au premier
démarrage, les deux architectures quand l'éditeur les publie, et la ligne du README.

## Points techniques et essais

- **Red Hat 10** : empreintes des DVD publiées par Red Hat, processeur x86-64-v3 (déjà contrôlé pour AlmaLinux 10).
- **Proxmox Backup Server** : avec l’ISO 4.2-1, la confirmation du premier démarrage
  attend une réponse de `proxmox-backup-proxy` sur le port 8007. Sur Hyper-V,
  l’[installation automatique](https://pbs.proxmox.com/docs/installation.html) et le redémarrage
  se sont déroulés automatiquement après le choix de l’entrée PXE. Le disque choisi
  par WWID a été retrouvé après permutation et le disque témoin est resté vierge.
  [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547)
- **Oracle Linux** : les ISO sont [publiques](https://yum.oracle.com/oracle-linux-isos.html) et leurs empreintes signées.
  Les dépôts `BaseOS` relevés ne publient pas de `.treeinfo`. Le lot 4 prend l’environnement de démarrage
  dans l’ISO RHCK sur amd64 et l’ISO UEK sur arm64, et les dépôts de paquets dans le DVD correspondant.
  Pour Oracle Linux 10.3 AMD64, l’installateur charge le stage2 en RAM et utilise les dépôts BaseOS
  et AppStream du DVD. Sur Hyper-V, le garde a retrouvé la cible par WWID après permutation des
  deux disques. TWT Deploy a reçu le premier démarrage, SSH a confirmé le noyau UEK et le disque
  témoin est resté vierge, avec la même empreinte avant et après. [Correctif média](https://github.com/TWTCloud/twt-deploy/pull/567) · [Garde Kickstart](https://github.com/TWTCloud/twt-deploy/pull/568) · [Dépôts](https://github.com/TWTCloud/twt-deploy/pull/569)
  Oracle Linux 9.9 AMD64 utilise aussi BaseOS et AppStream. Dracut copie le stage2 en RAM et démarre
  avec OverlayFS. Le garde vérifie le fichier racine détaché dans son squashfs remonté en lecture seule.
  Sur Hyper-V Gen2, Secure Boot désactivé, la copie du stage2 était tronquée avec 6 Gio. Avec 8 Gio,
  Anaconda a terminé l’installation après permutation des deux disques. Le premier démarrage a été
  reçu et SSH a confirmé Oracle Linux Server 9.9 avec le noyau UEK, la racine XFS et l’ESP sur le disque
  choisi par WWID. La lecture hors ligne a confirmé trois partitions GPT sur la cible et aucune
  partition sur le témoin, avec la même empreinte du VHDX témoin avant et après. [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547)
- **XCP-ng** : [fichier de réponses XML](https://docs.xcp-ng.org/appendix/answerfile), démarrage de Xen avant Linux.
  Vérifier le démarrage UEFI par GRUB et ce que Secure Boot permet, avant de promettre l'un ou l'autre.
  Sur Hyper-V Gen2 avec Secure Boot désactivé et les extensions de virtualisation exposées, Xen
  a démarré par PXE puis s’est arrêté faute de minuterie de plateforme. Dom0 et l’installateur
  n’ont pas démarré. Le guide de virtualisation imbriquée décrit une VM Gen1. Le parcours TWT Deploy
  exige UEFI et son premier démarrage reste à vérifier sur une machine AMD64 UEFI dédiée.
  [Guide XCP-ng sur Hyper-V](https://docs.xcp-ng.org/guides/xcpng-in-a-vm/#nested-xcp-ng-using-microsoft-hyper-v-windows-10-windows-server-2016)
- **SUSE** : [profil JSON d'Agama](https://documentation.suse.com/sles/16.0/html/SLES-x86-64-agama-automated-installation/index.html).
  Leap 16 a des ISO publiques avec empreintes signées. Pour SUSE Linux Enterprise Server, vérifier le compte, la clé
  d'enregistrement et la durée de l'évaluation : le média serait à fournir, comme pour Red Hat.
  Leap 16.1 AMD64 a reçu son profil Agama, terminé l’installation automatique sur Hyper-V et signalé
  le premier démarrage depuis le disque. La console a confirmé le noyau `6.12.0-160100.8-default`
  et le disque témoin est resté vierge. [PR #547](https://github.com/TWTCloud/twt-deploy/pull/547)

## Hors de ce plan

- **VMware ESXi** : le téléchargement demande un compte Broadcom, et l’édition sans frais s’arrête à ESXi 8.
- **Proxmox Mail Gateway et Proxmox Datacenter Manager** : à revoir après le lot 3, qui en prépare l'essentiel.

## Règles

- Source officielle seulement, signature ou empreinte vérifiée avant de préparer un média.
- Le disque est désigné par son identifiant, et rien n'est effacé en cas de doute.
- Un système n'est annoncé « essayé » qu'après une installation complète et un premier démarrage.
- amd64 sur Hyper-V, arm64 sur une machine ARM. Pas d'émulation.
