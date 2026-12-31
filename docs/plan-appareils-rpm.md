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
- `%pre` contrôle le démarrage UEFI, l'architecture, la carte réseau et le disque
  (chemin, puis numéro de série ou WWID) avant le partitionnement. Un écart arrête tout, avec sa
  raison dans les événements.
- `%pre` et `%post` signalent leur début et leur échec. `%onerror` signale les autres
  erreurs : Anaconda ne l'exécute pas quand `%pre` échoue.
- Paquets : environnement minimal, ou `custom-environment` pour Fedora.
- Langue, clavier et fuseau : choisis sur la fiche de l'appareil ou dans le modèle, sous les
  clés de la recette Debian (`localization.locale`, `localization.keymap`, `timezone.zone`).
  Un champ vide, ou une recette plus ancienne, garde l'anglais, le clavier US et UTC.
- Fixé : DHCP, un compte `wheel`, `root` verrouillé.

## Partitionnement

| Recette | Ce lot |
| --- | --- |
| Un disque entier, LVM automatique, sans `/home` séparé | Prise en charge |
| Disque identifié par son WWID (Hyper-V), ou seul disque sans identifiant | Prise en charge |
| Identifiant en double, ou plusieurs disques sans identifiant | Refusée : le disque n'est pas proposé |
| Démarrage BIOS | Refusée : UEFI demandé |
| LVM ou partitions choisis, RAID, plusieurs disques, chiffrement | Non proposée |

Les modèles de partitionnement Debian ne sont jamais proposés pour ces systèmes. Leur
traduction en `part`, `volgroup`, `logvol` et `raid` se fera recette par recette ; une
recette non traduite sera refusée à la programmation, avant tout effacement.

## Console

- Formulaire inchangé. Les refus Secure Boot et processeur sont rendus par le serveur,
  sous le champ « Image » : les deux consoles les affichent.
- L'inventaire relève le niveau x86-64 du processeur. Un inventaire plus ancien ne
  bloque rien : le niveau est alors inconnu.
- Le suivi nomme le système installé et ses propres étapes.

## Lots

- [x] 1. AlmaLinux et Rocky Linux de bout en bout : les six constats ci-dessus. Les
  corrections communes profitent à Fedora, CentOS Stream et au Kickstart RHEL.
- [ ] 2. Langue, clavier et fuseau : codés, à essayer. Restent les clés SSH, le journal
  d'installation dans la console et ces trois champs dans la console React.
- [ ] 3. Partitionnement : LVM choisi, puis RAID et plusieurs disques. Retrouver aussi le
  disque par son numéro de série quand son nom a changé : aujourd'hui, l'installation s'arrête.
- [ ] 4. Playbook Ansible après le premier démarrage.
- [ ] 5. Fedora : essais et particularités (version tous les six mois).

## À essayer

Ces essais complètent les résultats ci-dessus et ceux du
[plan des systèmes serveurs](plan-systemes-serveurs.md). ARM64 sur Mac mini,
AMD64 sur Hyper-V, sans émulation.

1. AlmaLinux 10 et Rocky Linux 10, sans puis avec Secure Boot : installation, premier
   démarrage signalé, connexion SSH.
2. AlmaLinux 9 et Rocky Linux 9, une architecture chacune.
3. Démarrage réseau après l'installation : le menu lance le système installé.
4. Numéro de série ou WWID modifié après la programmation : arrêt avant effacement, raison visible.
5. Miroir coupé pendant l'installation : la console passe en échec.
6. SELinux sur le système installé : `ausearch -m avc` ne montre aucun refus pour le
   signal de premier démarrage.
7. AlmaLinux 8 arm64 : le noyau décompressé puis signé démarre.
8. Français, clavier `fr(latin9)`, Europe/Paris : `localectl` et `timedatectl` donnent ces
   valeurs sur le système installé, et la console locale écrit bien en AZERTY.
