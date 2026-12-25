# Serveur PXE Tools sur AlmaLinux, Rocky Linux et Fedora

Plan validé le 25 décembre 2026 sur `main` (`3dc4dcf`). Il s'agit du système qui
héberge PXE Tools, pas des systèmes installés sur les clients.

## Décisions

1. **RPM natif directement**, sans guide conteneur préalable : un même paquet pour
   AlmaLinux 10 et Rocky Linux 10, x86_64 et aarch64.
2. **Windows dès le premier RPM.** `wimlib` manque dans EPEL 10 : les éditions sont
   lues directement dans `install.wim` ou `install.esd`, sans paquet à construire.
3. **Dépôt DNF signé** seulement quand le paquet a passé les essais réels.
4. **Fedora** après EL10. **EL9 écarté** : Python 3.9 (le paquet exige 3.11) et
   GRUB 2.06.

AlmaLinux 10 passe avant Fedora : base maintenue dix ans, GRUB 2.12 comme Debian 13,
et un binaire construit sur sa glibc (2.39) fonctionne aussi sur Fedora. Fedora a
tout dans ses dépôts, mais change de version tous les six mois.

## Approches

| Approche | Ce qu'on obtient | Ce qu'elle coûte |
| --- | --- | --- |
| A. Conteneur seul | Prise en charge rapide, même code que sous Debian | Docker ou Podman requis, mise à jour par l'hôte, pas de paquet natif |
| B. RPM natif et dépôt DNF | Même expérience que sous Debian | Paquet, SELinux, chaîne de publication, essais à chaque version |
| C. RPM natif sans dépôt | Paquet joint à la release, mise à jour manuelle | B sans la publication ; étape intermédiaire de B |

Écartée : Fedora COPR. La signature n'est pas la nôtre, la promotion Test vers
Stable des mêmes octets n'y existe pas, et il faudrait construire depuis les sources
avec toutes les dépendances Rust et Node embarquées.

Retenu : **B, en passant par C**. L'image Docker actuelle reste utilisable sur ces
systèmes, sans avoir été essayée.

## Ce que les dépôts fournissent

Relevé par `dnf repoquery` le 25 décembre 2026 (métadonnées seulement, rien n'a été
installé ni essayé) sur AlmaLinux 9.9 et 10.3, Rocky Linux 10.3, Fedora 44 et 45.
La partie x86_64 d'EL10 vient de Rocky 10 ; la requête AlmaLinux 10 n'a pas
renvoyé les paquets de base x86_64.

| Debian | EL10 | Fedora 44 et 45 |
| --- | --- | --- |
| `dnsmasq-base` | `dnsmasq` | idem |
| `grub-efi-*-bin` | `grub2-efi-x64-modules`, `grub2-efi-aa64-modules`, `grub2-tools` | idem |
| `pxelinux`, `syslinux-*` | `syslinux-tftpboot` (les deux architectures) | idem |
| `ipxe` | `ipxe-bootimgs-x86` | idem |
| `gpgv`, `gettext-base` | `gnupg2`, `gettext-envsubst` | `gnupg2-verify`, `gettext-envsubst` |
| `openssh-client`, `iproute2` | `openssh-clients`, `iproute` | idem |
| `debian-archive-keyring` | `debian-keyring` (EPEL), mêmes chemins | `debian-keyring` |
| `python3-jinja2`, `python3-nacl` | `python3-jinja2`, `python3-pynacl` (EPEL) | idem |
| `sbsigntool` | `sbsigntools` (EPEL) | `sbsigntools` |
| `dpkg`, `apt` (système) | `dpkg`, `apt` (EPEL) | `dpkg`, `apt` |
| `7zip` | `7zip` (EPEL) | `7zip` |
| `wimtools` | **absent**, remplacé (voir Windows) | `wimlib-utils` |

Les autres dépendances portent le même nom. EPEL devient un prérequis sur EL10.

## Ce qui dépend de Debian

### Chargeurs et Secure Boot

