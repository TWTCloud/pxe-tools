# Serveur TWT Deploy sur AlmaLinux, Rocky Linux et Fedora

Plan validé le 25 décembre 2026 sur `main` (`3dc4dcf`). Il s'agit du système qui
héberge TWT Deploy, pas des systèmes installés sur les clients.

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
| `wimtools` | **absent**, remplacé (voir Windows) | `wimlib-utils`, non requis |
| `wget` | `wget` | `wget2-wget`, qui fournit `wget` |

Les autres dépendances portent le même nom. EPEL devient un prérequis sur EL10.

Fedora 44 et 45 gardent GRUB 2.12, la version amont de Debian 13. Fedora 45 apporte
Python 3.15 et OpenSSL 4.0.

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
| `/usr/lib/ipxe/` | `/usr/share/ipxe/` ; `ipxe.lkrn` n'existe que sur Fedora 44 (entrée iPXE facultative) |
| `/usr/bin/ss` (`twt-deploy setup`), `/usr/bin/ip` (console) | `/usr/sbin/ss` et `/usr/sbin/ip` sur EL10, inchangés sur Fedora |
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
`firewalld` « pxe-tools » sans l'activer. `twt-deploy setup` affiche la commande,
car sans le port 443 l'assistant reste inaccessible. Le paquet recharge `firewalld`
à l'installation : sans cela, le service livré lui reste inconnu et la commande
affichée échoue.

### SELinux

Actif en mode `enforcing` par défaut, sans équivalent sur Debian. À prévoir :

- `dnsmasq` est confiné et doit lire sa configuration générée et la racine TFTP,
  puis écrire son journal, tous dans des chemins propres à TWT Deploy ;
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
version : désactivée sur RPM, la console affiche `sudo dnf upgrade twt-deploy` et ne
montre plus la liste APT. Un équivalent DNF est un chantier distinct, d'une taille
comparable à l'assistant APT actuel (environ 500 lignes).

### Windows

