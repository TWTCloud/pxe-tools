# AlmaLinux, Rocky Linux et Fedora sur les appareils

État au 31 décembre 2026 des installations d’AlmaLinux, Rocky Linux et Fedora par
TWT Deploy. Les recettes indiquent le binaire et le dernier point atteint dans
chaque essai. [Matrice de réception](recette-systemes-serveurs.md)

L’installation du serveur TWT Deploy sur ces distributions est décrite dans le
[plan du serveur RPM](plan-serveur-rpm.md).

## Point de départ

Le parcours existe depuis la bêta 21. Les corrections intégrées à `main` signent
le noyau pour Secure Boot, actualisent les fichiers de démarrage quand l’arbre
d’installation change et utilisent l’environnement de paquets de Fedora Server.
Elles font aussi remonter les échecs de Kickstart, dirigent le menu PXE `local`
vers le chargeur EFI du système et signalent un processeur connu comme incompatible
avec EL10. [Correctifs et essais](https://github.com/TWTCloud/twt-deploy/pull/443)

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
  avant le partitionnement. Sur `main`, la cible doit garder le chemin et
  l’identifiant attendus, lorsqu’elle en possède un. La branche de #547 retrouve
  un disque par son numéro de série ou son WWID Hyper-V après un changement de
  chemin, si cet identifiant désigne une seule cible. Un écart arrête l’installation
  et sa raison figure dans les événements.
  [Code et recettes de la branche #547](https://github.com/TWTCloud/twt-deploy/pull/547)
- `%pre` et `%post` signalent leur début et leur échec. `%onerror` signale les autres
  erreurs : Anaconda ne l'exécute pas quand `%pre` échoue.
- Paquets : environnement minimal, ou `custom-environment` pour Fedora.
- La fiche de l’appareil et les modèles utilisent les clés de la recette Debian
  pour la langue, le clavier et le fuseau (`localization.locale`,
  `localization.keymap`, `timezone.zone`).
  Un champ vide, ou une recette plus ancienne, garde l'anglais, le clavier US et UTC.
- Le réseau utilise DHCP et `root` reste verrouillé. Le compte administrateur
  appartient à `wheel`.

## Partitionnement

Sur `main`, Kickstart partitionne un disque entier en LVM automatique sans
`/home` séparé. La cible doit être identifiable de façon unique, ou être le seul
disque et n’avoir aucun identifiant. Le démarrage doit se faire en UEFI.

La branche de #547 traduit en Kickstart les recettes compatibles pour un disque
avec partitions directes ou LVM, ou pour deux disques en RAID 1 sans disque de
secours. Une partition EFI est requise sur chaque disque. Une recette incompatible
est refusée à la programmation, par exemple si elle demande le chiffrement ou la
conservation d’une partition existante.
[Sous-ensemble Kickstart](https://github.com/TWTCloud/twt-deploy/pull/547)

## Console

- Les deux consoles affichent sous le champ « Image » les refus liés à Secure Boot ou
  au processeur. Un inventaire ancien sans niveau x86-64 reste accepté.
- Le suivi nomme le système installé et ses propres étapes.

## Lots

1. Corrections de la chaîne PXE et Kickstart intégrées à `main`.
2. Langue, clavier et fuseau intégrés à `main`. La branche de #547 ajoute les
   champs React, les clés SSH de l’administrateur et la remontée d’extraits
   filtrés des journaux Anaconda lors d’un échec.
   [Branche #547](https://github.com/TWTCloud/twt-deploy/pull/547)
3. Partitionnement personnalisé et recherche du disque par identifiant après
   changement de chemin dans #547.
4. Compte dédié et exécution d’un playbook Ansible après le premier démarrage dans
   #547. L’essai complet sur un système Kickstart reste à faire.
5. Fedora Server 44 reçu sur AMD64. Fedora Server 45 reçu sur AMD64 avec les
   correctifs de #547.

## Recettes vérifiées

- Les recettes des correctifs intégrés à `main` atteignent le premier démarrage
  et SSH sur AlmaLinux 10.3 et Rocky Linux 9.9 AMD64, avec et sans Secure Boot.
  Sur ARM64, ils ont été installés après chargement EFI sur ISO. Fedora Server 44
  AMD64 atteint le premier démarrage et la connexion avec `custom-environment`.
  Les essais Kickstart ont également vérifié le signalement d’une coupure de
  miroir, l’arrêt avant écriture après un changement de nom inattendu et les
  réglages français, AZERTY et Europe/Paris sur AlmaLinux 10.3.
  [Recettes historiques](recette-systemes-serveurs.md#systèmes-historiques)
- Sur la branche de #547, Fedora Server 45 (`004e11cd`) et Rocky Linux 10.3
  (`d682d920`) atteignent le premier démarrage et SSH en PXE sous UEFI AMD64,
  Secure Boot désactivé. La cible est retrouvée par WWID après permutation. Le
  témoin de Rocky garde son empreinte brute et le menu PXE `local` redémarre la
  cible. La recette Rocky vérifie aussi deux clés SSH de l’administrateur et les
  réglages régionaux. [Fedora 45](https://github.com/TWTCloud/twt-deploy/pull/563)
  · [Rocky Linux 10.3](https://github.com/TWTCloud/twt-deploy/pull/579)

## À essayer

Les essais ARM64 se font sur le Mac mini, les essais AMD64 sur Hyper-V, sur
chaque architecture native.

1. Rejouer AlmaLinux 8.10 AMD64 jusqu’au premier démarrage. Sur `4b177120`,
   Kickstart a atteint le garde disque et s’est arrêté avant le partitionnement.
   Sur ARM64, le noyau a été décompressé et signé. Son démarrage reste à vérifier.
   [Correctif AMD64 en cours](https://github.com/TWTCloud/twt-deploy/pull/582)
   · [ARM64](https://github.com/TWTCloud/twt-deploy/pull/443#issuecomment-8059060851)
2. Vérifier Fedora Server 45 et Rocky Linux 10.3 AMD64 avec Secure Boot. Compléter
   les installations automatisées ARM64 de Fedora Server 44 et 45, AlmaLinux 9 et
   Rocky Linux 10.3, ainsi que l’amorçage PXE ARM64 d’AlmaLinux 10.3 et Rocky Linux
   9.9. Rocky Linux 8 reste à installer sur les deux architectures.
   [Matrice AMD64 et ARM64](recette-systemes-serveurs.md)
3. Sur #547, vérifier une cible déplacée identifiée par numéro de série sur du
   matériel natif, les recettes Kickstart personnalisées sur un disque et en RAID 1
   avec des témoins, puis un playbook Ansible après le premier démarrage.