C'est le point le plus délicat. Le shim d'AlmaLinux ou de Fedora ne fait pas
confiance au noyau netboot signé par Debian. Le serveur RPM doit donc servir les
mêmes fichiers qu'un serveur Debian : shim, MokManager, modules GRUB et SBAT tirés
de l'archive Debian signée. Les serveurs Debian ARM64 et Ubuntu le font déjà en
partie (`prepare-debian-shim.py`).

À adapter :

- `bootstrap-build-grub.sh` et `bootstrap-install-pxe-bins.sh` cherchent le shim
  dans `/usr/lib/shim/` quand l'hôte n'est ni Ubuntu ni ARM64.
- `grub-mkimage` s'appelle `grub2-mkimage`.
- `prepare-debian-shim.py` exige la même version que le paquet Debian
  `grub-common` : comparer la version amont (2.12) du paquet RPM.

À prouver par un démarrage réel : un GRUB assemblé par le `grub2-mkimage` de Red
Hat avec les modules Debian, signé par le MOK, chargé par le shim Debian.

### Chemins et commandes

| Aujourd'hui | Sur EL10 et Fedora |
| --- | --- |
| `/usr/lib/PXELINUX/`, `/usr/lib/syslinux/modules/bios/` | `/tftpboot/` ; sinon le démarrage BIOS est cassé sans erreur bloquante |
| `/usr/lib/ipxe/` | `/usr/share/ipxe/` ; `ipxe.lkrn` manque sur EL10 et Fedora 45 (entrée iPXE facultative) |
| `/usr/bin/ss` (`pxe-tools setup`), `/usr/bin/ip` (console) | `/usr/sbin/ss` et `/usr/sbin/ip` sur EL10 |
| `/usr/share/keyrings/debian-archive-keyring.gpg` | inchangé avec `debian-keyring` |
| `/usr/lib/grub/<arch>-efi` | inchangé |
| `dpkg --print-architecture`, `dpkg-deb` (Proxmox) | inchangés, `dpkg` devient une dépendance |

### Services, comptes et cycle de vie

- Les unités systemd sont reprises telles quelles.
- Le compte `www-data` n'existe pas : le créer par `sysusers.d`. Le renommer
  toucherait le Rust, le Python et les scripts pour aucun gain.
- `preinst`, `postinst`, `prerm`, `postrm` deviennent des scriptlets RPM.
  L'instantané avant mise à niveau (`upgrade-lifecycle.py`) se conserve, avec de
  nouveaux points d'entrée.
- Il n'y a aucune ancienne installation PHP sur ces systèmes : ni migration, ni
  `uninstall-apt.py`, ni retrait des anciens services. `configure-secure-tftp.py`
  s'appuie sur `ownership-provenance.py`, à reprendre pour l'initialisation.
- Le module Ansible devient un RPM `noarch` (`ansible-core`), plus tard.

### Pare-feu

`firewalld` est actif par défaut sur une installation serveur. Ports à ouvrir :
TCP 80 et 443 (ou le port choisi), UDP 67, 69 et 4011. Le paquet livre un service
`firewalld` « pxe-tools » sans l'activer. `pxe-tools setup` affiche la commande,
car sans le port 443 l'assistant reste inaccessible. Le paquet recharge `firewalld`
à l'installation : sans cela, le service livré lui reste inconnu et la commande
affichée échoue.

### SELinux

Actif en mode `enforcing` par défaut, sans équivalent sur Debian. À prévoir :

- `dnsmasq` est confiné et doit lire sa configuration générée et la racine TFTP,
  puis écrire son journal, tous dans des chemins propres à PXE Tools ;
- le script de suivi DHCP et TFTP est lancé depuis ce domaine ;
- le binaire Rust sous `/usr/lib/pxe-tools` demande un contexte exécutable ;
- les fichiers déplacés vers la racine TFTP gardent leur ancien contexte.

Solution retenue : `packaging/rpm/pxe-tools.cil`, un module chargé par le paquet. Il
étiquette quatre chemins et ajoute trois règles, mesurées sur une machine réelle
(`ausearch -m avc`) : `dnsmasq` parcourt le dossier de son journal, lit les listes
d'hôtes publiées dans `/run`, et le serveur lance `ip` sans nouveaux privilèges. Le
mode `permissive` n'est pas une réponse.

