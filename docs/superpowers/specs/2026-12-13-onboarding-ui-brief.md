# Refonte de l’assistant de première configuration — brief pour agents

Date : 13 décembre 2026. Base : `origin/main` au commit `dcc3416`.

## Périmètre

L’assistant livré est celui de la console **Rust** (`--serve-guided`), depuis la bêta 13. L’ancien assistant PHP (`app/src/Views/init/`) n’est plus servi : ne pas le modifier.

| Rôle | Fichier |
| --- | --- |
| Gabarit, stepper, accueil, code, réinitialisation, page d’erreur | `server/src/web/ui.rs` (`wizard_document`, `wizard_welcome`, `wizard_with_setup_code`, `wizard_error`) |
| Routage des étapes avant connexion, compte | `server/src/web/setup.rs` |
| Réseau, validation, application | `server/src/web/onboarding.rs` (`network_form`, `done_page`) |
| Options (stockage des ISO, Ansible, Git) | `server/src/web/onboarding/options.rs` |
| Styles | `server/src/web/ui/style.css`, section `.wizard` (≈ l. 1946-2115) et `:is(.console, .wizard)` |
| Page de connexion | `server/src/web/ui.rs`, classes `.auth-layout` |

Parcours actuel : Accueil → Code → Compte → **connexion obligatoire** → Réseau → Options → Validation → Inventaire vide.

## Constat

Captures faites le 13/12 sur une instance locale jetable (1440 px, 390 px, thème sombre). La détection d’interfaces ne fonctionne pas sous macOS : la liste « Réseaux desservis » n’a pas pu être vue et doit être contrôlée sur un banc Linux.

### Ce qui fonctionne

- Le texte est précis et honnête : les modes réseau expliquent ce que fait le DHCP existant, et la validation résume ce qui sera appliqué.
- L’étape Code est bien pensée : commande à copier avec retour animé, préremplissage depuis le lien d’installation, aide « Où trouver le code ? ».
- Les jetons de couleur, d’espacement et de police (Mona Sans) sont ceux de la console. La base visuelle est saine ; c’est la composition qui fait « gabarit ».

### Problèmes, par priorité

**P1 — Une erreur remplace le formulaire et efface la saisie.** `wizard_error` affiche une page « Vérifiez la configuration » avec un seul bouton « Revenir au formulaire ». Pour le compte, il faut ressaisir les deux mots de passe. Pour le réseau, le message est générique (« Vérifiez que l’adresse IPv4 est attribuée… ») et ne pointe pas le champ en cause.
→ Réafficher le formulaire avec les valeurs saisies (sauf mots de passe si la politique l’exige), le message au-dessus et `aria-invalid` + texte d’erreur sous le champ concerné. Garder le titre de l’étape.

**P1 — L’assistant change de monde visuel en plein parcours.** Après « Créer le compte », l’utilisateur atterrit sur la page de connexion plein écran (photo de baies de serveurs, slogan « Inventaire et déploiement réseau »), sans stepper, puis revient dans l’assistant. C’est une étape de plus, et la photo d’illustration générique est l’élément le plus « gabarit » du parcours.
→ Décidé : ouvrir la session dès la création du compte (voir Décisions).

**P1 — Le gabarit ressemble à un modèle générique, pas à la console.** Barre blanche avec le logo seul, carte unique centrée sur fond gris, titre d’affichage (`clamp(1.65rem, 3vw, 2.15rem)`, graisse 720, interlettrage serré) au-dessus de formulaires de trois champs et même des pages d’erreur. La console, elle, utilise des surfaces arrondies en retrait et une colonne de navigation. L’utilisateur ne reconnaît pas l’outil qu’il retrouvera ensuite.
→ Construire l’assistant avec les mêmes surfaces que la console : colonne gauche (même panneau que la navigation de la console) avec la marque, la liste verticale des étapes et ce qu’il faut avoir sous la main ; zone principale avec le formulaire à largeur de lecture (≈ 40 rem) et une barre d’actions en bas. Titre de l’étape précédé de « Étape 3 sur 5 », à la taille des titres de la Vue d’ensemble (`1.875rem`) ; les pages d’erreur gardent le titre de l’étape.

**P1 — Le stepper n’indique pas la progression.** Les étapes passées et futures ont le même gris ; seule l’étape courante est soulignée. Pas de numéros, pas de coche, pas de lien de retour. À 390 px, les cinq libellés en ~12 px se serrent. Les libellés ne correspondent pas aux titres (« Options » / « Stockage et intégrations », « Code » / « Code de configuration »).
→ États distincts fait / en cours / à venir (coche, couleur, `aria-current`), étapes faites cliquables quand le serveur le permet, libellés alignés sur les titres. Sur mobile : « Étape 3 sur 5 · Réseau » et une barre de progression.

