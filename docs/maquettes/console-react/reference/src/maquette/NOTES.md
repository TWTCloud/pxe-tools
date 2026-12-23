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
- Stockage, RAID, LVM, VLAN, agrégation : l’assistant prend un modèle sur mesure et montre ce qu’il fera. La recette
  se règle dans les modèles (partie « Systèmes, catalogue et modèles » de `PARITE.md`), pas encore dessinée ici.
- Windows : le refus d’une nouvelle installation tant qu’un playbook Ansible attend un Windows Server.
- Images : le refus de supprimer le dernier Debian de secours quand Alpine n’est pas prêt.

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
