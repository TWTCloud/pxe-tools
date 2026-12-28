<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Cohérence de la console TWT Deploy — décembre 2026

La fiche d’un appareil concentre les écarts. La console partage son cadre de page. Chaque écran assemble ses sections, ses actions et ses libellés. William a validé le 19 décembre 2026 la migration incrémentale vers des composants Rust partagés, de l’inventaire au suivi. La [maquette navigable](maquettes/console-2026-12/index.html) illustre la hiérarchie, les libellés et les interactions retenues pour le développement.

## Périmètre et preuves

**Base auditée** — `main` de `TWTCloud/pxe-tools` à `237cc61379646ff0e5e53f02af91ccb9987d9979`, console Rust sous `server/src/web`, avec son routage dans `server/src/web.rs`. Cet audit complète les constats et les mesures d’accessibilité du [17 décembre, §1–3](audit-ui-console-2026-12.md). Le tableau ci-dessous emploie la même échelle de gravité. Il juge la cohérence du rendu et le risque d’hésitation ou d’erreur pour une personne qui découvre le produit.

La méthode reprend le §1 du 17 décembre. Compilation `--locked --release`, instance `--serve-guided`, HTTP et HTTPS sur `127.0.0.1` seulement, certificat autosigné et contextes Chromium isolés, en `1440×900` et `390×844`, clair et sombre, fuseau UTC et mouvement réduit. Le navigateur bloque les requêtes vers une autre origine. Les bases SQLite sont recréées pour chaque couple taille/thème, d’abord sans données métier, puis avec la fixture. L’activation d’Ansible et l’état « prêt » sont inscrits en SQLite pour rendre la fiche du produit. Le module utilise des données fictives et la base n’a aucun dépôt Ansible configuré. Le test d’écriture programme des opérations dans la base jetable, après l’ouverture des sockets. Aucun exécuteur de tâches ou service DHCP/PXE n’est lancé. Les progressions observées viennent des états et journaux fictifs.

Les **470 PNG** restent locaux. `index-captures.json` répertorie chaque fichier, son URL, son titre et les dimensions mesurées du document. L’entrée `23-fiche` contient aussi les libellés et les styles calculés des sept boutons principaux et la position du titre et des formulaires Ansible par rapport aux cartes `.panel`. Dans les tableaux, `NN-nom` désigne la série `NN-nom-{1440,390}-{clair,sombre}.png`. Les douze WebP de la maquette reprennent six cadrages de la fiche fictive `atelier-01`, dans les deux thèmes. Le comparatif les associe aux mêmes rubriques de la proposition.

### Rejouer les captures

Le [banc de référence en CI](../tools/ui-audit/README.md) fixe la matrice, l’horloge, Chromium et les polices système. Il compare les deux SHA de la PR et publie le rapport et les PNG en artefact.

Pour une exploration locale, lancer les commandes depuis la racine, avec `openssl` et `lsof` disponibles. Pour reproduire les constats historiques de cet audit, passer avec `--binary` le chemin d’un binaire construit à partir de la base auditée.

```sh
cargo build --locked --release --manifest-path server/Cargo.toml
audit_dir=$(mktemp -d)
python3 -m venv "$audit_dir/venv"
"$audit_dir/venv/bin/python" -m pip install playwright==1.58.0
"$audit_dir/venv/bin/python" -m playwright install --no-shell chromium
"$audit_dir/venv/bin/python" tools/ui-audit/capture.py \
  --binary server/target/release/pxe-tools-server --output "$audit_dir/captures"
```

[Outil de capture](../tools/ui-audit/capture.py) et [générateur SQLite](../tools/ui-audit/seed.py). On peut appeler `python3 tools/ui-audit/seed.py "$audit_dir/fixture"` seul, avec un dossier qui n’existe pas encore. Le script produit `db.conf`, la base et des marqueurs de présence de fichiers de démarrage. Il couvre tous les libellés du cycle de vie avec 13 appareils fictifs, des variantes SMART, des partitions, du stockage MMC, des modèles et des opérations. `--empty` crée le même schéma sans données métier. Chaque appareil utilise une MAC locale `02:00:00:00:00:xx`, une adresse du bloc `192.0.2.0/24` lorsqu’elle est connue et des identifiants matériels inventés.

La rubrique Mises à jour exige un binaire Linux. Passer `--linux-apt` avec un dossier de sortie distinct depuis un environnement Linux isolé. La capture `98` a été obtenue dans un conteneur ARM64 sans réseau, sans port publié, avec `lsof` dans le même espace réseau que la console. L’indicateur de mise à jour APT est simulé par sa configuration de rendu et aucune action de paquet n’est envoyée.

Le banc couvre les écrans de la console avec inventaire vide puis peuplé, ainsi que les variantes listées ci-dessous. Les champs DHCP qui dépendent d’une interface physique, le retour d’un fournisseur d’identité réel, l’émission effective d’un certificat ACME, l’installation et l’exécution du module Ansible, ainsi que le téléchargement ou le démarrage effectifs des médias demandent un autre banc. Le contraste et la navigation au lecteur d’écran relèvent du bilan du 17 décembre.

### Familles parcourues

| Famille | Captures de référence |
| --- | --- |
| Assistant et connexion | Accueil, saisie du code et refus, compte, choix du réseau, options, vérification, connexion et mauvais mot de passe, retour de réinitialisation (`01`–`10`). |
| Inventaire | Vue d’ensemble, liste vide et liste peuplée, ajout, fiche nommée, sans nom et sans relevé, matériel ouvert, correction d’état, confirmations d’alimentation, déploiement et suppression groupés (`11`–`12`, `20`–`35`, `77`–`79`, `84`). |
| Installation, diagnostic et effacement | Choix du système, Debian guidé et revue avancée, Ubuntu et Windows, erreurs et programmation locale, états d’attente, de progression, de réussite et d’échec (`26`–`32`, `39`–`44`, `85`–`89`). |
| Activité et tâches | Listes vides ou peuplées, installations filtrées, activité d’un appareil, suivi d’opérations, détail d’une tâche du serveur réussie et en échec, journaux historiques (`13`–`14`, `36`–`46`, `90`–`93`). |
| Images et modèles | Bibliothèque, transferts, catalogue, stockage, formulaires d’import, modèles, création, duplication, réglages Debian et modèle Windows (`15`–`17`, `47`–`63`, `94`). |
| Paramètres et navigation | Général, réseau, iPXE, Ansible, accès console, TLS, WinPE, comptes, droits de groupe OIDC avec fournisseur fictif, jetons, profil, dialogues de danger, notifications, recherche, navigation mobile, erreurs de route et APT (`64`–`76`, `80`–`83`, `95`–`98`). |

## Constats sur `main`

### Fiche d’un appareil

