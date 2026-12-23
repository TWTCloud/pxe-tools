# Maquette de la console PXE Tools : notes

Ouvrir `dist/maquette.html` (fichier autonome). Construire : `PAGE=maquette npx vite build`.

- Thème : menu du compte, ou `?mode=clair` / `?mode=sombre` dans l’ancre.
- États à montrer : sélecteur « Maquette » en bas à droite (parc d’exemple, aucun appareil, service de traitement arrêté), ou `?parc=vide`, `?service=arrete`, `?menu=reduit`.
- Les commandes en pointillés marquées « Maquette » simulent l’appareil (apparition, réussite, échec). Elles ne font pas partie de la console.

## Choix de conception

- **Cinq entrées de menu** : Accueil, Appareils, Activité, Systèmes, Réglages. Activité réunit les anciennes pages Activité et Tâches. Systèmes contient les images, le catalogue et les modèles.
- **L’accueil pose une question** : « Quel appareil voulez-vous installer ? ». Sans appareil, il devient un guide en trois étapes, avec la touche de démarrage de chaque marque.
- **Installation en quatre étapes**, une décision par écran. Un clic suffit pour le système et pour le disque. La dernière étape liste les partitions perdues, demande une case à cocher, puis un bouton rouge nommé « Effacer le disque et installer ».
- **Suivi** : une phrase dit toujours quoi faire. Annuler n’existe qu’avant le démarrage. Ensuite, seulement « Clôturer le suivi », qui précise que l’installation peut continuer. L’appareil passe alors à « Résultat inconnu » : quelqu’un dit s’il est installé ou s’il faut recommencer, sauf si l’appareil annonce lui-même la fin.
- **Fiche** : le schéma montre ce qui alimente l’appareil (réseau, système, modèle) et ses disques. Sous 940 px de large, il devient une liste.
- **Réglages** : « Essentiel » d’abord, « Avancé » ensuite. Chaque section s’enregistre seule.
- **Mots** : « Prêt à installer » remplace découvert, testé et effacé ; « À inventorier » remplace inconnu (vu sur le réseau, disques pas encore lus) ; « Jamais démarré » désigne un appareil déclaré à la main. PXE, DHCP et Secure Boot sont expliqués là où ils apparaissent.
- **Effacer et tester** : « Tester les disques » ne fait que lire ; tout ce qui détruit passe par « Effacer des disques ».
- **Bleu réservé à l’action** (et au repère du sommaire). Rouge pour ce qui efface.
- **Écarts avec Kumo**, tous dans `theme.css` : gris discret et orange d’alerte un peu plus foncés en clair (contraste 4,5:1), contour des cases plus visible, interrupteur éteint gris clair, tableaux sans rayures.
- **Sur mesure, faute de composant Kumo** : schéma des liaisons sur téléphone, cadre de l’installation, liste des étapes du suivi.

## À développer dans le moteur

Ces éléments sont montrés ou suggérés par la maquette et n’existent pas tels quels :

1. **Causes d’échec en français clair**, avec la marche à suivre. Le moteur garde surtout le signalement brut.
2. **Système installé affiché** dans la liste et la fiche : à déduire de la dernière installation réussie.
3. **Libellés d’état regroupés** (voir « Mots »). « Jamais démarré » n’est pas un état du moteur : à déduire de l’absence de démarrage par le réseau.
4. **Dates relatives** (« il y a 4 min »).
5. **Lecture des disques** : contenu lisible, disque « système » et santé « à surveiller », estimés d’après les partitions et les compteurs SMART.
6. **Dernier démarrage par le réseau**, lu dans les sessions de démarrage.

Absents du moteur, donc non dessinés, mais utiles :

- relancer en un clic une installation échouée, avec les mêmes choix ;
- renommer un appareil sans le réinstaller ;
- proposer de redémarrer l’appareil au moment de programmer son installation (possible aujourd’hui seulement par lots).

## Renvoyé à M2

Écarts du §5 d’`API.md` qui demandent des écrans nouveaux :

- installation d’une mise à jour de PXE Tools, et redémarrage du serveur quand elle l’exige (28) ;
- les 18 droits, groupés par lots (31) ;
- menus, recherche et boutons selon les droits du compte (34) ;
- la clé de produit d’une ISO Windows Server qui n’est pas d’évaluation (15).