### nginx

Rien à porter : le paquet actuel n'en dépend pas, le serveur Rust sert HTTP et
HTTPS. Un nginx ou un Apache déjà présent sur le port 80 reste un conflit à
signaler, comme sur Debian.

### DHCP et TFTP

Même `dnsmasq` et même configuration (2.90 sur EL10, 2.92 et plus sur Fedora). Les
lignes de journal lues par le suivi sont à revérifier avec ces versions. L'IPv4 fixe
se règle avec NetworkManager : la console et la documentation disent « dans Debian »
et doivent devenir neutres.

### Mise à jour depuis l'interface

Elle est entièrement écrite pour APT (`apt_updates.rs`, `apt-console-update.py`,
écrans de mise à jour et de démarrage, liste des paquets système). Première
version : désactivée sur RPM, la console affiche `sudo dnf upgrade pxe-tools` et ne
montre plus la liste APT. Un équivalent DNF est un chantier distinct, d'une taille
comparable à l'assistant APT actuel (environ 500 lignes).

### Windows

Le serveur n'utilise `wimlib` que pour une commande : `wimlib-imagex info
--extract-xml`, qui donne la liste des éditions. Ce bloc XML n'est pas compressé et
son emplacement figure dans l'en-tête du fichier. `windows-netboot.py` le lit
lui-même quand `wimlib-imagex` est absent ; Debian garde `wimlib`. La CI compare les
deux lectures sur un WIM et un ESD ; une vraie ISO Windows reste à essayer.

### Construction

- Construire dans un conteneur AlmaLinux 10, sur des exécuteurs natifs x86_64 et
  arm64. Un binaire construit sur Debian 13 demanderait une glibc plus récente que
  celle d'EL10.
- Le binaire ne dépend que de la glibc (rustls, SQLite embarqué).
- Fedora 45 apporte Python 3.15 : les scripts sont à essayer avec cette version.

## Coût

### Paquet RPM

- Un constructeur, un `.spec` et ses scriptlets, `sysusers.d`, `firewalld`, SELinux :
  environ 400 à 600 lignes, en partageant la préparation des fichiers avec le
  paquet Debian.
- Environ 150 lignes d'adaptation dans le code existant, sans changement sur Debian,
  lecture du WIM comprise.
- Deux constructions et un essai d'installation en conteneur de plus dans la CI.

### Dépôt DNF signé

C'est la part la plus lourde et la plus sensible.

- `createrepo_c`, RPM signés, `repomd.xml.asc`, fichier `.repo` avec `gpgcheck=1` et
  `repo_gpgcheck=1`.
- La clé OpenPGP actuelle (RSA 4096) convient ; la procédure de rotation devra
  couvrir les clients RPM.
- La chaîne Test puis Stable, avec promotion des mêmes octets, est à étendre
  (`packaging/ci/apt_*.py`, environ 1 300 lignes, et trois workflows).
- Pas de nouvelle infrastructure : même Worker, environ 10 Mo par paquet et par
  architecture.

### Ensuite, à chaque version

Deux cibles de plus à construire et essayer, des refus SELinux à suivre, et pour
Fedora une nouvelle version tous les six mois.

## Lots

| Lot | Contenu | Terminé quand |
| --- | --- | --- |
| 1 | Code portable : détection EL10, chargeurs, chemins, lecture du WIM | CI Debian verte et chaîne de chargeurs construite sous AlmaLinux 10 |
| 2 | RPM EL10 : constructeur, scriptlets, compte, `firewalld`, écrans sans APT, CI | Installation neuve et mise à niveau en conteneur |
| 3 | SELinux et essais réels, corrections | Client BIOS et client Secure Boot installés, SELinux `enforcing` |
| 4 | Dépôt DNF signé, canal Test puis Stable | `dnf install` depuis le dépôt ; publication sur accord explicite |
| 5 | Fedora 44 et 45 | Mêmes essais que le lot 3 |
| Plus tard | Mise à jour DNF depuis la console, module Ansible | Décidé au cas par cas |

Chaque lot fait l'objet d'une PR en brouillon. Rien n'est publié sans accord.

### Lot 1

Aucun comportement ne doit changer sur Debian, Ubuntu ou dans l'image Docker.

- [x] `host-base.sh` reconnaît `rpm:el10` (`almalinux` et `rocky` 10).
- [x] `bootstrap-build-grub.sh` : modules GRUB, shim et SBAT de l'archive Debian
  sur un hôte RPM ; `grub2-mkimage` à défaut de `grub-mkimage`.
- [x] `bootstrap-install-pxe-bins.sh` : `/tftpboot` et `/usr/share/ipxe` sur EL10.
- [x] `prepare-debian-shim.py` : version amont de `grub2-tools` sur un hôte RPM.
- [x] `pxe-tools.py` : `ss` sous `/usr/sbin`.
- [x] `windows-netboot.py` : lecture du bloc XML sans `wimlib`.
- [x] CI AlmaLinux 10, x86_64 et arm64 : les vrais scripts construisent et signent
  le GRUB avec une clé jetable. Cela ne prouve pas que le client démarre.

Reporté au lot 2 : masquer l'entrée iPXE du menu BIOS quand `ipxe.lkrn` manque
(option désactivée par défaut). Le RPM devra aussi dépendre de `diffutils`.

### Lot 2

- [x] `packaging/rpm/build-package.py` : les fichiers du paquet Debian, sans les
  pièces APT, avec le compte `www-data` (`sysusers.d`) et le service `firewalld`.
- [x] Scriptlets : initialisation d'une instance neuve, instantané avant mise à
  niveau, données conservées à la suppression.
- [x] `pxe-tools setup` affiche les commandes `firewalld` sans rien ouvrir.
- [x] Console : `sudo dnf upgrade pxe-tools`, messages sans « dans Debian », `ip`
  sous `/usr/sbin`.
- [x] Entrée iPXE du menu BIOS masquée (pas d'`ipxe.lkrn`).
- [x] CI : construction dans AlmaLinux 10, installation, mise à niveau et
  suppression sous systemd, x86_64 et arm64.

### Lot 3

- [x] `firewalld` rechargé, module SELinux, message de mise à niveau sans APT.
- [x] ARM64, VM AlmaLinux 10 avec son noyau, SELinux `enforcing` et `firewalld`
  actifs : installation, ouverture du pare-feu, DHCP, TFTP, HTTP et mise à niveau
  sans refus (`tests/integration/test_el10_selinux.sh`).
- [x] Le même essai en x86_64 sous Hyper-V. Il a révélé le chargeur ARM64 publié avec
  `mv`, qui gardait l'étiquette de son dossier de travail : un fichier servi par
  TFTP se copie, il ne se déplace pas.
- [x] Client BIOS, Debian 13 installé depuis la console, jusqu'à la connexion.
- [x] Client UEFI Secure Boot, clé de l'instance inscrite avec MokManager, Debian 13
  installé jusqu'à la connexion.

Ces deux clients sont des VM Hyper-V, avec PXE Tools comme serveur DHCP. Restent à
essayer : une machine physique, un client derrière le DHCP d'un routeur (mode proxy)
et la lecture des éditions sur une vraie ISO Windows.

## Essais

Jamais d'émulation.

| Banc | Ce qu'il prouve |
| --- | --- |
| CI en conteneur | Construction, installation, services. Ni SELinux ni démarrage PXE |
| VM AMD64 sous Hyper-V | SELinux et `firewalld` actifs, proxy DHCP et TFTP, clients BIOS et UEFI Secure Boot jusqu'à la connexion |
| VM ARM64 en virtualisation native sur Apple silicon | Installation, services, SELinux, construction des chargeurs |

La VM ARM64 doit avoir son propre noyau : une machine légère qui partage le noyau
de son hôte ne valide pas SELinux. Le démarrage d'un client x86 depuis un serveur
RPM ARM64 reste un essai réel à faire.

## Reprise

Lots 1 à 3 codés et essayés, en trois PR empilées et en brouillon. Rien n'est publié.
Ensuite : lot 4, le dépôt DNF signé. Il demande une clé RPM et un accord explicite
avant toute publication.
