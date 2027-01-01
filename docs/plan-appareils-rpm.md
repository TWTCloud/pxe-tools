# AlmaLinux, Rocky Linux, Fedora et les autres systèmes Kickstart sur les appareils

Ce plan couvre les systèmes installés par TWT Deploy. Pour héberger le serveur
sur ces distributions, consultez le [plan du serveur RPM](plan-serveur-rpm.md).

## Point de départ

Le parcours existe depuis la bêta 21 : catalogue, téléchargement vérifié, menu
« Autres installateurs Linux », Kickstart ciblé par numéro de série et formulaire sur
la fiche de l'appareil. Les six constats de départ ci-dessous ont donné lieu à
des corrections intégrées à `main`. [Correctifs et essais](https://github.com/TWTCloud/twt-deploy/pull/443)

| Constat | Effet |
| --- | --- |
| Le noyau garde la signature de son éditeur, inconnue de notre shim | Secure Boot refuse de démarrer l'installateur |
| Les dépôts `/9/` et `/10/` suivent la dernière version mineure, l'image préparée non | Après une version mineure, le noyau ne correspond plus à l'installateur |
| Fedora Server n'a plus d'environnement `minimal-environment` | Le Kickstart Fedora échoue au choix des paquets |
| Une erreur de l'installateur n'est pas signalée | L'installation reste « en cours » dans la console |
| Le démarrage local ne cherche que `/EFI/debian/` | Un appareil installé qui repasse par le réseau attend 10 secondes, puis rend la main au firmware |
| EL10 exige un processeur x86-64-v3 | L'installateur s'arrête au démarrage, sans explication |

## État des recettes

Sur `main`, Kickstart propose le partitionnement automatique. Les réglages
français, AZERTY et Europe/Paris sont vérifiés sur AlmaLinux 10.3. Les recettes
AMD64 d’AlmaLinux 10.3 et Rocky Linux 9.9 atteignent SSH et le premier démarrage
avec et sans Secure Boot. Sur ARM64, ils ont été installés après chargement EFI
sur ISO. Fedora Server 44 AMD64 a démarré avec `custom-environment`.
[Recettes historiques](recette-systemes-serveurs.md#systèmes-historiques)

La branche de #547 ajoute la recherche des cibles par identifiant après
changement de chemin, les recettes personnalisées et le RAID 1 sur deux
disques, les réglages régionaux dans React, les clés SSH, les extraits des
journaux Anaconda lors d’un échec et le compte dédié à Ansible. Sur Hyper-V
AMD64, Fedora Server 45 (`004e11cd`) et Rocky Linux 10.3 (`d682d920`) ont
démarré depuis la cible retrouvée par WWID, en UEFI avec Secure Boot désactivé.
Rocky a ensuite redémarré via le menu PXE `local` et le témoin a gardé son
empreinte brute.
[Branche #547](https://github.com/TWTCloud/twt-deploy/pull/547) ·
[Fedora 45](https://github.com/TWTCloud/twt-deploy/pull/563) ·
[Rocky Linux 10.3](https://github.com/TWTCloud/twt-deploy/pull/579)

Sur AlmaLinux 8.10 AMD64, l’essai sur `4b177120` a atteint Kickstart et s’est
arrêté au garde disque avant le partitionnement. Avec `ed257ca6`, Anaconda a
retrouvé le VHDX vierge par WWID après permutation des ports sur Hyper-V Gen2,
avec 6 Gio et Secure Boot désactivé. TWT Deploy a reçu l’accusé automatique
du premier démarrage depuis ce disque, et SSH a confirmé la racine XFS. Le
témoin a gardé son empreinte brute et ses 18 Gio intégralement nuls. Sur ARM64,
la recette a vérifié la décompression et la signature du noyau.
[Recette AMD64](https://github.com/TWTCloud/twt-deploy/pull/582) ·
[Préparation ARM64](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8059060851)

Sur Rocky Linux 10.3 AMD64, la recette personnalisée RAID 1 a retrouvé les
deux membres par WWID après permutation des ports sur Hyper-V Gen2. Le premier
démarrage et SSH confirment la racine XFS sur `md0` avec les deux membres actifs.
Le chargeur UEFI est sur l’ESP primaire. [Recette RAID 1](recette-systemes-serveurs.md#rocky-linux-103-raid-1-kickstart)

## Médias et catalogue

- Source : arbre d'installation officiel en HTTPS, `linux` et `initrd` contrôlés par
  les empreintes de `.treeinfo`. L'installateur lit le reste depuis le miroir.
- Le téléchargement consigne ces empreintes dans `.rpm-verified`. L'actualisation du
  catalogue les compare à l'index en ligne et relance le téléchargement si elles ont
  changé ou manquent, comme pour Debian.
- Limite : le miroir doit être joignable depuis l'appareil. Pas de miroir local ni
  d'installation hors ligne.

## Chargeurs PXE et Secure Boot

- Chaîne inchangée : shim Debian, GRUB signé par la clé de l'instance, puis le noyau.
- Le noyau vérifié est signé en plus avec la clé de l'instance, comme celui d'Alpine.
  AlmaLinux 8 et Rocky 8 arm64 publient un noyau gzip : il est décompressé avant.
- Limite : régénérer la clé de l'instance ne signe pas à nouveau les images déjà
  préparées (vrai aussi pour Alpine). Il faut relancer leur téléchargement.
- Une image préparée avant ce changement, ou avant une régénération de la clé, reste
  utilisable sans Secure Boot. Avec Secure Boot actif, la programmation lit la signature
  du noyau, refuse l'image et demande un nouveau téléchargement.
- Démarrage local : le chargeur est cherché dans le dossier EFI du système installé.

## Fichier de réponse

- Kickstart servi une fois l'installation choisie au menu, à l'adresse de l'appareil
  prévu, tant que l'installation n'est pas close.
- `%pre` contrôle le démarrage UEFI, l’architecture et la carte réseau. Il
  retrouve chaque cible par son numéro de série ou son WWID, même si son nom a
  changé. Sans identifiant, le disque doit rester seul, au même chemin et à la
  même taille. RHEL 10 exige un numéro de série ou un WWID. Un disque amovible,
  optique ou utilisé par le média est écarté.
  Après tous les contrôles, `%pre` écrit la recette de stockage lue par
  `%include`. Si un contrôle échoue, l’installation s’arrête et le suivi donne la raison.
- `%pre` et `%post` signalent leur début et leur échec. `%onerror` signale les autres
  erreurs. Chaque signal d’échec peut joindre la fin des journaux Anaconda, stockage
  et paquets. L’extrait est borné et les lignes susceptibles de contenir des secrets
  sont écartées avant l’envoi. Sans extrait, le même signal suffit à clôturer l’installation.
- Paquets : environnement minimal, ou `custom-environment` pour Fedora.
- Langue, clavier et fuseau : choisis dans l’assistant ou dans le modèle, sous les
  clés de la recette Debian (`localization.locale`, `localization.keymap`, `timezone.zone`).
  Un champ vide garde la valeur du modèle. Par défaut, le système utilise l’anglais,
  le clavier américain et UTC.
- Clés SSH publiques : une par ligne pour le compte créé, avec reprise des clés du modèle
  quand le champ est vide. Le Kickstart contient une directive `sshkey` par clé.
- Ansible : le Kickstart prépare l’accès SSH du compte technique, sa clé publique,
  Python et sudo pour un playbook ou une application. Le serveur attend le premier
  démarrage et vérifie l’identité SSH du système installé avant d’exécuter Ansible.
- Fixé : DHCP, un compte `wheel`, `root` verrouillé.

## Partitionnement

| Recette | Prise en charge |
| --- | --- |
| Un disque entier, LVM automatique, sans `/home` séparé | Par défaut |
| Un disque, LVM choisi ou partitions simples | `/boot` et `/boot/efi` sur le disque |
| Deux disques, RAID 1 sans LVM | Une grappe pour `/` |
| Deux disques, RAID 1 avec LVM | Une grappe pour `/boot` et une pour le groupe LVM |
| Chiffrement, autres niveaux de RAID, disque de secours, conservation de partitions, démarrage BIOS | Refus à la programmation |

L’éditeur reprend les recettes et les contrôles de Debian. Il propose XFS par
défaut, ainsi qu’ext4, l’espace d’échange et les partitions EFI. Les tailles
fixes en Mo sont converties en Mio entiers pour Kickstart, avec arrondi
inférieur. En RAID, la recette demande une partition EFI sur chaque disque
et Anaconda installe le chargeur sur la première. Le démarrage sur le second
disque seul reste à qualifier.

## Console

- Le volet « Réglages régionaux », les clés SSH et le choix de playbook concernent
  AlmaLinux, Rocky Linux, CentOS Stream, Fedora, Oracle Linux et Red Hat Enterprise Linux.
  Le serveur indique les images compatibles avec Ansible. Le module et les droits
  déterminent les choix disponibles. L’approbation des variables s’applique si elle
  est activée. Le suivi propose le journal d’installation au même endroit que pour Debian.
- Les refus Secure Boot et processeur sont rendus par le serveur,
  sous le champ « Image » : les deux consoles les affichent.
- L'inventaire relève le niveau x86-64 du processeur. Un inventaire plus ancien ne
  bloque rien : le niveau est alors inconnu.
- Le suivi nomme le système installé et ses propres étapes.
- Dans l’assistant, « Partitionner à la main » ouvre les exemples compatibles
  avec les disques de l’appareil. La vérification affiche les chemins,
  identifiants et tailles des disques à effacer. Si une identité ou la recette
  change, revenez vérifier le récapitulatif.
- Pour Fedora 43 à 45, le serveur propose les [applications](plan-applications.md)
  dans le même parcours que les réglages régionaux, les clés SSH et le partitionnement.
  La vérification récapitule la sélection avant la programmation.

## Lots

- [x] 1. AlmaLinux et Rocky Linux de bout en bout : les six constats ci-dessus. Les
  corrections communes profitent à Fedora, CentOS Stream et au Kickstart RHEL.
- [x] 2. Langue, clavier, fuseau, clés SSH et journal d’échec dans la nouvelle console.
- [x] 3. Disques retrouvés à l’installation, recettes Kickstart et vérification
  dans la console.
- [x] 4. Choix du playbook Ansible et préparation de son accès après le premier démarrage.
- [ ] 5. Fedora : installation de Fedora 45 vérifiée sur AMD64. Restent Fedora 45
  avec Secure Boot et l’installation sur ARM64.

Sur Hyper-V Gen2, le serveur compilé depuis `004e11cd` a installé Fedora 45 AMD64
en UEFI avec Secure Boot désactivé. Après permutation des VHDX, le garde a
retrouvé par WWID sous `/dev/sda` le disque choisi sous `/dev/sdb`. Le premier
démarrage et la connexion SSH ont confirmé la racine LVM/XFS sur ce disque. Le
VHDX témoin est resté vierge. [PR #563](https://github.com/TWTCloud/twt-deploy/pull/563)

## À essayer

Ces essais complètent les résultats ci-dessus et ceux du
[plan des systèmes serveurs](plan-systemes-serveurs.md). ARM64 sur Mac mini,
AMD64 sur Hyper-V, sans émulation.

1. AlmaLinux 10 et Rocky Linux 10, sans puis avec Secure Boot : installation, premier
   démarrage signalé, connexion SSH.
2. AlmaLinux 9 et Rocky Linux 9, une architecture chacune.
3. Démarrage réseau après l'installation : le menu lance le système installé.
4. Miroir coupé pendant l'installation : la console passe en échec.
5. SELinux sur le système installé : `ausearch -m avc` ne montre aucun refus pour le
   signal de premier démarrage.
6. AlmaLinux 8 arm64 : le noyau décompressé puis signé démarre.
7. Français, clavier `fr(latin9)`, Europe/Paris : `localectl` et `timedatectl` donnent ces
   valeurs sur le système installé, et la console locale écrit bien en AZERTY.
8. Deux clés publiques : elles permettent chacune d’ouvrir une session SSH sur le compte créé.
9. Échec de partitionnement, de téléchargement puis de finalisation : le suivi propose
    un journal d’installation expurgé lorsque l’appareil peut l’envoyer.
10. Playbook : la connexion du compte technique et la première tâche apparaissent après
    le premier démarrage. Refaites le parcours avec « Installer sans Ansible ».
11. Renumérotez ou permutez les disques après programmation, avec un disque témoin.
    Vérifiez que seules les cibles par série ou WWID ont changé.
12. Retirez ou dupliquez une identité. Pour un disque sans identifiant, changez
    sa taille ou ajoutez un disque. Vérifiez le motif d’arrêt et la table de
    partitions intacte sur chaque disque.
13. Présentez tour à tour une cible amovible, un lecteur optique et un support
    d’installation local. Vérifiez qu’aucun n’est effacé.
14. Installez en automatique, en LVM choisi, puis en partitions simples sur
    Enterprise Linux et Fedora. Contrôlez les montages, les tailles, les formats,
    les groupes LVM et le premier démarrage sur disque.
15. Avec deux cibles et un témoin, installez RAID 1, puis RAID 1 avec LVM.
    Contrôlez les membres, les deux partitions EFI et le démarrage sur chacun
    des disques seul. Refaites en retirant un membre avant le démarrage de
    l’installateur. Les trois disques doivent rester intacts jusqu’à validation
    des deux identités.
16. Sur Fedora, programmez en une fois une langue, deux clés SSH, le disque, les
    partitions et une application. Vérifiez la configuration du système et le
    démarrage de l’installation de l’application après le premier démarrage.