## Ce que la maquette ne montre pas

- Aucun appareil d’exemple n’est « À inventorier ».
- Suppression par lot : le compte rendu du moteur ajoute « N déjà absent(s) » au même message.
- Windows : le refus d’une nouvelle installation tant qu’un playbook Ansible attend un Windows Server.

## M2 : appareils, installation, suivi

Première partie de M2, dessinée le 22 décembre 2026. **Écrans validés le même jour.**

### Choix

- **Parcours simple d’abord.** Une fonction rare reste repliée (« Avancé », « Tout le détail du relevé », « Relevé de santé », « Journal technique ») ou n’apparaît que quand le serveur la rend utile (réservation, Ansible, modèle sur mesure, Windows Server).
- **Présence sans « en ligne ».** La console ne reçoit aucun battement d’un appareil. On dit ce qu’on sait : « Mode récupération », « Allumé, attend une instruction, s’éteint dans N min », « Éteint après l’attente », et la date du dernier démarrage par le réseau.
- **Effacement et test ont leur page de suivi** (`appareils/{id}/operation`), sur le modèle du suivi d’installation : quoi faire, avancement par disque, étapes, journal. Un effacement se clôture, un test s’annule.
- **Activité a deux onglets** : « Appareils » et « Serveur » (les tâches).
- **Le bouton principal de la fiche mène au suivi** : le bandeau ne le répète pas.
- **Un seul bandeau à la fois** sur l’accueil et la fiche.
- **Installation groupée** : Debian seulement, image choisie selon le processeur de chaque appareil, 100 au plus, résultat ligne par ligne.
- **Nom Windows** : c’est celui de l’ordinateur dans Windows ; la fiche garde le sien, comme le moteur.

### Situations à montrer

`?montrer=` suivi d’une ou plusieurs valeurs séparées par des virgules : `dhcp`, `ansible`, `sur-mesure`, `modele-ancien`, `windows-serveur`, `changement` (le serveur refuse à la dernière étape), `effacement`, `test`, `test-echec`, `test-attente`, `commande-echec`, `tache-lente`, `reseau-partiel`, `alpine`.

### Abandons validés le 22 décembre 2026

| Candidate | Raison |
|---|---|
| Pastille « En ligne » de la fiche | c’est seulement l’état « installé » : aucun signal de l’appareil ne la fonde |
| Correction forcée vers un état « en cours » ou « configuré » | ne lance rien et affiche une opération qui n’existe pas ; restent Prêt, Installé, Échec, À inventorier |
| Changer l’action après un test déjà lancé (`disktest-post-action`) | aucun écran ne l’appelle |

Reportés dans [`PARITE.md`](../../../PARITE.md).

### Écarts constatés avec le moteur

- **Avancement d’un effacement** : le moteur n’en reçoit qu’un journal en texte (`full (/dev/sda) : X / Y MB (Z%)`), sans blocs défectueux ni fin estimée. La maquette montre l’avancement par disque, à extraire de ces lignes ; blocs et fin estimée n’existent que pour les tests.
- **« Lecture approfondie de la surface »** : proposée par la console actuelle, puis refusée à l’envoi (`server/src/pxe/disk_test.rs`, « invalid mode »). Gardée dans la maquette ; à corriger dans le moteur.
- **Windows** : le moteur propose par défaut de répondre aux questions de Windows ; la maquette préremplit « Tout préparer ».

### Ailleurs

Les droits (menus et boutons selon le compte) vont avec les comptes ; les notifications avec le socle commun.

## M2 : systèmes et modèles

Deuxième partie de M2, dessinée le 22 décembre 2026, validée le 23 avec ses trois abandons. Le RAID reste dessiné avec son avertissement.

### Choix