Le serveur n'utilise `wimlib` que pour une commande : `wimlib-imagex info
--extract-xml`, qui donne la liste des éditions. Ce bloc XML n'est pas compressé et
son emplacement figure dans l'en-tête du fichier. `windows-netboot.py` le lit
lui-même quand `wimlib-imagex` est absent ; Debian garde `wimlib`. La CI compare les
deux lectures sur un WIM et un ESD.

Sur AlmaLinux 10.3 x86_64 sous Hyper-V, SELinux `enforcing` et sans
`wimlib-imagex`, `windows-netboot.py` du
[RPM `ci2` de `2d8bed26`](https://github.com/TWTCloud/twt-deploy/actions/runs/52483905648)
a lu `sources/install.wim` sur une ISO d’évaluation Windows Server 2025 x64
en-US montée en lecture seule. La commande `editions` a rendu les index 1
Standard Core, 2 Standard Desktop Experience, 3 Datacenter Core et 4 Datacenter
Desktop Experience. Le script est identique à celui du
[RPM de `c8ff7369`](https://github.com/TWTCloud/twt-deploy/actions/runs/52617436148).

Le 31 décembre 2026, le RPM AMD64 `ci2` de `5374d0a7` sur AlmaLinux 10.3 avec
SELinux `Enforcing` a importé le média et installé Windows Server 2025 Standard
Evaluation par PXE. Dans le réseau privé du banc, WinPE a initialement attendu
un accès à la liste de confiance Windows, avant l’envoi de sa requête HTTPS au
serveur. Le rejeu a abouti après autorisation de cette seule destination pour
le client de recette. WinPE a appliqué le WIM après permutation des deux
VHDX. TWT Deploy a reçu le premier démarrage. PowerShell a confirmé Windows
Server 2025 x64 build 26100 et `C:` sur le disque GPT de 64 Gio choisi par WWID.
Le client Hyper-V Gen2 avait Secure Boot désactivé. En lecture seule, le disque
témoin était RAW et sans partition. Quatre octets étaient non nuls à
l’emplacement de la signature disque MBR.
[RPM de la recette](https://github.com/TWTCloud/twt-deploy/actions/runs/52980930371) ·
[Listes de confiance Windows](https://learn.microsoft.com/en-gb/windows-server/identity/ad-cs/certificate-trust#automatic-certificate-trust-list-updates) ·
[Média officiel](https://www.microsoft.com/en-us/evalcenter/download-windows-server-2025) ·
[Format du premier secteur](https://uefi.org/sites/default/files/resources/UEFI_Spec_2_10_A_July_16.pdf#page=196)

Le contrôle sur une autre VM Hyper-V Gen2, isolée du réseau, a reproduit le
motif. À froid, la permutation des ports SCSI a gardé les 18 Gio du témoin à
zéro. Après démarrage sur le DVD Microsoft et arrêt de WinPE depuis la première
page de choix de langue, avant choix d’un disque, la lecture intégrale relève
quatre octets non nuls aux offsets 440 à 443. Le témoin reste RAW et sans
partition. Dans le même banc, Windows Server 2025 Standard Core a ensuite
été installé sur le seul disque système. Un second témoin vierge de 18 Gio a
été raccordé après l’arrêt. Après un démarrage depuis le disque GPT et un
nouvel arrêt, la lecture intégrale retrouve la même empreinte sectorielle et
tous les octets à zéro. La recette vérifie séparément l’absence de partition
et le contenu des secteurs.

### Construction

- Construire dans un conteneur AlmaLinux 10, sur des exécuteurs natifs x86_64 et
  arm64. Un binaire construit sur Debian 13 demanderait une glibc plus récente que
  celle d'EL10.
- Le binaire ne dépend que de la glibc (rustls, SQLite embarqué).
- Les recettes natives de Fedora 45 ont exécuté les scripts du RPM sous Python
  3.15 et vérifié la mise à niveau et le service PXE en AMD64 et ARM64. Le
  serveur AMD64 a aussi installé des clients Debian en BIOS et en UEFI avec
  Secure Boot. [Réception sur Fedora](#lot-5)

## Coût

### Paquet RPM

- Un constructeur, un `.spec` et ses scriptlets, `sysusers.d`, `firewalld`, SELinux :
  environ 400 à 600 lignes, en partageant la préparation des fichiers avec le
  paquet Debian.
- Environ 150 lignes d'adaptation dans le code existant, sans changement sur Debian,
  lecture du WIM comprise.
- Deux constructions et un essai d'installation en conteneur de plus dans la CI.

### Dépôt DNF signé

C'est la part la plus sensible : elle partage la clé et le Worker du dépôt APT.

- `packaging/rpm/build-repository.py` signe les RPM, les indexe avec `createrepo_c`
  et signe `repomd.xml`. Il tourne dans AlmaLinux 10, sans réseau.
- `packaging/ci/rpm_channel.py` vérifie, récupère et assemble les canaux. Le fichier
  `.repo` impose `gpgcheck=1` et `repo_gpgcheck=1`.
- Test signe ses RPM et son index avec sa propre sous-clé. Stable récupère les RPM
  authentifiés par l’index Test, les signe à nouveau avec la sous-clé Stable puis
  signe son index. Le contenu applicatif publié provient du paquet vérifié dans Test.
- Chaque canal garde ses huit dernières versions, soit environ 160 Mo.
- Les deux canaux utilisent le même Worker et les sous-clés des canaux APT correspondants.

| Adresse sous `https://packages.pxetools.com/rpm/` | Contenu |
| --- | --- |
| `el10/pxe-tools.repo`, `el10/pxe-tools-test.repo` | Configuration DNF de Stable et de Test |
| `el10/stable/`, `el10/test/` | Un dépôt par architecture : `x86_64` et `aarch64` |
| `RPM-GPG-KEY-twt-deploy-stable`, `RPM-GPG-KEY-twt-deploy-test` | Certificats publics propres à chaque dépôt |

Un déploiement remplace tous les fichiers du Worker. Les publications APT recopient
donc les canaux DNF déjà publics, après contrôle de leur signature. Tant que rien
n'est publié, elles reçoivent une réponse 404 et ne changent rien.

Limites connues :

- L'index DNF n'expire pas, contrairement à l'index APT. Il n'y a rien à renouveler,
  mais un ancien index signé reste valide pour un client.
- Le dépôt public est la seule copie des RPM signés. S'il disparaît, il faut
  reconstruire les paquets.