**P1 — L’arrivée ne dit pas quoi faire ensuite.** « Appliquer la configuration » mène à l’inventaire vide, sans confirmation. Aucune image n’est disponible (l’étape Systèmes a disparu de l’assistant) et, en « Console seule », le démarrage réseau est désactivé. La phrase « Ajoutez vos systèmes depuis Images PXE… » est placée sous les boutons de la validation, là où personne ne la lit.
→ Après application, ouvrir la Vue d’ensemble avec un bloc « Premiers pas » tant que la configuration n’est pas opérationnelle : télécharger une première image, activer le démarrage réseau (si console seule), démarrer un premier appareil. Chaque ligne passe à « fait » d’après l’état réel. Un message de succès confirme ce qui a été appliqué.

**P2 — Étape Réseau : boîtes imbriquées et colonne vide.** Panneau → `fieldset` à bordure et légende → `details` encadré → champs : trois niveaux de cadres. En mode « Console seule », la colonne droite disparaît et laisse la moitié du panneau large vide. Les exemples (`enp1s0`, `192.168.10.2`) sont en `placeholder` gris, faciles à prendre pour des valeurs préremplies. En thème sombre, les boutons radio non cochés sont des disques gris pleins.
→ Les trois modes deviennent des cartes sélectionnables (titre, une phrase, détail repliable). Un petit schéma propre à TWT Deploy montre qui attribue les adresses et qui répond au démarrage (box/routeur, serveur TWT Deploy, appareils) pour le mode choisi : c’est l’endroit où une illustration aide vraiment. Retirer les bordures de `fieldset`. Exemples sous le champ (« Ex. : enp1s0 »), pas en placeholder. Une seule colonne, les paramètres apparaissant sous le mode choisi.

**P2 — Étape Options : informations système brutes, impasses.** Les chemins par défaut complets s’affichent en code, ce qui produit un mur de texte à 390 px. « Préparez l’environnement Ansible de ce déploiement… » ne propose ni lien ni action. Cocher « Synchroniser les modèles avec Git » désactive « Suivant » sans dire pourquoi. « Vérifier le dépôt » a l’apparence d’un bouton désactivé.
→ Replier les chemins derrière « Voir les emplacements utilisés ». Remplacer l’impasse Ansible par un lien vers la procédure ou masquer l’option. Indiquer sous le bouton désactivé ce qui manque (« Vérifiez le dépôt pour continuer »). Donner au bouton de vérification le style secondaire standard.

**P2 — Accueil vide et inexact.** Une phrase et « Commencer ». Elle annonce « Créez votre compte », alors que la première étape demande un code obtenu dans un terminal du serveur.
→ Fusionner l’accueil avec l’étape Code, ou en faire une page utile : cinq étapes, durée indicative, prérequis (accès terminal au serveur, connaissance du réseau local, DHCP existant ou non).

**P2 — Hiérarchie des boutons.** À l’étape Code, « Copier » (bleu plein) concurrence « Valider le code ». Les étapes Code, Compte et Réseau n’ont pas de « Retour » ; la validation ne permet de revenir qu’aux options, pas au réseau.
→ Un seul bouton principal par écran. « Copier » en style secondaire. « Retour » dans la barre d’actions dès que l’étape précédente est rejouable ; dans le résumé, un lien « Modifier » par section.

**P3** — Le code de configuration (48 caractères hexadécimaux) est saisi en `type="password"` : ajouter un bouton « Afficher ». « Au moins 8 caractères » n’apparaît que sous le deuxième champ du compte ; aucune vérification avant l’envoi. Les étiquettes du résumé de validation sont en gras et serrées contre leurs valeurs.

## Score heuristique (Nielsen, 0-4)

| # | Heuristique | Note | Point clé |
| --- | --- | --- | --- |
| 1 | Visibilité de l’état | 2 | Stepper sans état « fait », aucune confirmation après application |
| 2 | Langage de l’utilisateur | 2 | Proxy DHCP, sous-réseau d’annonce, CIDR : expliqués, mais sans schéma |
| 3 | Contrôle et liberté | 2 | Pas de retour sur 3 étapes, erreur qui efface la saisie |
| 4 | Cohérence | 2 | Page de connexion d’un autre monde, libellés stepper ≠ titres, deux boutons principaux |
| 5 | Prévention des erreurs | 2 | Exemples en placeholder, pas de validation avant l’envoi, blocage silencieux |
| 6 | Reconnaissance | 3 | Résumé de validation clair, chemins par défaut visibles |
| 7 | Efficacité | 2 | Code prérempli par lien et commande copiable ; reconnexion imposée |
| 8 | Esthétique et sobriété | 2 | Boîtes imbriquées, demi-panneau vide, chemins bruts |
| 9 | Récupération après erreur | 1 | Page d’erreur générique qui remplace le formulaire |
| 10 | Aide | 3 | « Où trouver le code », guide du dépôt privé |
| | **Total** | **21/40** | Acceptable, en bas de la fourchette |