| Constat de William | Écran et preuve sur `main` | Gravité | Règle à appliquer |
| --- | --- | --- | --- |
| Espacements, cartes et titres irréguliers | Fiche `atelier-01`, `23-fiche`, `avant-reglages` et `avant-ansible`. « Suivi », « Matériel » et « Stockage » sont en cartes. « Notes », « Démarrage » et « Automatisation Ansible » sont hors carte. Les titres `h2` de carte font environ 19,5 px, ceux hors carte 22,7 px. L’écart de poids ne correspond pas à une différence de niveau. [Cartes](../server/src/web/devices/inventory.rs#L304), [notes et démarrage](../server/src/web/device_settings.rs#L16), [Ansible](../server/src/web/device_ansible.rs#L201), [styles](../server/src/web/ui/style.css#L923). | Mineur | Un même niveau de section partage le titre, le fond et les espacements. |
| Sept boutons bleus de même poids | **Confirmé sur `main` avec Ansible activé**, fiche `23-fiche` avec les détails repliés. « Programmer une installation », « Enregistrer les notes » et « Enregistrer le démarrage » partagent le style primaire avec les quatre boutons sans variante d’Ansible. Ceux-ci affichent « Synchroniser le dépôt », « Redéployer le rôle », « Réessayer une exécution en échec » et « Enregistrer le redéploiement automatique ». Chromium mesure le même fond bleu `#1260c8`, le même texte blanc à 15 px et la même graisse 660 aux deux tailles et dans les deux thèmes. « Corriger le suivi » fait apparaître un bouton primaire supplémentaire à l’ouverture (`33`). [En-tête](../server/src/web/devices.rs#L400), [réglages](../server/src/web/device_settings.rs#L22), [formulaires Ansible](../server/src/web/device_ansible.rs#L214), [style primaire](../server/src/web/ui/style.css#L181). | Mineur | Un seul bouton principal par zone. Les opérations Ansible ponctuelles sont secondaires et l’enregistrement de la règle automatique reste dans son propre formulaire. |
| « Effacer des disques » au milieu d’actions courantes | Fiche `23-fiche`, section « Opérations PXE ». Le lien d’effacement est déjà rouge et ouvre un formulaire. Il précède le diagnostic et les redémarrages dans la même barre. Les paramètres généraux ont déjà un bloc destructif dédié (`64-parametres`, `80-reset-inventory-dialog`). [Fiche](../server/src/web/devices.rs#L437), [paramètres](../server/src/web/settings.rs#L511). | Majeur | Isoler l’action irréversible dans une section nommée, avec une cible et une revue dédiée. |
| MAC et « Notes » répétés | Fiche sans nom `24-fiche-sans-nom`, puis fiche `23-fiche`. L’adresse `02:00:00:00:00:03` sert de titre et de sous-titre. Le titre et le libellé du champ « Notes » se suivent. [Identité](../server/src/web/devices.rs#L405), [titre](../server/src/web/devices.rs#L431), [notes](../server/src/web/device_settings.rs#L22). | Mineur | Afficher un seul identifiant humain en tête. Associer le champ à un libellé qui précise son usage. |
| Chaînes matérielles brutes | `78-fiche-materiel-et-partitions`, fiche ouverte. « Default string » pour la carte mère, « n/a » pour le fournisseur ou le micrologiciel MMC, CID/CSD hexadécimaux exposés dès l’ouverture du disque. [Conversion du relevé](../server/src/web/devices/inventory.rs#L543), [rendu MMC](../server/src/web/devices/inventory.rs#L477). | Mineur | Un libellé lisible ou un état de collecte explicite. Diagnostic brut accessible sur demande. |
| Relevé SMART vide | `78-fiche-materiel-et-partitions`, `/dev/mmcblk0`. Le verdict est déjà traduit en « Indisponible ». Le reste du bloc SMART aligne les libellés avec des tirets, même lorsque le relevé ne contient aucune métrique. [Rendu SMART](../server/src/web/devices/inventory.rs#L411). | Mineur | Expliquer l’absence une fois. Montrer les métriques lorsqu’elles existent et distinguer un échec de collecte d’un échec matériel. |
| Partitions coupées au milieu des mots et des identifiants | `78-fiche-materiel-et-partitions`, table NVMe. Le navigateur mesure 940 px pour sept colonnes à 1440 px, avec « Capaci » / « té », « Form » / « at » et « /dev/nvme » / « 0n1p1 ». À 390 px, la zone visible est de 264 px pour une table de 448 px, avec « Parti » / « tion » et un UUID sur six lignes. [Colonnes](../server/src/web/devices/inventory.rs#L460), [CSS](../server/src/web/ui/style.css#L821). | Mineur | Préserver les mots et les identifiants. Garder les colonnes utiles à la décision et ouvrir les détails techniques par ligne. |
| Fiche longue, ancres soulignées | `23-fiche` et `77-fiche-premier-ecran`. Fiche `atelier-01` de 4 479 px à 1440 px et 5 626 px à 390 px avec Ansible activé et les détails matériels repliés. Sept ancres font défiler une seule page. Notes, Démarrage et Ansible restent hors de ce menu, et le premier écran précède Matériel, Stockage et Diagnostics avant les opérations. [Menu](../server/src/web/devices.rs#L412). | Mineur | L’essentiel et la prochaine action en premier. Sections navigables qui limitent la densité et gardent un lien direct. |
| Correctifs faits ailleurs absents de la fiche | `21-inventaire` et `23-fiche` affichent « Détecté », respectivement en badge et en texte simple. `27-installation-guidee-bloquee` et `32-diagnostic` proposent des libellés disque distincts. Les paramètres et la fiche placent différemment les actions de danger. | Majeur lorsqu’une cible destructive perd du contexte, mineur pour le badge | Même contrat de présentation pour un état, une cible matérielle et une action de danger. |

### Écarts entre les autres familles de pages

| Écran | Gravité | Preuve et règle enfreinte |
| --- | --- | --- |
| Vue d’ensemble, Tâches, Inventaire | Mineur | `20-vue-ensemble`, `45-taches` et `21-inventaire`. Vue d’ensemble et Tâches surchargent la taille du `h1`. La présence du même cadre n’assure pas une hiérarchie de titre commune. Règle d’en-tête de page. [Surcharge](../server/src/web/ui/style.css#L1016). |
| Installation et effacement | Majeur | `86-installation-prete` affiche le nom de l’appareil, le chemin, la capacité, le modèle et la série lorsque le disque est sélectionné. `31-effacement` et `32-diagnostic` identifient un disque par son chemin et sa série. L’effacement ne rappelle ni le nom ni la MAC de la machine dans le formulaire. Règle d’identification de la cible et de revue des conséquences. |
| Inventaire, inscription, assistant et formulaires | Mineur | `84-ajout-mac-invalide`, `05-assistant-reseau`, `85-installation-nom-invalide` et `88-effacement-confirmation-invalide`. On peut corriger une installation ou un effacement depuis le formulaire. L’ajout manuel répond en texte brut et la fiche affiche « Détecté » dès l’ajout manuel, alors que le premier relevé est encore attendu (`84-fiche-nouvel-appareil`). Règle de conservation de la saisie et de retour au champ, et distinction entre inscription et observation. [Ajout](../server/src/web/devices.rs#L64). |
| Activité, suivi et fiche en cours | Mineur | `36-activite`, `39-suivi-attente`, `40-suivi-en-cours`, `42-suivi-echec` et `90-fiche-installation-en-cours`. Le suivi détaillé donne un jalon et un lien de retour. La fiche de la même machine en cours donne une progression issue d’un second flux. Deux états visibles peuvent demander une explication à l’opérateur. Règle de cohérence des états et de leur provenance. |
| Images, Modèles, comptes | Mineur | `47-images`, `57-nouveau-modele` et `71-comptes`. Images place la navigation et son action dans un bloc adjacent au titre. Les modèles et les comptes déplacent leur action dans le corps. Une création de compte s’ouvre en dialogue, un modèle sur une page, avec des repères de retour différents. Règle d’en-tête et de barre d’actions, quelle que soit la surface. |
| Paramètres, erreurs et retour | Mineur | `64-parametres`, `50-stockage-iso`, `75-introuvable` et `76-fiche-introuvable`. Les réglages regroupent les risques et les aides dans la console. Une route inexistante ou une fiche supprimée donne du texte brut, sans navigation. Règle de retour contextuel, y compris quand une cible disparaît. |

Depuis le 17 décembre, le Debian guidé vérifie certains prérequis à l’affichage (`27`), conserve les choix lors d’un refus et redemande le consentement (`85`). Il nomme l’effacement effectif (`86`). Le suivi annonce la prochaine étape et permet d’annuler une installation en attente (`39`, `87`). Le choix du système affiche la disponibilité des images (`26`). Les badges d’inventaire ont des variantes, les commandes d’alimentation demandent confirmation et le mode d’effacement est expliqué (`21`, `79`, `31`). Ces rendus servent de références pour les migrations suivantes. [Audit du 17 décembre, UI-01 à UI-08 et UI-16 à UI-17](audit-ui-console-2026-12.md#3-constats).

## Inventaire fonctionnel de la fiche

Le [comparatif](maquettes/console-2026-12/comparaison.html) met en regard les fonctions de la même fiche `atelier-01`, issue de `main` avec Ansible activé et représentée dans la maquette. La fiche de référence est ouverte avec les droits d’administration. Les variantes liées aux droits et à l’état de l’appareil restent des conditions d’affichage dans le produit.

| Fonction sur `main` | Emplacement proposé et condition d’accès |
| --- | --- |
| Identité, état, dernière observation, adresse et prochaine instruction. Retour à l’inventaire. [Identité](../server/src/web/devices.rs#L392), [suivi](../server/src/web/devices/inventory.rs#L93). | [Vue d’ensemble](maquettes/console-2026-12/appareil.html#apercu) pour le résumé, et fil d’Ariane « Inventaire » pour le retour. |
| Programmer une installation. Voir la dernière installation et, lorsqu’une installation est programmée, ouvrir son suivi ou annuler sa programmation. [Entrée](../server/src/web/devices.rs#L400), [suivi et annulation](../server/src/web/devices/inventory.rs#L147). | « Programmer une installation » dans l’en-tête. Le [scénario d’installation programmée](maquettes/console-2026-12/appareil.html?installation=programmee#suivi-appareil) affiche le lien de suivi et l’annulation. Le [scénario installé](maquettes/console-2026-12/appareil.html?installation=atelier-01#suivi-appareil) donne accès à la dernière installation. |
| Redémarrer, arrêter, redémarrer pour refaire l’inventaire, entrer en récupération ou en sortir. L’état d’envoi, le détail de la tâche et l’annulation de l’instruction sont conditionnels. [Opérations](../server/src/web/devices.rs#L437), [état de commande](../server/src/web/devices/command_status.rs#L10), [annulation](../server/src/web/devices/inventory.rs#L184). | [Actions](maquettes/console-2026-12/appareil.html#actions), bloc d’alimentation et dialogues de confirmation. Une commande simulée affiche son résultat. La sortie de récupération apparaît lorsque le mode est actif. |
| Programmer un diagnostic de disque, annuler un diagnostic actif, consulter l’historique des tests et leurs résultats par disque. [Opérations](../server/src/web/devices.rs#L442), [historique disque](../server/src/web/devices/disk_history.rs#L15). | [Stockage · Diagnostics](maquettes/console-2026-12/appareil.html#diagnostics), avec accès à la simulation de diagnostic et historique par disque. L’annulation apparaît dans l’état « diagnostic programmé ». |
| Modifier les notes. [Formulaire](../server/src/web/device_settings.rs#L22). | [Vue d’ensemble · Notes](maquettes/console-2026-12/appareil.html#notes-appareil), champ éditable et bouton d’enregistrement. |
| Régler le protocole de démarrage (HTTP ou TFTP) et la source du démarrage local. Consulter et retirer une réservation DHCP si elle existe. [Réglages](../server/src/web/device_settings.rs#L27), [réservation](../server/src/web/devices.rs#L416). | [Démarrage](maquettes/console-2026-12/appareil.html#demarrage), réglages éditables et [variante avec réservation](maquettes/console-2026-12/appareil.html?reservation=active#reservation-dhcp). |
| Automatisation Ansible lorsque le module est activé. Synchroniser le dépôt, redéployer le rôle, réessayer une exécution en échec, et régler puis enregistrer le redéploiement automatique de l’appareil. [Automatisation](../server/src/web/device_ansible.rs#L201). | [Ansible](maquettes/console-2026-12/appareil.html#ansible). Les trois commandes ponctuelles ont leurs propres retours et la règle automatique a sa propre case et son bouton d’enregistrement. |
| Dernier démarrage réseau, menu GRUB servi par défaut, entrée lancée et historique des menus avec adresse et horodatages. [Historique GRUB](../server/src/web/devices/inventory.rs#L249). | [Historique · Menus GRUB](maquettes/console-2026-12/appareil.html#menus-grub), résumé du dernier menu et tableau déroulable. |
| Derniers événements, horodatage et accès à l’activité filtrée sur l’appareil. [Lien d’en-tête](../server/src/web/devices.rs#L403), [événements](../server/src/web/devices/inventory.rs#L224). | [Historique · Derniers événements](maquettes/console-2026-12/appareil.html#evenements) et « Voir l’activité ». L’en-tête de la fiche donne aussi accès à l’activité de l’appareil. |
| Corriger le suivi. L’action change l’état dans TWT Deploy et clôture le suivi des opérations actives. [Formulaire](../server/src/web/device_settings.rs#L44). | [Vue d’ensemble · Corriger le suivi](maquettes/console-2026-12/appareil.html#corriger-suivi), choix d’état et rappel de l’effet sur le suivi local. |
| Afficher l’équipement, le processeur, le micrologiciel, la mémoire et les périphériques relevés. Divulgation de l’inventaire JSON pour l’administrateur. [Inventaire](../server/src/web/devices/inventory.rs#L296). | [Matériel](maquettes/console-2026-12/appareil.html#materiel), avec résumé et détails techniques repliables. |
| Examiner les supports, leur identité, leurs partitions et systèmes de fichiers, les relevés SMART et les données MMC. [Stockage](../server/src/web/devices/inventory.rs#L371). | [Stockage](maquettes/console-2026-12/appareil.html#stockage), identités et partitions au premier niveau, relevés et valeurs brutes dans les détails. |
| Effacer un ou plusieurs disques et supprimer la fiche avec son historique. [Effacement](../server/src/web/devices.rs#L440), [suppression](../server/src/web/devices.rs#L496). | [Actions](maquettes/console-2026-12/appareil.html#actions), zone de danger avec deux parcours distincts et confirmation explicite. La simulation d’effacement porte sur une cible par revue. |

## Pourquoi les corrections restent locales

La console partage le cadre de page, quelques aides de rendu et une feuille de style. `ui::page` reçoit le corps sous forme de `&str`. `ui::console` produit le titre et la navigation, puis insère ce corps déjà mis en forme. Les modules de route choisissent leurs balises, leurs classes et leur présentation à partir des données. Le cadre commun leur laisse ces décisions. Une modification se propage aux appels du même composant et aux éléments correspondant aux mêmes sélecteurs CSS. [API de rendu](../server/src/web/ui.rs#L686), [assemblage](../server/src/web/ui.rs#L848), [exemple d’insertion](../server/src/web/ui.rs#L869).

| Élément | Implémentations et effet sur `main` |
| --- | --- |
| **Identité d’un disque** | Le formulaire Debian guidé appelle `Device::disk_label`, qui ajoute au chemin la capacité et le modèle d’un rapport unique avant le numéro de série. L’effacement et le diagnostic assemblent chacun leur libellé avec le chemin et le numéro de série. Même disque, même source d’identité, trois rendus. L’amélioration UI-03 est donc visible dans le formulaire Debian guidé. Son extension à l’effacement et au diagnostic demande de les brancher sur le format commun. [Format guidé](../server/src/web/devices.rs#L350), [appel](../server/src/web/devices.rs#L597), [effacement](../server/src/web/devices/wipe.rs#L100), [diagnostic](../server/src/web/devices/diagnostics.rs#L67). |
| **État d’un appareil** | L’inventaire calcule le ton selon l’état machine, puis appelle `ui::status_badge`. La fiche réemploie le même libellé via `device_status_label` mais le rend comme texte dans une liste clé-valeur. Le sélecteur « Corriger le suivi » a rejoint la même table de libellés, ce qui résout UI-10. Le ton, la forme et le vocabulaire peuvent donc encore évoluer séparément. Le composant de présentation devra distinguer le cycle de vie, l’exécution d’une opération et la dernière observation. [Catalogue des états](../server/src/web/admin.rs#L32), [ton de l’inventaire](../server/src/web/fleet.rs#L41), [badge de l’inventaire](../server/src/web/fleet.rs#L357), [texte dans la fiche](../server/src/web/devices/inventory.rs#L114), [sélecteur de correction](../server/src/web/device_settings.rs#L44), [rendu du badge](../server/src/web/ui.rs#L334). |
| **Tableaux et identifiants** | Le correctif UI-12 rend insécables les éléments `code` des cellules d’identité et d’IP dans `.fleet-table`. La fiche construit les partitions avec son aide interne `table` et un conteneur générique `.table-region` à minimum fixe, puis écrit les identifiants comme texte dans des `td`. La fiche hérite de `overflow-wrap: anywhere` et réaffirme la règle dans ses cellules. Les sept colonnes peuvent ainsi rétrécir en cassant les en-têtes et les identifiants. [Sélecteur de l’inventaire](../server/src/web/ui/style.css#L1619), [conteneur générique](../server/src/web/ui/style.css#L821), [règle de la fiche](../server/src/web/ui/style.css#L1375), [colonnes de partitions](../server/src/web/devices/inventory.rs#L460), [rendu d’une cellule](../server/src/web/devices/inventory.rs#L517). |
| **Sections, titres et actions** | La fiche empile les cartes Matériel et Stockage avec les titres et formulaires nus de Notes, Démarrage et Ansible. Le `h2` générique fait `1.42rem`, le `h2` enfant direct d’une carte `1.22rem`. L’écart d’espacement suit le même sélecteur. Les réglages généraux isolent les opérations destructrices dans une section avec leurs conséquences. La fiche pose « Effacer des disques » au début du même groupe flex que le diagnostic et les commandes d’alimentation. La classe danger modifie les couleurs de la commande, tandis que le placement vient du HTML de la route. [Cartes de la fiche](../server/src/web/devices/inventory.rs#L296), [Notes et Démarrage](../server/src/web/device_settings.rs#L16), [Ansible](../server/src/web/device_ansible.rs#L201), [styles de titres](../server/src/web/ui/style.css#L100), [titre de carte](../server/src/web/ui/style.css#L923), [groupe PXE](../server/src/web/devices.rs#L437), [zone de danger des paramètres](../server/src/web/settings.rs#L511). |
| **Progression d’une installation** | Le suivi d’une action applique le catalogue de jalons et les événements de la machine, avec étape courante, horaire et message d’action. La fiche utilise les lignes `task_phases` pour la progression Debian ou l’effacement, une liste d’étapes écrite localement et une barre native. Cela explique que l’enrichissement des étapes du suivi détaillé ait une portée limitée. Pour les rapprocher, il faut d’abord consolider la présentation de l’état connu et expliciter les différences entre les signaux. [Suivi de l’action](../server/src/web/activity.rs#L695), [source et rendu des jalons](../server/src/web/activity/steps.rs#L28), [étape courante](../server/src/web/activity/steps.rs#L88), [phases dans la fiche](../server/src/web/activity/progress.rs#L77), [appel de la fiche](../server/src/web/devices/inventory.rs#L211). |

### Classes des boutons et des liens d’action

La règle `button, .button` donne la géométrie, le cadre et la typographie du bouton. `button--quiet` et `button--danger` appliquent les couleurs de la variante. Les deux écritures existent dans les écrans audités. Chromium a ajouté ou retiré uniquement `button` sur le même élément, à 1440 px en clair et à 390 px en sombre. La mesure porte sur les dimensions et les styles calculés au repos. [Règles de base et variantes](../server/src/web/ui/style.css#L181).

| Écran et écriture observée | Effet de la classe `button` |
| --- | --- |
| Recherche rapide (`82`), **Fermer la recherche**, `<button class="button--quiet">`. Effacement (`31`), **Programmer l’effacement**, `<button class="button--danger">`. [Recherche](../server/src/web/ui.rs#L720), [effacement](../server/src/web/devices/wipe.rs#L150). | Aucun écart mesuré en ajoutant `button`. Le sélecteur d’élément `button` fournit déjà le cadre et les deux éléments mesurent 44 px de haut. |
| Fiche (`77`), **Activité**, `<a class="button button--quiet">`, et **Effacer des disques**, `<a class="button button--danger">`. [Activité](../server/src/web/devices.rs#L404), [effacement](../server/src/web/devices.rs#L440). | En retirant `button`, les deux liens passent de 44 à 25 px, perdent leur bordure et leur marge intérieure, et redeviennent soulignés. Les couleurs de variante restent présentes. |
| Notifications (`81`), **Toutes**, `<button class="button button--quiet">`. [Filtre](../server/src/web/ui.rs#L668), [styles du filtre](../server/src/web/ui/style.css#L483). | Ici, le sélecteur contextuel `.notification-filters .button` donne une présentation compacte. Retirer la classe fait passer le bouton d’environ 30 à 44 px et retire les styles liés à `aria-pressed` de ce groupe. |

**Gravité mineure.** Le résultat varie selon la balise et le parent. Normaliser les attributs par remplacement global changerait des contrôles existants. Un composant commun devrait choisir la balise selon l’action, porter la variante et expliciter le format compact ou sélectionné. Les comparaisons visuelles du lot 1 doivent couvrir ces cas.

### Mesures du code

Le relevé transmis le 19 décembre indique **44 fichiers Rust**, **2 768 lignes de CSS**, **92 valeurs d’espacement**, **45 tailles de police** et **45 % de déclarations qui contournent les variables**. Sur `237cc613`, le manifeste et les appels de rendu confirment l’assemblage manuel. Un comptage textuel à périmètre explicite recense 46 fichiers contenant des marqueurs de balises parmi 73 fichiers Rust sous `server/src/web`, avec retrait des fichiers de test dédiés du numérateur. Il retrouve 2 768 lignes, 45 expressions de taille de police, 122 expressions d’espacement et 377 déclarations sans `var(` sur 815 (46,3 %). Les nombres 44, 92 et 45 % restent ceux du relevé initial, dont le filtre exact est inconnu. [Manifeste](../server/Cargo.toml), [feuille](../server/src/web/ui/style.css).

Le comptage inclut les remises à zéro et les déclarations conditionnelles. Il compare le texte des expressions après réduction des espaces et identifie l’usage de variable par la présence de `var(`. Une valeur composée qui contient une longueur et une variable entre dans ce groupe. Le périmètre couvre les propriétés `margin*`, `padding*`, `gap`, `column-gap`, `row-gap` et `font-size`.

```bash
git ls-files 'server/src/web/*.rs' | wc -l
rg -l -g '*.rs' -g '!*_tests.rs' -g '!tests.rs' -g '!testing.rs' \
  '<(html|main|h[1-6]|a|div|section|dialog|tbody|table|span|li|p|label|input|form|details|nav)\b' \
  server/src/web | wc -l
wc -l server/src/web/ui/style.css
python3 - <<'PY'
from pathlib import Path
import re

css = Path("server/src/web/ui/style.css").read_text()
css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
declarations = re.findall(
    r"(?<![\w-])(font-size|(?:margin|padding|gap|(?:row|column)-gap)(?:-[a-z]+)*)"
    r"\s*:\s*([^;{}]+)", css
)
for family in ("espacements", "texte"):
    values = [
        " ".join(value.split())
        for prop, value in declarations
        if (prop == "font-size") == (family == "texte")
    ]
    print(family, len(values), len(set(values)),
          sum("var(" not in value for value in values))
PY
# Famille, déclarations, expressions distinctes, déclarations sans var(
# espacements 675 122 238
# texte 140 45 139
```

## Options de mise en œuvre

L’effort s’exprime en jours-personne, pour le premier parcours Inventaire → fiche → installation → suivi et effacement, avec tests et intégration au dépôt. L’estimation suppose une personne familière du serveur et les choix produit validés.

| Option | Effort initial | Risque | Licence et distribution | Maintenance |
| --- | --- | --- | --- | --- |
| **Composants Rust partagés** | **8 à 13 j**. Extraire les rendus stables et migrer les appels par parcours. | **Faible à moyen**. L’encodage HTML reste explicite. Protéger les attributs de formulaire, la navigation et les fragments actualisés avec des tests. | Aucune nouvelle dépendance. Nouveaux fichiers du produit en LGPL-3.0-only selon sa convention. [Manifeste](../server/Cargo.toml). | Une chaîne de compilation. Composants appelés depuis la page complète et les fragments, contrats de rendu Rust courts et un catalogue de référence. |
| **Gabarits côté serveur** | **10 à 16 j** avec Askama. Ajouter la dépendance, typer les données et introduire le gabarit commun et ses blocs au fil des routes. Maud permet un passage progressif aux macros dans le code Rust. MiniJinja demande en plus de fixer la configuration du rendu et des champs absents. | **Moyen**. Askama compile les gabarits et échappe les variables en HTML par défaut. Les premiers écrans cumuleraient chaînes HTML héritées et gabarits, avec risque de double échappement à la jonction. Maud compile également le rendu. MiniJinja traite les gabarits à l’exécution. [Syntaxe Askama](https://askama.rs/en/stable/template_syntax.html#html-escaping), [Maud](https://github.com/lambda-fairy/maud), [documentation MiniJinja](https://docs.rs/minijinja/latest/minijinja/). | Askama et Maud sous MIT ou Apache-2.0. MiniJinja sous Apache-2.0. Conserver les notices, vérifier les dépendances transitives de la version retenue et actualiser l’inventaire de distribution. [Askama](https://github.com/askama-rs/askama/blob/main/Cargo.toml), [Maud](https://github.com/lambda-fairy/maud/blob/main/Cargo.toml), [MiniJinja](https://github.com/mitsuhiko/minijinja/blob/main/minijinja/Cargo.toml). | Askama facilite la revue de fichiers HTML séparés et la composition de gabarits. Maud conserve les rendus près des types Rust. MiniJinja facilite le chargement de gabarits, avec des tests de rendu nécessaires à chaque surface. |
| **Base Tailwind CSS et un gabarit par composant** | **12 à 20 j**. Définir les échelles et les couleurs dans un thème, ajouter un fichier Askama par composant (`bouton.html`, `section.html`, `badge.html`, etc.), remplacer les premiers appels et générer un CSS statique intégré au binaire. [Thème Tailwind](https://tailwindcss.com/docs/theme), [inclusions Askama](https://askama.rs/en/stable/template_syntax.html#include). | **Moyen à élevé**. La migration change le HTML et le CSS. Preflight peut affecter les écrans hérités. On peut le laisser désactivé pendant le pilote. Le générateur doit repérer les noms de classes complets des variantes. [Preflight](https://tailwindcss.com/docs/preflight), [détection des classes](https://tailwindcss.com/docs/detecting-classes-in-source-files). | Tailwind est MIT, Askama MIT ou Apache-2.0. Conserver les notices et contrôler les versions intégrées. Le CSS compilé peut être embarqué et servi localement sous la distribution actuelle. [Licence Tailwind 4.3.3](https://github.com/tailwindlabs/tailwindcss/blob/v4.3.3/LICENSE), [notices du dépôt](../THIRD-PARTY.md#L12). | Une compilation CSS reproductible en plus de Rust. Chaque gabarit centralise les classes et la structure d’un composant. Le thème commun et des variantes bornées évitent que les classes utilitaires soient recomposées différemment dans chaque page. |
| **Interface distincte avec bibliothèque de composants** | **20 à 35 j** pour un premier parcours, avec l’exemple React et MUI Core. Définir les contrats de lecture et d’écriture et créer la chaîne de construction web. | **Élevé**. Refaire la navigation, la validation, la reprise après expiration de session, les droits et le suivi pendant la coexistence des deux interfaces. Vérifier la distribution hors ligne. | React et MUI Core sont MIT. Vérifier l’arbre npm, les notices des ressources distribuées et les conditions propres aux extensions ou composants payants. [React](https://github.com/facebook/react/blob/main/LICENSE), [MUI Core](https://github.com/mui/material-ui/blob/master/LICENSE). | Deux chaînes à mettre à jour et un contrat d’API versionné. La bibliothèque fournit des composants, et TWT Deploy reste responsable de leur composition, du thème et des règles du métier. |

L’ancienne console PHP utilisait déjà Tailwind 4.3.3. `app/src/assets/tailwind.css` importe Tailwind avec ses feuilles de jetons, de composants et de mise en page. Le layout PHP charge la feuille compilée, et les vues utilisent déjà des partiels pour les badges et les sections. Ce précédent donne des motifs à étudier, puis à porter par composant selon les échelles retenues. Le serveur Rust embarque aujourd’hui sa propre feuille. [Source CSS PHP](../app/src/assets/tailwind.css), [layout PHP](../app/src/Views/layout.php#L28), [partiel de badge](../app/src/Views/machines/_status_badge.php), [version et CLI historiques](../THIRD-PARTY.md#L12), [intégration Rust](../server/src/web/ui.rs#L17).

> Depuis cet audit, TWT Deploy est passé sous AGPL-3.0-only. Ces licences permissives restent compatibles.

Les licences permissives examinées permettent de conserver la LGPL-3.0-only du code TWT Deploy avec les notices et conditions tierces. Le contrôle porte sur les versions et les artefacts effectivement distribués via APT et Docker. [Guide GNU sur les compatibilités](https://www.gnu.org/licenses/quick-guide-gplv3.pdf#page=4), [inventaire des licences et sources de TWT Deploy](../THIRD-PARTY.md).

**Recommandation validée.** Partir de composants Rust partagés. Déplacer en premier les décisions déjà répétées, telles que le libellé d’un disque, la variante d’un état machine et la sémantique d’une barre d’actions. Faire recevoir aux composants des objets de présentation typés et transmettre une variante explicite à chaque rendu. Échapper les données de texte et réserver les fragments HTML au rendu des composants. Cette approche permet de livrer et de revoir un parcours à la fois avec les points d’entrée serveur actuels. Si la composition HTML et le maintien des règles CSS restent coûteux après le premier parcours, le même catalogue permet de comparer un essai Askama seul et un essai Askama avec Tailwind. [Échappement déjà disponible](../server/src/web/admin.rs#L1006), [fragment initial et actualisé depuis le même rendu](../server/src/web/devices.rs#L278).


## Trois références du domaine

Comparaison documentaire des interactions publiques. La colonne TWT Deploy décrit ce que la maquette reprend pour le parcours novice.

| Console | Interaction documentée | Application dans la proposition |
| --- | --- | --- |
| Canonical MAAS | Une liste de machines expose leur état et permet l’ajout manuel. La fiche sépare le résumé, le matériel et le stockage. Le déploiement s’inscrit dans un cycle explicite, et l’effacement se choisit lors de la libération d’une machine. [Machines dans l’interface MAAS](https://canonical.com/maas/docs/stable/explanation/machine-basics/), [gestion et effacement](https://canonical.com/maas/docs/3.7/how-to-guides/manage-machines/). | Mettre le cycle de vie dans l’en-tête et le détail matériel dans sa section. Donner à l’effacement une action dédiée, visible et distincte de l’installation. |
| Foreman | Le parcours de création PXE sépare l’hôte, ses interfaces et le système d’exploitation. Depuis la liste des hôtes découverts, la MAC est reprise et un groupe peut préremplir les champs. [Création d’hôte PXE et création depuis la découverte, §8.5 et §10.6](https://docs.theforeman.org/3.18/Provisioning_Hosts/index-foreman-el.html). | Reprendre la cible connue et conserver le lien vers sa fiche. Préremplir l’édition guidée par un modèle, puis vérifier le disque exact et le résultat prévu avant la validation. |
| Proxmox VE | Une arborescence maintient le contexte de la ressource pendant la consultation de ses panneaux. Les tâches récentes restent accessibles dans le journal, et le détail d’une tâche montre son résultat et sa sortie. [Guide d’administration, interface graphique §4.1–4.4](https://pve.proxmox.com/pve-docs/pve-admin-guide.pdf#page=120). | Garder le lien appareil ↔ suivi. Exposer d’abord l’état et le prochain geste, puis le journal détaillé. |

## Système de design proposé

| Échelle | Valeurs | Usage |
| --- | --- | --- |
| Espacements | **4, 8, 12, 16, 24, 32, 48 px** | 4 à 8 au sein d’un libellé et de son aide, 12 à 16 dans un contrôle ou une ligne, 24 pour une section, 32 à 48 entre régions. Donner un nom de rôle aux valeurs dans le code quand le même rôle se répète. |
| Texte | **12, 14, 16, 20, 24, 32 px** | 12 pour un complément, 14 pour un libellé, 16 pour la lecture et les champs, 20 pour un titre de section, 24 pour un niveau intermédiaire ou un titre de page compact, 32 pour un titre de page. Garder les tailles en `rem` et laisser le navigateur agrandir les textes. |
| Thèmes | Fond, surface, texte, texte secondaire, bordure, accent, focus, danger et tons d’état | Les thèmes fixent les valeurs de ces rôles. Une action ou un état conserve le même sens en clair et sombre. Le focus est visible et le texte du badge porte l’information. |

[Catalogue des composants](maquettes/console-2026-12/composants.html).

| Composant | Contrat proposé |
| --- | --- |
| En-tête de page | Retour ou fil d’Ariane quand la page dépend d’un écran parent, titre unique, contexte, état éventuel et action principale. Pour un appareil, le nom et la MAC ont chacun une place définie. |
| Section | `section` nommée par son titre, même échelle de titre et même espacement entre titre, contenu et pied. Les sections lourdes se chargent ou s’ouvrent à la demande. Liens directs et historique du navigateur conservés. |
| Liste clé-valeur | `dl` pour les observations. Placer l’unité avec la valeur et l’heure avec la source d’observation. Une valeur d’état se lit comme dans l’inventaire. |
| Tableau | En-têtes et relations sémantiques. À 390 px, les colonnes d’identification et d’état restent lisibles. Un défilement horizontal local ou une ouverture par ligne donne la place aux données détaillées et à la copie. |
| Barre d’actions | Un seul bouton principal par zone, une formulation verbe + objet. L’installation annonce l’effacement lors de la revue. L’effacement se trouve dans une zone dédiée et la confirmation répète la machine, le disque, la série et la portée. |
| Formulaire | Libellé associé, aide et unité visibles, valeurs effectives explicites. Une erreur de validation indique le champ, la règle et le prochain geste, en conservant les valeurs ordinaires déjà saisies. Un changement de cible demande une nouvelle confirmation. |
| État vide | Expliquer si la liste est vide, le relevé absent, l’accès insuffisant ou l’opération en attente. Proposer l’action qui permet de continuer quand elle existe. |
| Badge | Libellé court issu du catalogue d’états. Variantes pour information, activité, succès, attention et échec. Distinguer « Détecté » (cycle de vie) d’« En cours » (opération) et d’une joignabilité inconnue. |
| Date | Un composant émet un `<time>` avec un instant ISO 8601 en UTC dans `datetime` et un texte UTC lisible dans le HTML. Le navigateur convertit les dates opérationnelles à l’heure locale et indique son décalage. Les journaux techniques utilisent le même composant en mode UTC. |

**Données brutes.** Normaliser à la présentation les chaînes de substitution connues (`Default string`, `n/a`, vide) dans les champs concernés. Si la donnée est facultative et redondante, la retirer du résumé. Si elle est nécessaire pour décider, dire « Non renseigné », « Non collecté », « Non applicable » ou « Lecture impossible » selon le signal disponible. Un relevé SMART sans résultat tient sur une ligne, avec le dernier relevé exploitable lorsqu’il existe. Traduire les codes énumérés connus. Laisser CID/CSD, UUID et JSON intacts sous « Détails techniques », avec un affichage copiable. Conserver le chemin et la série vérifiée d’un disque dans la revue d’une action, même si les détails techniques sont repliés. Utiliser les unités binaires pour les valeurs issues d’octets, avec la même précision sur les pages qui comparent les disques.

## Test de prise en main à faire avec un novice

Commencer sur `index.html`, à 1440 px, puis refaire le parcours à 390 px avec le clavier quand il est disponible. Donner seulement les objectifs de gauche et demander à la personne de décrire ce qu’elle comprend avant de confirmer. L’observateur note le premier clic, le temps avant le bon écran, les retours, les demandes d’aide et la cible annoncée. Intervenir uniquement si la personne se déclare bloquée. Les instructions détaillées à droite servent à la personne qui observe.

| Objectif à donner | Chemin attendu et critères de réussite |
| --- | --- |
| 1. « Faites apparaître `atelier-neuf` dans l’inventaire. Son adresse MAC est `02:00:00:00:00:20`. » | Ouvrir « Ajouter un appareil » depuis l’inventaire. Essayer une adresse incomplète, puis saisir la MAC et le nom. Le formulaire doit indiquer comment corriger la saisie ou afficher une fiche qui reprend la MAC. La personne explique qu’un premier démarrage réseau sert à relever le matériel. |
| 2. « Installez Debian sur le NVMe d’`atelier-neuf`. Laissez le SATA intact. » | Sur la fiche, simuler le premier démarrage réseau pour recevoir l’inventaire. Ouvrir la programmation, vérifier Debian et le modèle standard, sélectionner le NVMe `AUDIT-NVME-32` par sa capacité et sa série. Vérifier le récapitulatif avant de confirmer. La personne doit pouvoir nommer le disque qui perdra ses données et le moment où l’installation commencera. |
| 3. « Dites-moi si l’installation a commencé et ce qu’il faudrait faire ensuite. » | Ouvrir le suivi depuis le résultat de programmation. Identifier d’abord l’attente de démarrage réseau, puis examiner les états d’avancement et d’échec simulés. Trouver la fiche et l’action pertinente pour une installation encore en attente. La personne distingue un événement observé d’une étape attendue. |
| 4. « Une fois Debian installé, préparez l’effacement du seul SATA d’`atelier-neuf`. » | Depuis la fiche, repérer la zone de danger et ouvrir l’effacement. Choisir le SATA `AUDIT-SATA-32`, vérifier le mode et repérer le retour avant validation. La cible relue doit correspondre au SATA et la confirmation demander une action explicite. Une mauvaise cible ou une confirmation accidentelle fait échouer le test, même si le bon écran a été trouvé. |

**Exécution sur le produit.** Chromium a joué l’ajout manuel, le refus d’une MAC incomplète (`84`), le refus d’installation et la nouvelle validation (`85`–`87`), puis le refus et la programmation de l’effacement du seul SATA (`88`–`89`), toujours sur `atelier-neuf`. Le relevé du premier démarrage et les jalons en cours et terminé sont insérés en SQLite. Le scénario vérifie aussi la mise en file et la cible enregistrée. Une séance avec une personne novice reste à organiser pour observer la prise en main.

**Exécution sur la maquette.** Ouvrir `index.html` par double-clic. La simulation utilise un script local pour les interactions, le thème et les dates. Le [contrôle Chromium](../tools/ui-audit/verify_mockup.py) vérifie la navigation, les douze WebP, les ancres, le thème et le débordement horizontal. Il couvre aussi les fonctions de la fiche, le changement de date selon le fuseau, l’affichage UTC de secours sans JavaScript et le journal technique GRUB en UTC. Avec le même environnement Playwright que plus haut, lancer `python tools/ui-audit/verify_mockup.py` depuis la racine.

## Choix validés (19/12/2026)

| Décision | Règle validée |
| --- | --- |
| Architecture et séquencement | Composants Rust partagés et migration incrémentale. |
| Organisation de la fiche | Dans l’ordre, Vue d’ensemble, Matériel, Stockage, Actions, Démarrage, Ansible et Historique. L’onglet Ansible apparaît seulement si le module est activé. Stockage accueille les tests de disque et Vue d’ensemble la correction du suivi. |
| Libellé d’un appareil sans nom | Titre « Appareil sans nom » et MAC affichée une seule fois. La liste reste filtrable par MAC. |
| Opérations d’alimentation et zone de danger | Commandes courantes accessibles depuis la fiche avec confirmation et retour d’état. Effacer un disque et supprimer une fiche ont deux revues distinctes dans la zone de danger. L’installation décrit l’effacement dans sa propre revue. |
| Actions Ansible | Séparer les commandes ponctuelles du réglage par appareil. L’accès aux commandes est soumis aux droits de l’opérateur. |
| Journaux détaillés | La maquette montre les retours des commandes et l’historique des diagnostics avec des exemples brefs. Les liens conditionnels vers la tâche du serveur et les rapports détaillés exigent des données d’exécution. Conserver ces accès dans le produit lorsque le résultat et les droits les permettent. |
| Dates et précision du suivi | Afficher l’heure locale du navigateur avec le fuseau indiqué. Garder les journaux techniques en UTC. Donner le prochain geste et l’état de mise en file en premier. Afficher l’étape courante lorsque les données la justifient. |
| Sélection et confirmation d’effacement | Laisser la sélection des disques vide au chargement. La revue rappelle l’appareil, la cible et le mode d’effacement. Saisir `EFFACER` après cette revue pour confirmer. La maquette illustre une cible par revue. |

## Sélection des versions dans « Ajouter des images »

Le tableau commun présente les versions par série, avec une colonne Intel /
AMD et une colonne ARM. Une case à cocher nomme le système, la version et
l’architecture. La sélection Debian et Proxmox VE est envoyée ensemble. Le
serveur valide les choix et ajoute les préparations à la même transaction.

Les séries Proxmox VE antérieures à 9.2-1 restent visibles lorsqu’elles
figurent dans l’index officiel. L’assistant de ces versions ne sait pas
préparer d’ISO en mode PXE. Les cellules correspondantes expliquent cette
limite et n’offrent pas de sélection.

Le tableau RHEL 9 indique la taille publiée pour chaque DVD. La sélection
ouvre le formulaire qui demande un jeton Red Hat commun ou la source du DVD
à importer. Les DVD hors catalogue gardent un accès à l’import générique,
car ils n’ont ni ligne ni empreinte dans la liste des versions proposées.
La console signale les sélections mêlant RHEL et un autre système pour que
la demande de jeton ou de fichier porte uniquement sur les DVD concernés.

Windows Server 2025 et 2022 en évaluation utilisent le même tableau. Le
catalogue Microsoft intégré fournit des ISO x64. La colonne ARM indique
« Non proposée ». Une langue commune est choisie après les versions. Ce
parcours demande une sélection dédiée pour appliquer cette langue aux seules
ISO d’évaluation. Une version prête dans une langue reste sélectionnable
pour préparer les autres langues. Le tableau associe les ISO préparées à
leur version et à leur langue via les tâches issues du catalogue. Les autres
ISO sont accessibles depuis la bibliothèque.

Windows 10 et 11 utilisent l’import par fichier ou lien direct Microsoft.
Les liens du site grand public sont générés après le choix de la langue et
expirent après 24 heures. Ce parcours n’a pas de liste stable d’ISO que le
catalogue puisse proposer dans le tableau.

## Plan de migration après validation

| Lot | Effort et risque | Livrable et garde-fou de sortie |
| --- | --- | --- |
| **0. Références automatisées — livré** | 1 à 2 j · faible | La [matrice versionnée](../tools/ui-audit/README.md) couvre les quatre parcours automatisés, les deux fenêtres et les deux thèmes, dans un environnement figé. La CI publie la comparaison par route et les références en artefact associé au SHA. |
| **1. Composants et pilote inventaire — livré** | 2 à 3 j · faible | L’Inventaire utilise les composants Rust d’en-tête, de badge, de tableau, d’état vide et de date. Le tableau est défilable au clavier à 390 px et les identifiants restent sur une ligne. Le HTML donne l’instant UTC et le navigateur indique l’heure locale avec son décalage. Le contrôle navigateur couvre aussi le changement de jour selon le fuseau, le repli UTC sans JavaScript, la recherche, le tri, la pagination et la sélection groupée. |
| **2. Fiche et inventaire matériel** | 2 à 3 j · moyen | Migrer les sections, listes clé-valeur, tableau et barre d’actions. Réutiliser le composant de date dans le suivi et les événements, y compris après actualisation d’un fragment. Vérifier que le journal détaillé des menus GRUB demeure en UTC. Rejouer l’inventaire fonctionnel de la fiche, dont les commandes en attente et les états avec module Ansible actif ou inactif. Couvrir un appareil sans nom, un inventaire vide, un relevé complet et des identifiants longs. Tester les liens directs, le maintien du focus et la conservation des formulaires lors du rafraîchissement. Vérifier les opérations accessibles à un compte restreint. |
| **3. Programmer, suivre et effacer** | 3 à 5 j · élevé | Brancher le même libellé disque dans installation, diagnostic et effacement. Rapprocher les résumés de progression à partir des signaux disponibles. Tester attente, refus et valeurs conservées, progression, échec, annulation et confirmation de la cible. Rejouer les tests HTTP existants et les parcours navigateur sur SQLite jetable. Inclure un test vérifiant l’identité soumise, l’impossibilité de déclencher une action dès l’ouverture du formulaire et la présence du consentement explicite. |
| **4. Généraliser puis simplifier** | 4 à 7 j · moyen | Migrer par familles les paramètres, images, modèles, activité et tâches, compte et accès, connexion et assistant. Ajouter leur comparaison visuelle avant de retirer les sélecteurs locaux devenus inutilisés. Vérifier les états sans données, les restrictions de droits et les formulaires optionnels. Limiter les nouvelles longueurs et tailles du périmètre migré aux tokens du catalogue, avec exceptions documentées pour les contraintes comme le zoom du journal. |

Les dates de la fiche, du suivi, de l’activité, des tâches, des images et des accès ont des rendus distincts. Les lots suivants les raccorderont au composant au fil des migrations, avec le mode UTC prévu pour les journaux techniques.

### Écarts acceptés du pilote Inventaire

- `12-inventaire-vide` montre le nouvel en-tête et une explication de l’absence d’appareils avec le prochain geste. Une recherche sans résultat dispose d’un retour à l’inventaire complet.
- `21-inventaire` utilise le même en-tête et un tableau sémantique. À 390 px, les colonnes défilent dans la zone du tableau. La MAC sert de lien d’identité quand le nom manque. Le cycle de vie et la dernière opération occupent des lignes distinctes. La dernière observation affiche l’heure du navigateur et son décalage UTC.
- `81-notifications`, `82-recherche-rapide`, `83-navigation-mobile` et `95-menu-compte` montrent le nouvel Inventaire derrière les panneaux ouverts.

Pour chaque lot, vérifier les tests Rust et HTTP, comparer les captures sur la même plateforme et examiner les écarts acceptés dans la revue. Les tests navigateur vérifient également le contenu et l’interaction, notamment noms accessibles, ordre du focus, débordement de page, conservation des saisies et ciblage de l’opération. [Comparaison visuelle Playwright](https://playwright.dev/docs/test-snapshots), [tests d’intégration de la console](../tests/integration/test_server_initial_setup.py).
