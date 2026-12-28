# AlmaLinux, Rocky Linux et Fedora sur les appareils

Plan du 25 décembre 2026 sur `main` (`a2e45a6`). Il s'agit des systèmes installés
par TWT Deploy. Le serveur TWT Deploy hébergé sur ces distributions fait l'objet d'un
plan séparé (PR 439).

Établi par lecture du code, des sources d'Anaconda et des index officiels. Rien n'a
été installé ni essayé.

## Point de départ

Le parcours existe depuis la bêta 21 : catalogue, téléchargement vérifié, menu
« Autres installateurs Linux », Kickstart ciblé par numéro de série et formulaire sur
la fiche de l'appareil. Il reste donc à réparer ce qui l'empêche d'aller au bout.

| Constat | Effet |
| --- | --- |
| Le noyau garde la signature de son éditeur, inconnue de notre shim | Secure Boot refuse de démarrer l'installateur |
| Les dépôts `/9/` et `/10/` suivent la dernière version mineure, l'image préparée non | Après une version mineure, le noyau ne correspond plus à l'installateur |
| Fedora Server n'a plus d'environnement `minimal-environment` | Le Kickstart Fedora échoue au choix des paquets |
| Une erreur de l'installateur n'est pas signalée | L'installation reste « en cours » dans la console |
| Le démarrage local ne cherche que `/EFI/debian/` | Un appareil installé qui repasse par le réseau attend 10 secondes, puis rend la main au firmware |
| EL10 exige un processeur x86-64-v3 | L'installateur s'arrête au démarrage, sans explication |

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
- [ ] 4. Playbook Ansible après le premier démarrage, codé au lot 5 du [plan Applications](plan-applications.md), à essayer.
- [ ] 5. Fedora : essais et particularités (version tous les six mois).

## À essayer

Rien n'est validé tant que ces essais n'ont pas eu lieu. arm64 : Mac mini. amd64 :
Hyper-V. Pas d'émulation.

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