- Rotation : `rpm` peut garder l'ancienne version d'une clé déjà importée, donc
  ignorer une nouvelle sous-clé. À essayer avec des clés jetables avant le
  20 novembre 2028, date d'expiration de la sous-clé actuelle.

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
- [x] `twt-deploy setup` affiche les commandes `firewalld` sans rien ouvrir.
- [x] Console : `sudo dnf upgrade twt-deploy`, messages sans « dans Debian », `ip`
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
- [x] AlmaLinux 10.3 x86_64 sous Hyper-V : la recette étendue au proxy DHCP et
  à son serveur de baux indépendant passe avec les
  [RPM de `2d8bed26`](https://github.com/TWTCloud/twt-deploy/actions/runs/52483905648).
  Les deux chargeurs UEFI sont reçus et le suivi lit le journal de `dnsmasq`.
- [x] Client BIOS, Debian 13 installé depuis la console, jusqu'à la connexion.
- [x] Client UEFI Secure Boot, clé de l'instance inscrite avec MokManager, Debian 13
  installé jusqu'à la connexion.

Ces deux clients sont des VM Hyper-V, avec TWT Deploy comme serveur DHCP. La
recette SELinux vérifie aussi le mode proxy avec un DHCP indépendant sur le
réseau isolé du banc. L’amorçage d’une machine physique derrière le DHCP d’un
routeur reste à essayer.

### Lot 4

- [x] Dépôt signé, amd64 et arm64, avec ses deux fichiers `.repo`.
- [x] CI dans AlmaLinux 10, sur les deux architectures, avec une clé jetable :
  installation, mise à niveau, promotion du même contenu applicatif, refus d'un paquet altéré,
  d'un index altéré, d'un index sans signature et d'un paquet non signé
  (`tests/integration/test_el10_repository.sh`).
- [x] Workflow **Publish DNF channel** (`rpm-channel.yml`), inactif.
- [ ] Activation, sur accord explicite.

### Lot 5

Un seul paquet : le RPM construit sur AlmaLinux 10 s'installe aussi sur Fedora. Toutes
ses dépendances y existent sous le même nom, et sa glibc (2.39) est plus ancienne que
celles de Fedora (2.43 et 2.44). Une construction par version de Fedora n'apporterait
rien et serait à refaire tous les six mois. Chemins, `gnupg2-verify` compris, relevés
le 25 décembre 2026 dans les métadonnées des paquets.

Intégration :

- [x] `host-base.sh` reconnaît `rpm:fedora44` et `rpm:fedora45`. Les autres versions et
  les dérivées restent inconnues.
- [x] Chargeurs, `/tftpboot`, `/usr/share/ipxe`, `grub2-mkimage`, `ss` et `ip` : le code
  des lots 1 et 2 convient sans changement.
- [x] Entrée iPXE du menu BIOS affichée si `ipxe.lkrn` a été copié dans la racine TFTP,
  donc sur Fedora 44 seulement.
- [x] Téléchargements : `wget -L` retiré. `wget2` refuse cette option, qui ne servait à
  rien avec GNU `wget` (elle ne concerne que la récursion).
- [x] Python 3.15 : aucun module ni appel retiré par cette version n'a été trouvé dans
  les scripts livrés, par simple recherche dans le code.
- [x] CI des PR : chaîne de chargeurs, installation, mise à niveau et suppression du RPM
  EL10 dans Fedora 44 et 45, x86_64 et arm64. La publication DNF n'en dépend pas.

Réception sur Fedora :

- [x] [CI Fedora 44 et 45](https://github.com/TWTCloud/twt-deploy/actions/runs/51780970095)
  en conteneur sur les deux architectures.
- [x] [Fedora 44 et 45 AMD64 sur Hyper-V](https://github.com/TWTCloud/twt-deploy/pull/463#issuecomment-8065927941) :
  RPM 6, DNF 5, SELinux `enforcing`, `firewalld`, passage de Fedora 44 à 45
  avec le RPM installé. Sur Fedora 45, Python 3.15, OpenSSL 4.0 et `wget2`,
  image Debian 13 vérifiée et deux clients installés, BIOS et UEFI Secure Boot.
- [x] Fedora 45 ARM64 sur Mac mini (Apple Virtualization, noyau invité) : installation
  des [RPM de recette `ci1` puis `ci2`](https://github.com/TWTCloud/twt-deploy/actions/runs/52483905648)
  du commit `2d8bed26`, sous RPM 6.1, DNF 5.4, Python 3.15 et OpenSSL 4.0.
  Pare-feu fermé puis ouvert, DHCP intégré, proxy DHCP avec serveur de baux
  indépendant, annonces et transferts TFTP UEFI x64 et ARM64, suivi des annonces
  `dnsmasq` 2.93 dans la base et menu HTTP. La mise à niveau reprend les services
  configurés. Aucun refus SELinux avec `enforcing`.
- [x] Le [RPM de `c8ff7369`](https://github.com/TWTCloud/twt-deploy/actions/runs/52617436148)
  sur le même serveur Fedora ARM64 a servi un vrai client x86_64 Hyper-V Gen2.
  Un relais Ethernet entre les invités reliait les deux hôtes par SSH et
  limitait DHCP au switch privé du banc. Le client a obtenu son bail, chargé le
  shim et GRUB par TFTP et démarré Alpine 3.24.4 depuis le menu HTTP. Son
  inventaire a été reçu avec un VHDX de 16 Gio et 2 Gio de mémoire, Secure Boot
  désactivé. À 768 Mio, le même client chargeait Alpine mais envoyait un
  inventaire vide, refusé avec HTTP 422.

Reste à décider avant une publication : l'adresse du dépôt pour Fedora. Le fichier
`.repo` actuel se nomme « Enterprise Linux 10 », mais ses paquets conviennent.

Si Fedora passe à une version amont de GRUB différente de Debian 13, la préparation des
chargeurs s'arrête avec une erreur (`prepare-debian-shim.py`) au lieu de les mélanger.

## Activer la publication DNF

Rien n'est publié tant que la variable `RPM_CHANNEL` est absente. Le workflow se lance
ensuite à la main, par William, sur `main`.

1. **Accord.** L'activation signe avec la clé de production et publie. Elle demande un
   accord explicite, comme la première promotion dans Stable.
2. **Clés et secrets.** Configurez pour chaque canal les mêmes secrets que pour
   [APT](../packaging/ci/README.md#clés-de-signature), avec
   `PACKAGES_PXETOOLS_COM` et `CLOUDFLARE_ACCOUNT_ID`.
3. **Ouvrir la publication :**

   ```bash
   gh variable set RPM_CHANNEL --body true --repo TWTCloud/twt-deploy
   ```

4. **Publier dans Test** une version qu'APT Test sert encore (les huit dernières). Le
   workflow retrouve son commit dans l'index APT signé, reconstruit le RPM, passe toute
   la CI EL10, signe puis déploie :

   ```bash
   gh workflow run rpm-channel.yml --repo TWTCloud/twt-deploy -f channel=test -f version=VERSION
   ```

5. **Essayer** sur une machine AlmaLinux ou Rocky 10 neuve. À l'import de la clé, DNF
   affiche l’empreinte à comparer à celle de la [clé principale Test](../packaging/ci/keys/test/primary.txt).

   ```bash
   sudo dnf install epel-release
   sudo curl -fsSLo /etc/yum.repos.d/pxe-tools-test.repo https://packages.pxetools.com/rpm/el10/pxe-tools-test.repo
   sudo dnf install twt-deploy
   ```

6. **Promouvoir dans Stable** avec `-f channel=stable`. Stable n'accepte qu'une version
   numérotée, sans `+git`, déjà publiée dans DNF Test. Le fichier `pxe-tools.repo`
   n'existe qu'à partir de cette étape.
7. **Annoncer** la prise en charge dans le README et sur le site.

Supprimer `RPM_CHANNEL` arrête les publications suivantes. Les canaux déjà publics
restent servis. Pour publier dans Test à chaque fusion, comme APT, il faudra ajouter un
déclencheur au workflow : à décider après les premiers essais.

## Essais

Jamais d'émulation.

| Banc | Ce qu'il prouve |
| --- | --- |
| CI en conteneur | Construction, installation, services, dépôt signé. Ni SELinux ni démarrage PXE |
| VM AMD64 sous Hyper-V | SELinux et `firewalld` actifs, proxy DHCP et TFTP, clients BIOS et UEFI Secure Boot jusqu'à la connexion |
| VM ARM64 en virtualisation native sur Apple silicon | Installation, services, SELinux, construction et transfert des chargeurs BIOS et UEFI |

Sur une VM neuve avec SELinux `enforcing`, `firewalld` et `auditd` actifs, copier
les deux RPM de l’artefact CI de la bonne architecture et lancer la
[recette](../tests/integration/test_el10_selinux.sh) avec la
[sonde DHCP](../tests/integration/fixtures/dhcp_client.py) :

```bash
sudo bash test_el10_selinux.sh 'twt-deploy-0.0.1~ci1.aarch64.rpm' dhcp_client.py 'twt-deploy-0.0.1~ci2.aarch64.rpm'
```

La sonde vérifie que le bail vient du DHCP indépendant et que le proxy ne
propose pas d’adresse. Une requête PXE sur UDP 4011 donne le chargeur attendu
pour chaque architecture, puis TFTP le livre. Le journal de `dnsmasq` doit faire
apparaître le client comme détecté par DHCP proxy dans la base. Pour le client
x86 démarré depuis un serveur RPM ARM64, les prochains essais couvrent Secure
Boot et le premier démarrage sur le disque installé.

## Reprise

Lots 1 à 3 fusionnés dans `main` le 25 décembre 2026 (PR 439, 441 et 445). Lot 4
essayé avec une clé jetable. Lot 5 fusionné dans la PR 463 et reçu en VM Fedora.
L’activation DNF attend un accord explicite. Pour les systèmes installés sur les
appareils, voir les [preuves de réception par système](recette-systemes-serveurs.md).