- **Créer un modèle reste une petite fenêtre** : nom, système, version, compte, mot de passe. Tout le reste se règle ensuite, en ouvrant le modèle.
- **Un modèle a sa page, qui dit d’abord ce qu’il fera.** Chaque sujet tient en une ligne (« Sur mesure : 2 disques, 4 partitions », « Valeurs d’origine »). On ouvre seulement celui qu’on veut changer. « Essentiel » et « Avancé », comme dans les réglages.
- **Un seul brouillon, une seule barre « Enregistrer »** pour toutes les pages du modèle : le moteur enregistre le formulaire Debian en une fois. En cas d’erreur, la barre mène à la page concernée.
- **Disques : une ligne par partition, une petite fenêtre pour en changer une.** On part d’un exemple que le moteur accepte, jamais d’une page vide. Les refus du moteur sont annoncés avant d’enregistrer, et ceux de l’installation avant d’installer.
- **Mots** : « volume réuni » pour LVM, « réseau virtuel » pour VLAN, « cartes réunies » pour l’agrégation, avec le terme technique à côté. « Groupe RAID » garde son nom : « miroir » serait faux pour RAID 0, et désigne déjà le serveur de paquets de Debian.
- **Valeur d’origine écrite sous chaque champ avancé** : un champ vide la garde.
- **Une action refusée dit pourquoi** (qui utilise l’image, quel secours manque) au lieu de disparaître.
- **Catalogue** : versions archivées repliées, sélection multiple derrière un bouton. Windows et Red Hat s’ajoutent seuls, car ils demandent une information de plus.
- **Bandeau du modèle, un seul à la fois** : ancien format, puis conflit Git, puis image absente.

### Où est chaque ligne de `PARITE.md`

| Ligne | À l’écran | Captures |
|---|---|---|
| Dernière image de récupération par architecture | Systèmes, « Désactiver » et « Supprimer » refusés avec la raison | 72a |
| Usages : modèles en plus des appareils | Systèmes, « Voir où il est utilisé » | 71, 72 |
| Relancer ; « en attente », « fichiers manquants » ; transferts | Systèmes, état et pied de chaque image | 70, 70a |
| Préparation du système de service | Systèmes, panneau de droite | 70, 70b, 72a |
| Sélection multiple au catalogue | Catalogue, « Choisir plusieurs systèmes » | 73b |
| arm64, canaux, versions archivées | Catalogue, choix du processeur et « Autres versions » | 73a, 73d |
| Windows : lien Microsoft, Server d’évaluation et langues | Catalogue, « Ajouter » | 74, 74a, 74d |
| Import WIM, ESD, WinPE ; empreinte ; préparations récentes | « Mon fichier n’est pas un ISO » ; « Voir les dernières préparations » mène à Activité, Serveur | 74b, 70, 63 |
| Red Hat : plusieurs DVD, import par lien | Catalogue, « Ajouter » | 75, 75a |
| Proxmox : états, média à repréparer | Catalogue et Systèmes | 70, 73, 73c |
| Envoi depuis le navigateur avec progression | Catalogue, « Ajouter Windows » | 74c |
| Dossier d’import : parcourir et créer | Systèmes, « Changer… » | 72b |
| Édition WinPE du client Windows | Abandon validé ci-dessous ; l’édition se choisit dans le modèle | 71a, 77a |
| Modèle sans média : avertissement et téléchargement | Liste des modèles et page du modèle | 76a, 78a |
| Voir, exporter, importer le JSON sans secret | « Exporter », « Importer », « Données brutes » | 76c, 78c, 78k |
| Git : synchroniser, résoudre un conflit, publier | Menu « Importer », menu du modèle, bandeau du modèle | 76a, 76e, 76f, 78b |
| Modèles des neuf familles, édition Windows | Créer un modèle | 77, 77a, 77b, 78m |
| Debian 11 à 14, description, noms, groupes, root, clés, réseau | Nom et système ; Compte et accès ; Réseau | 78, 78d, 78e, 79i |
| Debian avancé : langue, clavier, horloge, miroir, paquets, dépôts, GRUB, fin | Trois pages « Avancé » du modèle | 78f, 78g, 78h |
| Debian avancé : stockage, interfaces, JSON, appareil de référence | Disques ; Réseau ; Données brutes | 78k, 79 à 79h |
| Playbook d’un modèle | Playbook Ansible | 78i, 78j |
| Liste : type, pagination, suppression bloquée | Modèles d’installation | 76, 76a, 76b, 76d |

Aussi dessiné : dupliquer un modèle (76g), lire un modèle d’ancien format (78l).

### Abandons validés le 23 décembre 2026