## Contraintes pour les agents

- **HTML produit en Rust** (`format!`, `push_str`) : échapper toute valeur avec `escape`. Pas de moteur de gabarits, pas de framework JS. Le JavaScript de page passe par `PageScript` (`NETWORK_SCRIPT`, `OPTIONS_SCRIPT`, `CONFIRMATION_SCRIPT`, `SETUP_SCRIPT`).
- **Le parcours doit fonctionner sans JavaScript** (formulaires `POST`, redirections 303), comme aujourd’hui.
- **Sécurité inchangée** : code de configuration et jeton de 15 minutes, contrôle d’origine, `409` sur double création de compte, garde-fous réseau. Toute modification de la session après création du compte passe par une revue `security-auditor`.
- **Ancrages testés** : avant de renommer une classe, un `id` ou un texte, chercher dans `tests/integration/` (`test_server_initial_setup.py`, `test_server_windows_editions.py`, `test_wizard_database_support.py`). Exemples : `name="code"`, `data-reset-progress`, `id="wizard-git-private"`, `class="wizard-main"`, « Réinitialisation interrompue ». Mettre à jour le test dans le même commit si l’ancrage doit changer.
- **Jetons existants seulement** : `--space-*`, `--radius`, couleurs de `:root` et du thème sombre. Vérifier chaque écran en clair et en sombre, à 390 px et 1440 px.
- **Accessibilité** : un seul `h1` par page, `aria-current="step"`, erreurs reliées par `aria-describedby`, focus visible, cibles de 44 px, `prefers-reduced-motion` respecté.
- **Terminologie** : « Inventaire », « appareils », « Images PXE », comme dans la console.
- **Vérification** : `cargo test` et `cargo clippy` dans `server/`, puis le banc `tests/integration/test_server_initial_setup.py` (Linux, root, `PXE_DISPOSABLE_SETUP_TEST=1`, à lancer sur un poste Linux de test). Joindre des captures avant/après à chaque PR.

## Découpage proposé

Les lots 1 et 2 touchent tous deux `ui.rs` et `style.css` : ils sont séquentiels. Le lot 4 est indépendant.

0. **Contexte de conception** — Générer `DESIGN.md` à partir des jetons et composants de la console (`/impeccable document`) et `PRODUCT.md` (`/impeccable init`). Sans eux, chaque agent réinvente une direction.
1. **Gabarit et stepper** (`ui.rs` : `wizard_document`, `wizard_error`, `wizard_welcome` ; `style.css` section `.wizard`) — colonne d’étapes alignée sur la console, états fait / en cours / à venir, barre d’actions, titres à la taille de la Vue d’ensemble, accueil utile ou fusionné. `/impeccable layout`, puis `/impeccable typeset`.
2. **Contenu des étapes** (`setup.rs`, `onboarding.rs`, `onboarding/options.rs`) — erreurs en ligne qui gardent la saisie, cartes de mode réseau et schéma, options allégées, « Retour » et liens « Modifier ». `/impeccable clarify`, `/impeccable harden`.
3. **Continuité après le compte** (`setup.rs`, sessions) — ouvrir la session à la création du compte et rediriger vers `/init/network`. Adapter `test_server_initial_setup.py`, qui attend aujourd’hui un `401` sur `/admin/inventaire` juste après la création. Revue sécurité obligatoire.
4. **Premiers pas** (`overview.rs`, `onboarding.rs` redirection finale) — bloc d’activation sur la Vue d’ensemble, piloté par l’état réel (images, PXE actif, premier appareil vu). `/impeccable onboard`.
5. **Finition** — `/impeccable polish` sur l’ensemble, puis `/impeccable critique` pour comparer au score de 21/40.

## Décisions de William (13 décembre 2026)

- **Session ouverte à la création du compte.** L’assistant enchaîne directement sur Réseau, sans passer par la page de connexion. Lot 3 avec revue `security-auditor` : renouvellement de l’identifiant de session, invalidation du jeton de configuration, comportement inchangé en `409` et en mode authentik.
- **Pas d’étape Systèmes dans l’assistant.** La première image se choisit dans les « Premiers pas » de la Vue d’ensemble (lot 4).
- **Direction visuelle : le cadre de la console.** Mêmes surfaces que la console, étapes dans une colonne de gauche, formulaire à droite, schéma réseau pour les modes DHCP. Pas de visuel décoratif ni de photo d’illustration dans l’assistant.

## Question ouverte

- Garder la photo de la page de connexion, ou l’aligner sur l’identité de la console ? Hors périmètre tant que la décision n’est pas prise.
