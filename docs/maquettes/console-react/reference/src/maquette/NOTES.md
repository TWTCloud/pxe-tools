# Maquette de la console PXE Tools : notes

Ouvrir `dist/maquette.html` (fichier autonome). Construire : `PAGE=maquette npx vite build`.

- Thème : menu du compte, ou `?mode=clair` / `?mode=sombre` dans l’ancre.
- États à montrer : sélecteur « Maquette » en bas à droite (parc d’exemple, aucun appareil, service de traitement arrêté), ou `?parc=vide`, `?service=arrete`, `?menu=reduit`.
- Les commandes en pointillés marquées « Maquette » simulent l’appareil (apparition, réussite, échec). Elles ne font pas partie de la console.

## Choix de conception

- **Cinq entrées de menu** : Accueil, Appareils, Activité, Systèmes, Réglages. Activité réunit les anciennes pages Activité et Tâches. Systèmes contient les images, le catalogue et les modèles.
- **L’accueil pose une question** : « Quel appareil voulez-vous installer ? ». Sans appareil, il devient un guide en trois étapes, avec la touche de démarrage de chaque marque.
- **Installation en quatre étapes**, une décision par écran. Un clic suffit pour le système et pour le disque. La dernière étape liste les partitions perdues, demande une case à cocher, puis un bouton rouge nommé « Effacer le disque et installer ».
- **Suivi** : une phrase dit toujours quoi faire. Annuler n’existe qu’avant le démarrage. Ensuite, seulement « Clôturer le suivi », qui précise que l’installation peut continuer.
- **Fiche** : le schéma montre ce qui alimente l’appareil (réseau, système, modèle) et ses disques. Sous 940 px de large, il devient une liste.
- **Réglages** : « Essentiel » d’abord, « Avancé » ensuite. Chaque section s’enregistre seule.
- **Mots** : « Prêt à installer » remplace découvert, testé et effacé ; « Jamais démarré » remplace inconnu. PXE, DHCP et Secure Boot sont expliqués là où ils apparaissent.
- **Bleu réservé à l’action** (et au repère du sommaire). Rouge pour ce qui efface.
- **Écarts avec Kumo**, tous dans `theme.css` : gris discret et orange d’alerte un peu plus foncés en clair (contraste 4,5:1), contour des cases plus visible, interrupteur éteint gris clair, tableaux sans rayures.
- **Sur mesure, faute de composant Kumo** : schéma des liaisons sur téléphone, cadre de l’installation, liste des étapes du suivi.

## À développer dans le moteur

Ces éléments sont montrés ou suggérés par la maquette et n’existent pas tels quels :

1. **Causes d’échec en français clair**, avec la marche à suivre. Le moteur garde surtout le signalement brut.
2. **Système installé affiché** dans la liste et la fiche : à déduire de la dernière installation réussie.
3. **Libellés d’état regroupés** (voir « Mots »).
4. **Enregistrement par section** des réglages réseau, avec prise en compte immédiate annoncée à l’écran.
5. **Dates relatives** (« il y a 4 min »).

Absents du moteur, donc non dessinés, mais utiles :

- relancer en un clic une installation échouée, avec les mêmes choix ;
- renommer un appareil sans le réinstaller ;
- proposer de redémarrer l’appareil au moment de programmer son installation (possible aujourd’hui seulement par lots).

## Questions à trancher

1. Les modèles d’installation restent-ils sous « Systèmes », ou méritent-ils leur propre entrée ?
2. L’installation groupée (Debian seulement) reste-t-elle cachée derrière la sélection dans la liste ?
3. Faut-il un seul mot de confirmation au lieu de EFFACER, SUPPRIMER et REINITIALISER ?
4. Tailles en Go, comme sur l’étiquette du disque (choix de la maquette), ou en Gio, comme aujourd’hui ?
5. Les tests de disque qui écrivent, donc effacent, vont-ils avec « Effacer un disque » ? La maquette ne propose que les tests en lecture.
6. Garde-t-on Mona Sans et JetBrains Mono ?
