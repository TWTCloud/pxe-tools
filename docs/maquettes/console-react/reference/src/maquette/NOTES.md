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
- La réservation DHCP reste grisée : l’assistant ne lit pas le réglage réseau, qui vit dans la page Réglages.
- Debian : installer avec le modèle d’une autre série quand la sienne n’a plus d’image (le moteur le permet avec un
  accord explicite).
- Windows : le refus d’une nouvelle installation tant qu’un playbook Ansible attend un Windows Server.
- Images : le refus de supprimer le dernier Debian de secours quand Alpine n’est pas prêt.

## Tranché le 22 décembre 2026

- La nouvelle console ne remplace l’ancienne qu’à fonctions égales : les écrans manquants sont à dessiner d’abord.
- Après une clôture, le moteur acceptera encore le compte rendu de fin d’installation.
- Les tests de disque qui écrivent vont avec l’effacement (« Effacer des disques »).
- Les modèles d’installation restent sous « Systèmes ».

## Par défaut, à corriger si besoin

- L’installation groupée reste derrière la sélection dans la liste.
- Les mots de confirmation du moteur sont conservés (EFFACER, SUPPRIMER, DETRUIRE, REINITIALISER).
- Tailles en Go, comme sur l’étiquette du disque.
- Mona Sans et JetBrains Mono sont conservées.