| Candidate | Raison |
|---|---|
| Sélecteur d’édition WinPE | il règle, pour tout le serveur, l’édition lancée par un appareil sans installation prévue, et seulement parmi les archives WinPE. L’installation choisit déjà l’édition, par le modèle. L’import d’une archive WinPE reste |
| « Modèle historique » et son blocage | données d’avant migration. Reste dessiné en lecture seule (76d, 78l) : à ne pas reprendre dans la console |
| « Index d’inventaire » d’une carte réseau | sans effet : l’installation ne regarde que l’adresse MAC (`server/src/preseed/network.rs`) |

### Situations à montrer

`?montrer=` accepte aussi : `transferts`, `service-echec`, `proxmox-port`, `modeles-nombreux`, `modele-historique`, `git-conflit`, `playbook-attente`. Déjà là et repris ici : `alpine`, `ansible`, `sur-mesure`, `modele-ancien`. `/systemes/modeles?creer=windows` ouvre la création d’un modèle Windows.

### Écarts constatés avec le moteur

- **RAID enregistrable mais pas installable.** L’enregistrement exige une partition `/boot` ordinaire (`server/src/preset_import/validation/partition.rs`) ; l’installation refuse alors toute partition autre que RAID ou démarrage BIOS (`server/src/preseed/partition.rs`). Aucune recette ne passe les deux. La maquette le dit avant et pendant le réglage.
- **Autres recettes enregistrées puis refusées à l’installation** (`server/src/preseed/partition.rs`) : plusieurs disques sans LVM, UEFI et BIOS ensemble, partition UEFI sans taille fixe, volume réuni vide. La maquette prévient.
- **L’export actuel contient l’empreinte du mot de passe** (`/presets/{id}.json`). La maquette suit `API.md` : sans secret. Mais l’import refuse un modèle sans mot de passe ni clé (`server/src/preset_import.rs`) : l’API devra accepter le mot de passe saisi à l’import.
- **Proxmox à repréparer** après un changement d’adresse ou de port : le moteur dit seulement « Échec » (`server/src/web/linux_boot.rs`). La phrase d’explication est à fournir par l’API.
- **Appareil de référence** : le moteur ne propose ses disques et ses cartes qu’après un enregistrement. La maquette les propose tout de suite, à partir de l’inventaire.
- **Aucun téléchargement ne s’annule** : la maquette ne le propose pas. Seul l’envoi depuis le navigateur s’arrête.

La maquette promettait trop ; corrigé :

- désactiver, supprimer, « Où est-il utilisé » et la taille n’existent pas pour Windows, Red Hat et Proxmox ;
- les usages disaient « Installé », ce que le moteur ne sait pas ;
- la colonne « Installations » des modèles n’a pas de source ;
- Windows Server d’évaluation demande une langue, et la duplication d’un modèle un nom.

### Pas montré

- Les droits : le dossier d’import est réservé à l’administrateur.
- La saisie libre du chemin du dossier d’import, et la limite de 256 dossiers affichés.
- Les refus du moteur sur les champs avancés (code de langue, nom de paquet, adresse) : seuls les disques, le réseau, le compte, les clés et le JSON sont vérifiés dans la maquette.
- La tâche Git en cours après « Synchroniser » ou « Publier » : seulement une notification, puis la page Activité.
- Les données d’une recette que l’éditeur ne connaît pas : « Données brutes » ne les garde pas dans la maquette, l’API devra les garder ou les refuser.

## Tranché le 22 décembre 2026

- La nouvelle console ne remplace l’ancienne qu’à fonctions égales : les écrans manquants sont à dessiner d’abord.
- Après une clôture, le moteur acceptera encore le compte rendu de fin d’installation.
- Les tests de disque qui écrivent vont avec l’effacement (« Effacer des disques »).
- Les modèles d’installation restent sous « Systèmes ».

## Par défaut, à corriger si besoin

- L’installation groupée reste derrière la sélection dans la liste.
- Les mots de confirmation du moteur sont conservés (EFFACER, SUPPRIMER, DETRUIRE, REINITIALISER).
- Tailles en Go, comme sur l’étiquette du disque.
- Police de texte : Hanken Grotesk (choix du 23 décembre 2026, à la place de Mona Sans) ; JetBrains Mono est conservée.
