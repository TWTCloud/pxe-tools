# Audit de l'interface de la console TWT Deploy — 17 décembre 2026

Captures : non versionnées (224 PNG, données fictives uniquement). La méthode du §1 permet de les régénérer ; les noms de fichiers cités en « Preuve » sont ceux de cette série.
Nommage : `NN-écran-largeur-thème.png` (`1440` ou `390`, `clair` ou `sombre`).

Le [complément sur la cohérence de la console](audit-ui-coherence-2026-12.md) vérifie de nouveau la fiche et les parcours sur `main` au 19 décembre et donne accès à la maquette.

## 0. Suivi des constats

État initial au 17/12/2026, complété lors de la vérification des corrections de faible effort.

| Constat | Statut |
| --- | --- |
| UI-03, UI-05 | Traités par la PR #299 (brouillon au 17/12/2026) |
| UI-04 | Confirmations dans la PR #299 et bandeau après la commande dans la PR #327. Arrêt, redémarrage et récupération vérifiés pour la PR #350 |
| UI-01 | Issue #304 |
| UI-02 | Issue #302 |
| UI-06 | Issue #303 |
| UI-07 | Issue #305 |
| UI-08 | Issue #301 |
| UI-09 | Issue #309 |
| UI-10 | Issue #307 |
| UI-11 | Issue #310 |
| UI-13 | Issue #311 |
| UI-15 | Issue #308 |
| UI-17 | Issue #312 |
| UI-19 | Issue #306 |
| UI-12 | Adresses IP et MAC sur une ligne (PR #350) |
| UI-14 | Minimum du mot de passe annoncé sous le champ (PR #350) |
| UI-16 | Aide sous le mode d’effacement (PR #350) |
| UI-18 | Réponses introuvable, serveur occupé et méthode non autorisée traduites (PR #350) |
| UI-20 | Partiel : étapes « Terminée », « En cours » et « À venir » distinguées à l’écran ; quatre points restent ouverts (voir §3) |
| UI-21 à UI-23 | Pas encore planifiés (voir §6 et §7) |
| UI-24 | Confirmation de l’effacement de l’inventaire par `REINITIALISER` (PR #350) |
| UI-25 | La recherche rapide indique comment chercher dans l’inventaire (PR #350) |
| UI-26 | Identifiant conservé après un échec de connexion (PR #350) |
| UI-27 | Apostrophes typographiques dans les étapes du suivi (PR #350) |
| UI-28 | Bouton ⋯ centré, liens d’en-tête d’au moins 24 px et compteur agrandi (PR #350) |
| UI-29 | Cases à cocher et boutons radio non sélectionnés lisibles en thème sombre (PR #350) |
| UI-30 | Message d’attente explicite et barre visible pendant l’actualisation (PR #350) |
| UI-31 | Pas encore planifié (voir §3) |

## 1. Périmètre et méthode

**Commit audité** : `TWTCloud/pxe-tools`, branche `main`, `01baa3523581f05f3df4116e5b93798783f345f0` (fusion de la PR #294, 16/12/2026). Aucune modification du dépôt, aucune PR, aucun push.

**Quelle interface est la console actuelle.**

| Base de code | Statut | Preuve |
| --- | --- | --- |
| `server/src/web` (+ `server/src/web/ui/` : `style.css`, `navigation.js`, etc.) | **Console actuelle**, servie par `pxe-tools-server --serve-guided` | `docker/pxe-tools/Dockerfile:249-261` (cible `guided` = `default`), `docs/audit-parite-rust.md` (bascule en bêta 13), `docs/superpowers/specs/2026-12-13-onboarding-ui-brief.md` |
| `app/` (PHP, 80 vues dans `app/src/Views`, `app/public/*.js`) | **Héritée, non servie**. Reste dans le dépôt | `server/packaging/stage-runtime.py:17` exclut `*.php`, `public`, `src`. Seuls restent utilisés : `app/public/favicon.svg`, la police, les logos de distributions (inclus par `server/src/web/ui.rs:935-975`), `app/db/schema.sqlite.sql`, `app/worker.py` |
| `docker/worker/templates` | Pas une interface : gabarits Jinja de fichiers de démarrage (GRUB, preseed, scripts) | contenu du dossier |
| `server/assets/pxe` | Pas une interface : scripts et menus GRUB côté machine cible | contenu du dossier |

**Ce qui a été exécuté.** Binaire compilé en release (`cargo build --locked`, cache partagé), lancé sur `127.0.0.1:18080` et `127.0.0.1:18443` uniquement (vérifié par `lsof`), SQLite jetable, certificat autosigné, aucun worker, aucun dnsmasq, Docker non démarré. Navigateur : Playwright (Chromium), contexte isolé.

- Assistant de première configuration parcouru en entier (accueil, code erroné puis valide, compte, réseau avec erreur, options, vérification, application).
- Console : 48 écrans capturés en 1440×900 et 390×844, thème clair partout, thème sombre sur 17 écrans clés. États vides (base neuve) puis états peuplés avec 9 appareils, 6 opérations, 3 images, 3 modèles fictifs insérés en base.
- Parcours réellement joués : création d'un modèle (erreur puis succès), installation Debian guidée (erreur de nom d'hôte, PXE désactivé, puis succès), arrêt d'un appareil, dialogues de la zone de danger, notifications, recherche rapide, menu du compte, tiroir mobile, connexion échouée.
- Contrôles automatiques sur chaque écran : contraste calculé de chaque nœud de texte, cibles < 24 px, champs sans libellé, boutons sans nom, débordement horizontal, `h1`, niveaux de titres, identifiants dupliqués. Ordre de tabulation relevé sur l'inventaire. Zoom 200 % simulé par une fenêtre de 720×450.

**Ce qui a seulement été lu** : `ui.rs`, `style.css` (jetons, media queries, focus), `navigation.js`, `console-request.js`, `devices.rs`, `device_operations.rs`, `activity.rs`, `install.rs`, `admin.rs`, `device_settings.rs`, `tests/integration/test_server_initial_setup.py`.

**Limites.**

- macOS : la détection d'interfaces ne fonctionne pas. La liste « Réseau des appareils à démarrer », les modes Proxy DHCP et serveur DHCP avec leurs champs n'ont pas été rendus.
- Aucun worker : aucune opération n'a progressé. Les états « en cours » viennent de lignes insérées en base. Le temps réel (rafraîchissement des fragments `data-live-fragment`) n'a pas été observé en mouvement.
- Non rendus : Windows/WinPE, Proxmox, RHEL, téléversement de média, ACME, mises à jour APT (rubrique masquée hors paquet), comptes à droits limités, mode authentik, module Ansible actif, opérations groupées, configurateur Debian avancé avec plan RAID/LVM.
- Les captures pleine page sont faites avec `prefers-reduced-motion: reduce` : sans cela, la capture pleine page relance le fondu des libellés de la barre latérale (artefact de capture, pas un défaut vu par l'utilisateur : opacité calculée à 1 hors capture). Les captures `13-` à `19-` (états vides) ont été prises avant ce réglage : les libellés de la barre latérale y paraissent estompés, à tort.
- Pas de lecteur d'écran réel. Le contraste des placeholders et des images de fond n'est pas mesuré.
- Le dépôt ne contient aucun test de bout en bout dans un navigateur (ni Playwright, ni Selenium). `test_server_initial_setup.py` (3 365 lignes) vérifie par HTTP les codes de retour, les redirections, l'échappement HTML, la présence d'ancrages (`name="code"`, `data-reset-progress`) et les refus d'origine. Il ne vérifie ni le rendu, ni le focus, ni le contraste, ni le comportement JavaScript, ni la lisibilité des erreurs.

## 2. Synthèse

Le socle visuel et l'accessibilité technique sont nettement au-dessus de la moyenne : zéro défaut de contraste détecté sur 48 écrans, focus visible partout, tiroir mobile et dialogues corrects, aucun débordement à 390 px ni à 200 %. Les problèmes sont ailleurs : **dans les parcours à risque**. L'interface ne montre pas assez ce qui va être détruit, ne permet pas d'annuler clairement, et répond aux erreurs par une page de texte brut qui fait perdre le formulaire. 31 constats : 0 bloquant, 8 majeurs, 18 mineurs, 5 cosmétiques.

| Axe | Note /5 | Point clé |
| --- | --- | --- |
| Architecture de l'information, navigation | 3 | Activité et Tâches se recouvrent, sous-menu Paramètres coupé à 900 px |
| Parcours clés | 2,5 | Installation : prérequis non signalés, suivi pauvre, annulation cachée |
| Actions destructrices | 2 | Disque choisi sans taille, arrêt en un clic, confirmation qui parle de « repartitionnement » |
| Vocabulaire | 3 | Ton précis et honnête, mais états nommés différemment selon l'écran, `install_only` affiché |
| Retour d'état | 2,5 | Erreurs en texte brut, aucune confirmation après une commande, worker absent non signalé |
| Formulaires | 2,5 | Réglages Debian : 53 champs, 16 « Par défaut » opaques |
| Accessibilité WCAG 2.2 AA | 4,5 | Contraste, clavier, focus, libellés : propre. Quelques cibles de 22 px |
| Responsive | 4,5 | Tiroir, tableaux en cartes, zoom 200 % : propre. IP et MAC coupées |
| Densité, hiérarchie | 3 | Fiche appareil de 3 600 px, badges d'état monochromes |
| Cohérence des composants et du thème | 3,5 | Badges colorés dans Activité, pas dans l'Inventaire ; fuseaux mélangés |
| Performance perçue | 4 | Pages servies entières, légères. Non mesuré sous charge |
| Confiance, sécurité perçue | 4 | Secrets jamais réaffichés, CSP stricte, zone de danger soignée |

## 3. Constats

Sévérité : Bloquant / Majeur / Mineur / Cosmétique. Effort : S (< 1 h), M (demi-journée à 1 jour), L (plusieurs jours).

### Majeurs

**UI-01 — Les erreurs de formulaire arrivent en page de texte brut, sans console ni formulaire.**
- Écran : `POST /admin/inventaire/{id}/install`, et la plupart des formulaires de la console.
- Élément : `server/src/web.rs:1717` (`plain`), appelé environ 190 fois dans `server/src/web/`, dont une quarantaine de réponses 400/409/422 de validation. Exemples : `devices.rs:623`, `devices.rs:654`.
- Problème : un nom d'hôte `Srv_Demo 01` renvoie une page blanche avec « Nom ou confirmation invalide ». Pas de navigation, pas de lien retour, pas de champ en cause. Le message ne dit pas que seules les minuscules, chiffres et tirets sont admis (`devices.rs:788`). L'assistant de configuration, lui, réaffiche le formulaire avec l'erreur : le bon modèle existe déjà.
- Impact : l'administrateur qui programme une installation doit faire « Précédent », deviner la cause, et croit à une panne de l'outil. Sur un formulaire long (réglages Debian), toute la saisie dépend du cache du navigateur.
- Preuve : `75-installation-guidee-erreur-nom-hote-1440-clair.png`, `76-erreur-texte-brut-pxe-indisponible-1440-clair.png`.
- Effort : L (M pour les 5 formulaires les plus utilisés).
- Correctif : réafficher le formulaire dans le gabarit de la console avec le message en tête, `aria-invalid` et le texte sous le champ, comme `setup.rs` le fait. Commencer par installation guidée, création de modèle, effacement, diagnostic, réseau.

**UI-02 — Une installation programmée ne peut pas être annulée depuis la fiche, et l'annulation s'appelle « Clôturer le suivi ».**
- Écran : `/admin/inventaire/{id}` après programmation, `/tasks/{id}`.
- Élément : `server/src/web/activity.rs:691`, `server/src/install.rs:362-406`.
- Problème : la fiche affiche « Prochaine instruction : Installation au prochain démarrage PXE » mais le bouton principal reste « Programmer une installation ». Aucun bouton d'annulation, aucun lien vers le suivi. L'annulation existe (elle passe l'action à `cancelled`) mais elle est repliée sous « Clôturer le suivi », avec le texte « Vérifiez que l'opération est terminée sur l'appareil avant de clôturer son suivi », qui dit l'inverse de ce que cherche quelqu'un qui veut annuler.
- Impact : après une erreur de cible ou de disque, l'administrateur ne trouve pas comment empêcher l'effacement au prochain démarrage PXE. C'est le moment où une donnée peut être perdue.
- Preuve : `78-fiche-installation-programmee-1440-clair.png`, `77-apres-programmation-installation-1440-clair.png`.
- Effort : M.
- Correctif : dans le panneau Suivi de la fiche, quand une action est en attente, afficher « Annuler l'installation programmée » et « Voir le suivi ». Sur `/tasks/{id}`, distinguer « Annuler » (action en attente) de « Clôturer le suivi » (action en cours), avec deux textes différents.

**UI-03 — Le disque à effacer se choisit sur son chemin et son numéro de série, sans taille ni modèle.**
- Écran : `/admin/inventaire/{id}/install`, `/wipe-disks`, `/disktest`.
- Élément : `server/src/web/devices.rs:436` (`<select id="install-disk">`), listes de `devices/wipe.rs` et `devices/diagnostics.rs`.
- Problème : les options sont `/dev/nvme0n1 · DEMO-01-0` et `/dev/sda · DEMO-01-1`. La fiche connaît pourtant la taille (476,9 Gio et 3,6 Tio) et l'affiche dans Stockage.
- Impact : sur une machine à deux disques, l'administrateur distingue le disque système du disque de données par la taille. Sans elle, il doit ouvrir la fiche dans un autre onglet ou parier sur le nom du périphérique.
- Preuve : `74-installation-guidee-remplie-1440-clair.png`, `33-effacer-disques-1440-clair.png`.
- Effort : S.
- Correctif : libellé `/dev/nvme0n1 · 476,9 Gio · modèle · série`. Même format sur les trois écrans.

**UI-04 — Redémarrer, Arrêter et Mode récupération partent en un clic, sans confirmation ni retour visible.**
- Écran : `/admin/inventaire/{id}`, panneau « Opérations PXE ».
- Élément : `server/src/web/devices.rs` (formulaires `reboot`, `shutdown`, `rescue`, `rediscover`), `server/src/web/device_operations.rs:146`.
- Problème : cliquer « Arrêter » sur un appareil « Provisionné » met la commande en file (`machine:shutdown:7` vérifié en base) puis recharge la page en haut. Aucun message. La seule trace est « Arrêt demandé par l'administrateur » dans « Derniers événements », 3 000 px plus bas. « Prochaine instruction » reste à « Aucune instruction programmée ».
- Impact : un clic de trop éteint un serveur installé. L'absence de retour pousse à recliquer.
- Preuve : `70-arret-sans-confirmation-1440-clair.png`.
- Effort : S à M.
- Correctif : `<dialog>` de confirmation nommant l'appareil (le composant existe pour la zone de danger), puis bandeau « Arrêt demandé » en haut de la fiche, sur le modèle de « Configuration enregistrée » de la Vue d'ensemble.

**UI-05 — Dans l'inventaire, tous les états ont la même couleur.**
- Écran : `/admin/inventaire`.
- Élément : `.device-state`, `server/src/web/ui/style.css:689` (un seul style, fond `--blue-pale`).
- Problème : « Échec », « Installé », « Inconnu », « Effacement en cours » sont des pastilles bleues identiques. L'Activité, les Tâches et les Images utilisent `status-badge--error/success/active` (`style.css:1472-1475`).
- Impact : sur 50 appareils, l'administrateur ne repère pas les échecs d'un coup d'œil, alors que c'est la première raison d'ouvrir l'inventaire.
- Preuve : `21-inventaire-1440-clair.png` contre `35-activite-1440-clair.png`.
- Effort : S.
- Correctif : rendre l'état avec `status_badge` (`ui.rs:334`) en associant `failed` → erreur, `installed`/`provisioned` → succès, états « en cours » → actif.

**UI-06 — Le formulaire d'installation s'ouvre même quand l'installation est impossible.**
- Écran : `/admin/inventaire/{id}/install`.
- Élément : `server/src/web/devices.rs:427-490`, erreur `devices.rs:654`.
- Problème : en mode « Tester la console » (PXE désactivé), le formulaire est complet et le bouton actif. L'envoi répond en texte brut : « Appareil ou PXE indisponible, ou le disque sélectionné n'est pas couvert par le diagnostic actif ». Trois causes dans une phrase, aucune action proposée. Sans image prête, les trois listes sont vides et le bouton reste actif.
- Impact : premier essai après l'assistant (qui propose justement « Tester la console ») : l'utilisateur remplit tout, puis tombe sur une impasse sans savoir laquelle des trois causes s'applique.
- Preuve : `29-installation-guidee-1440-clair.png`, `76-erreur-texte-brut-pxe-indisponible-1440-clair.png`.
- Effort : M.
- Correctif : vérifier les prérequis à l'affichage. Bandeau en tête avec la cause exacte et son lien (« Le démarrage réseau est désactivé → Réseau PXE », « Aucune image Debian amd64 → Images PXE »), bouton désactivé tant qu'un prérequis manque. Un message par cause côté serveur.

**UI-07 — Le suivi d'une installation ne montre ni l'étape en cours, ni quoi faire, ni pourquoi ça a échoué.**
- Écran : `/tasks/{id}`.
- Élément : `server/src/web/activity.rs` (fonction `operation`, l. 714 et liste des étapes vers l. 650-670).
- Problème : neuf étapes en liste numérotée de texte uniforme. L'étape reçue porte seulement « · Reçue ». Pas de coche, pas d'étape courante mise en avant, pas de durée. En tête : `srv-demo-01 · install_only · En attente` (identifiant technique). En attente, rien ne dit « démarrez l'appareil sur le réseau ». En échec, aucune étape n'est marquée, et aucune action de reprise n'est proposée. Pas de lien vers la fiche de l'appareil.
- Impact : pendant les 10 à 30 minutes d'une installation, l'administrateur ne sait pas si elle avance. Après un échec, il doit télécharger le journal pour comprendre.
- Preuve : `77-apres-programmation-installation-1440-clair.png`, `36-suivi-tache-en-cours-1440-clair.png`, `37-suivi-tache-echec-1440-clair.png`.
- Effort : M.
- Correctif : états fait / en cours / à venir / en échec avec icône et `aria-current="step"` (le style du stepper de l'assistant est réutilisable), heure de chaque étape, phrase d'action en tête selon l'état, « Installation » à la place de `install_only`, lien vers la fiche, bouton « Reprogrammer » après échec.

**UI-08 — La confirmation d'installation n'annonce pas la perte de données.**
- Écran : `/admin/inventaire/{id}/install` (et variantes `advanced.rs:286`, `linux.rs:178`).
- Élément : `server/src/web/devices.rs:480`.
- Problème : la case dit « Confirmer le repartitionnement du disque sélectionné au prochain démarrage PXE ». Le mot « effacé » n'apparaît pas. Pas de récapitulatif appareil + disque avant l'envoi. Le bouton « Programmer l'installation » est bleu standard, alors que l'effacement de disques utilise `button--danger` et une saisie « EFFACER ». Le libellé « Disque vérifié » n'explique pas ce qui a été vérifié. Aucun lien « Annuler » ou « Retour à la fiche » sur cet écran.
- Impact : un administrateur pressé coche sans mesurer que les données du disque seront détruites.
- Preuve : `73-installation-guidee-prete-1440-clair.png`.
- Effort : S.
- Correctif : « Toutes les données de /dev/nvme0n1 (476,9 Gio) sur srv-demo-01 seront effacées au prochain démarrage PXE ». Bouton en style danger. Libellé « Disque cible » avec une aide « identifié par son numéro de série ». Lien « Annuler ».

### Mineurs

**UI-09 — Le sous-menu Paramètres est coupé à 1440×900.**
- Élément : `.sidebar .rail` (défilement interne). Mesuré : contenu 788 px pour 695 px visibles ; « Comptes et droits » et « Mon compte » hors champ.
- Impact : sur un portable 13 pouces, l'administrateur ne trouve pas la gestion des comptes. macOS masque la barre de défilement.
- Preuve : `79-parametres-sous-menu-coupe-1440x900-clair.png`. Effort : S.
- Correctif : fondu en bas de la zone quand elle défile, ou réduire l'espacement du sous-menu, ou retirer « Mon compte » (déjà dans le menu du compte).

**UI-10 — Le même état porte deux noms.**
- Élément : `server/src/web/admin.rs:30-43` contre `server/src/web/device_settings.rs:9-22` : « Détecté » / « Inventorié », « Diagnostic en cours » / « Test en cours », « Diagnostic terminé » / « Testé ».
- Impact : sur la même fiche, le panneau Suivi dit « Détecté » et « Corriger le suivi » propose « Inventorié ». Effort : S.
- Correctif : une seule table de libellés.

**UI-11 — Deux fuseaux horaires dans la même console.**
- Élément : panneau Notifications (`navigation.js`, date locale `16/12/2026 22:12`) contre le reste en UTC (`2026-12-16 21:12:00`).
- Impact : rapprocher une notification d'une ligne d'activité demande un calcul. Preuve : `82-notifications-1440-clair.png`. Effort : S.
- Correctif : un seul choix. Heure locale avec UTC en `title`, ou UTC partout avec le suffixe.

**UI-12 — Les adresses IP et MAC sont coupées sur deux lignes.**
- Élément : `.console-main { overflow-wrap: anywhere }` (`style.css`, règle `.console-main`), colonne « IP observée » à 1440 px (`192.0.2.2` / `6`) et MAC à 390 px.
- Impact : lecture et copie d'identifiants faussées. Preuve : `21-inventaire-1440-clair.png`, `21-inventaire-390-clair.png`. Effort : S.
- Correctif : `white-space: nowrap` sur `code` dans `.fleet-ip` et sur la MAC, élargir la colonne.

**UI-13 — Les réglages de déploiement Debian tiennent sur une page de 53 champs.**
- Écran : `/presets/{id}/options`. Mesuré : 53 champs, 4 394 px de haut, 16 listes sur « Par défaut » sans dire quelle est la valeur par défaut, 16 exemples en placeholder (`fr_FR.UTF-8`, `Europe/Paris`, `deb.debian.org`) qui se lisent comme des valeurs saisies, 3 textes d'aide. Bouton d'enregistrement uniquement en bas. Jargon non expliqué : « popularity-contest », « Signal de redémarrage de l'installateur », « Services APT ».
- Impact : l'administrateur ne sait pas ce qui sera réellement appliqué (miroir, dépôts non-free, mises à jour automatiques). Preuve : `53-modele-reglages-debian-1440-clair.png`. Effort : M.
- Correctif : « Par défaut (oui) » avec la valeur effective, exemples sous le champ, sections repliées sauf les trois premières, barre d'enregistrement collante.

**UI-14 — Création de modèle : erreur vague, règle de mot de passe cachée, pas de confirmation.**
- Écran : `/presets/new/debian`. Deux mots de passe différents donnent « Vérifiez le nom du modèle, la série et le compte. Ressaisissez le mot de passe et sa confirmation. » Le minimum de 12 caractères (`minlength="12"`) n'est écrit nulle part (8 pour le compte de la console, annoncé). Pas de bouton « Afficher », présent dans l'assistant. Après création, retour à la liste sans message.
- Preuve : `71-modele-erreur-mots-de-passe-1440-clair.png`, `72-modeles-apres-creation-1440-clair.png`. Effort : S.

**UI-15 — Le diagnostic de disque mélange tests sans risque et tests destructifs.**
- Écran : `/admin/inventaire/{id}/disktest`. La même liste propose « Test SMART court » et « Écriture avec plusieurs motifs ». Le champ « Saisissez DETRUIRE » est toujours affiché, même pour un test en lecture. Bouton standard. Pas de lien retour.
- Preuve : `34-diagnostic-disques-1440-clair.png`. Effort : S.
- Correctif : `<optgroup>` « Sans effacement » / « Efface le disque », champ de confirmation affiché seulement si un test en écriture est choisi, bouton danger dans ce cas.

**UI-16 — Effacement : « Partiel » et « Complet » ne sont pas expliqués.**
- Écran : `/admin/inventaire/{id}/wipe-disks`. Ni durée, ni ce qui est effacé (table de partitions, ou toute la surface). Preuve : `33-effacer-disques-1440-clair.png`. Effort : S.

**UI-17 — Le choix du système liste neuf liens sans dire lesquels sont prêts.**
- Écran : `/admin/inventaire/{id}/deploy`. Windows répond 409 sans image. Aucune indication d'image disponible, pas de logo alors que le catalogue en a.
- Preuve : `28-deployer-choix-systeme-1440-clair.png`, `32-installation-windows-409-1440-clair.png`. Effort : S.
- Correctif : « Image prête » ou « Aucune image → Ajouter » à côté de chaque système, systèmes prêts en premier.

**UI-18 — Les pages introuvables sont en texte brut, parfois en anglais.**
- Élément : `plain(...)` : « Not found » (5 occurrences), « Busy », « Method not allowed », « Console unavailable », à côté de « Appareil introuvable ».
- Preuve : `66-page-introuvable-1440-clair.png`, `67-route-inconnue-1440-clair.png`. Effort : S.
- Correctif : page 404 dans le gabarit de la console avec un lien vers l'inventaire.

**UI-19 — Rien ne signale que le service de traitement ne tourne pas.**
- Écran : `/overview`, `/jobs`. Sans worker, « Mise à jour de la liste des systèmes » reste « En attente » sans limite. La Vue d'ensemble affiche « Service de traitement · État non confirmé », en gris, au même niveau que les services sains. `docs/audit-parite-rust.md` note déjà ce manque.
- Impact : téléchargement d'image ou installation qui ne démarre jamais, sans explication. Preuve : `13-apres-assistant-1440-clair.png`. Effort : M.
- Correctif : signe de vie du worker, et alerte quand une tâche attend depuis plus de quelques minutes.

**UI-20 — Assistant : progression peu lisible et retours manquants.**
- Les étapes terminées ont le même gris que les étapes à venir (« Terminée » n'existe que pour les lecteurs d'écran, `ui.rs:306`). L'étape Vérification n'a ni « Retour » ni lien « Modifier ». Le dossier d'import des ISO montre le chemin par défaut en placeholder, lisible comme une valeur. À l'étape Options, « Passer les options » et « Vérifier la configuration » font la même chose quand rien n'est saisi. Un code erroné vide le champ.
- Preuve : `05-assistant-compte-erreur-1440-clair.png`, `10-assistant-options-1440-clair.png`, `12-assistant-verification-1440-clair.png`. Effort : S à M.
- Déjà corrigé depuis le brief du 13/12 : erreurs en ligne, session ouverte à la création du compte, bloc « Premiers pas ».
- Corrigé le 25/12/2026 : chaque étape affiche son état en toutes lettres, avec une coche pour les étapes terminées. Rendu à vérifier en clair, en sombre et sur téléphone.
- Reste ouvert : retour depuis Vérification (`onboarding.rs` ; `onboarding_capture.py` refuse aujourd'hui tout lien sur cette page), chemin par défaut du dossier d'import en placeholder (`images.rs`), « Passer les options » redondant (`onboarding/options.rs`), code erroné effacé du champ (`setup.rs`).

**UI-21 — Console en français uniquement.**
- Élément : `server/src/web/ui.rs:895` (`lang="fr"` en dur), aucune lecture de `Accept-Language`. Le README existe en anglais et le dépôt est public. Restes anglais dans l'interface : « Latest », « Stable », « Oldstable », mot de confirmation « RESET ».
- Impact : un administrateur non francophone qui suit `README.md` arrive sur une console qu'il ne lit pas. Effort : L (S pour l'écrire dans le README).

**UI-22 — La fiche d'un appareil fait 3 600 px, avec les actions à risque au milieu.**
- Écran : `/admin/inventaire/{id}`. Quatorze champs matériels à « — » quand l'inventaire est partiel. « Opérations PXE » arrive après Matériel, Stockage et Fiabilité. « Notes » et « Démarrage » sont hors panneau, avec un bouton d'enregistrement chacun. La fiche d'un appareil inconnu affiche la MAC en titre et en sous-titre.
- Preuve : `22-fiche-detectee-1440-clair.png`, `25-fiche-inconnue-1440-clair.png`. Effort : M.
- Correctif : masquer les champs vides, remonter les opérations sous le Suivi, replier Matériel par défaut.

**UI-23 — Activité, Tâches et Installations se recouvrent.**
- « Activité » liste les opérations des appareils et les tâches de l'appliance. « Tâches » liste les tâches de l'appliance. Le lien « Installations » d'Activité ouvre Activité filtrée. « Suivi de la tâche » d'un appareil vit sous Activité. Le titre de `/settings` est « Paramètres PXE », l'entrée de menu « Général ».
- Preuve : `35-activite-1440-clair.png`, `41-taches-1440-clair.png`, `56-parametres-1440-clair.png`. Effort : M.
- Correctif : une seule rubrique « Activité » avec un filtre « Appliance », ou renommer « Tâches » en « Tâches du serveur ».

**UI-24 — Cinq mots de confirmation différents.**
- SUPPRIMER (appareil), EFFACER (disques), DETRUIRE (tests), RESET (inventaire), REINITIALISER (instance). Le champ de suppression d'appareil n'a pas de style danger ni d'aide. Effort : S.
- Correctif : saisir le nom de l'objet (nom d'hôte) ou un mot unique, en français.

**UI-25 — La recherche rapide affiche « Aucune rubrique ne correspond » pour une recherche d'appareil valide.**
- Taper `srv-demo` affiche ce message alors qu'Entrée lance bien la recherche dans l'inventaire. Preuve : `83-recherche-rapide-1440-clair.png`. Effort : S.
- Correctif : « Entrée pour chercher « srv-demo » dans l'inventaire ».

**UI-26 — Connexion : l'identifiant est effacé après un échec.**
- Écran : `/login`. Pas de bouton « Afficher le mot de passe ». Le texte « Utilisez votre compte d'administration » est faux pour les comptes à droits limités. Preuve : `91-connexion-erreur-1440-clair.png`. Effort : S.

### Cosmétiques

**UI-27** — Apostrophes droites dans les étapes du suivi (`server/src/checkpoints.json`, 10 libellés : « Préparation de l'installation ») contre apostrophes typographiques partout ailleurs. Effort : S.

**UI-28** — Bouton « ⋯ » des images : points collés en haut d'un carré vide (`43-images-1440-clair.png`). Liens d'en-tête de 22 px de haut (« Voir l'activité », « Paramètres réseau », « Actualiser la tâche », ancres de la fiche) : sous les 24 px de WCAG 2.5.8 hors exception « en ligne ». Compteur de notifications à 11 px. Effort : S.

**UI-29** — Thème sombre : cases à cocher et boutons radio non cochés rendus en gris plein, lisibles comme désactivés (`10-assistant-options-390-sombre.png`). Effort : S.

**UI-30** — Barre de progression « Dans la file des tâches » du catalogue sans valeur ni libellé de ce qui avance (`45-images-ajouter-1440-clair.png`). Effort : S.

**UI-31** — `app/src/Views` (80 fichiers) et `app/public/*.js` ne sont plus servis mais restent dans le dépôt, avec un `app/README.md` qui décrit l'ancienne architecture. Risque : un contributeur corrige la mauvaise interface. Effort : M (déplacer les 4 ressources encore incluses par `ui.rs`, puis supprimer).

## 4. Parcours à friction

**A. Première installation après l'assistant en mode « Tester la console ».**
1. Assistant terminé → Vue d'ensemble, « Premiers pas : Choisir une image ». Bien.
2. Images PXE → Ajouter → cocher Debian 13 → « Télécharger la sélection ». La tâche part en file. Si le worker ne tourne pas, rien ne le dit (UI-19).
3. Inventaire → appareil → « Programmer une installation » → neuf systèmes sans disponibilité (UI-17).
4. Debian → formulaire. « Disque vérifié » : deux lignes sans taille (UI-03). Pas de lien retour (UI-08).
5. Envoi avec un nom en majuscules → page blanche « Nom ou confirmation invalide » (UI-01).
6. Précédent, correction, envoi → page blanche « Appareil ou PXE indisponible, ou… » (UI-06). Le PXE est désactivé depuis l'assistant, rien ne l'a rappelé.
7. Paramètres → Réseau PXE → activer → retour au formulaire, tout ressaisir.

**B. Annuler une installation programmée par erreur.**
1. Envoi réussi → « Suivi de la tâche », `install_only · En attente`, neuf étapes sans état (UI-07).
2. Aucun bouton « Annuler ». Retour à la fiche : « Programmer une installation » toujours en avant, aucun bouton d'annulation (UI-02).
3. Seule issue : Activité → Voir le suivi → déplier « Clôturer le suivi » → « Confirmer la clôture », malgré un texte qui demande de vérifier que l'opération est terminée.

**C. Repérer et traiter un échec.**
1. Inventaire : l'appareil en échec a la même pastille bleue que les autres (UI-05). Le compteur « Échecs 1 » aide.
2. Fiche → Activité → Suivi : aucune étape marquée en échec, un seul événement (UI-07).
3. « Journal d'installation » se télécharge au lieu de s'afficher. Aucun bouton pour reprogrammer.

**D. Éteindre un appareil.** Fiche → défiler jusqu'à « Opérations PXE » → « Arrêter » → page rechargée en haut, aucun message (UI-04).

## 5. Points forts à préserver

- **Contraste et thème** : aucun texte sous 4,5:1 (ou 3:1 en grand corps) sur 48 écrans, clair et sombre. Jetons de couleur cohérents (`style.css:9-93`).
- **Clavier** : lien d'évitement, focus de 3 px visible partout, ordre de tabulation logique, `Échap` ferme tiroir et dialogues et rend le focus au déclencheur, `Ctrl/Cmd+K`.
- **Responsive** : aucun débordement horizontal à 390 px ni à 720×450. L'inventaire passe de tableau à cartes. Zones défilantes focalisables.
- **Mouvement** : toutes les animations sont sous `prefers-reduced-motion: no-preference`.
- **Zone de danger** : dialogues natifs, conséquences détaillées (« Les clés d'enrôlement Secure Boot seront aussi supprimées »), saisie d'un mot, « Annuler » en premier.
- **Assistant** : erreurs en ligne avec « Aller au champ concerné », modes réseau décrits par leur effet (« Garder mon DHCP et ajouter le démarrage PXE »), case de confirmation avant de devenir serveur DHCP, commande à copier pour retrouver le code.
- **Honnêteté des libellés** : « La dernière observation correspond à une remontée PXE. Elle ne confirme pas que la cible est actuellement joignable. », « Une opération déjà lancée peut continuer sur l'appareil. », « État non confirmé ».
- **Sécurité perçue** : mots de passe jamais réaffichés, CSP par empreinte de script, session avec redirection propre vers la connexion, identité du disque vérifiée par numéro de série côté serveur.
- **Fonctionne sans JavaScript** : formulaires POST et redirections 303.

## 6. Backlog priorisé (impact / effort)

| # | Constat | Action | Effort |
| --- | --- | --- | --- |
| 1 | UI-03 | Taille et modèle dans les listes de disques | S |
| 2 | UI-08 | Confirmation qui dit « données effacées », bouton danger, lien Annuler | S |
| 3 | UI-05 | Badges d'état colorés dans l'inventaire | S |
| 4 | UI-04 | Confirmation et bandeau de retour pour arrêt, redémarrage, récupération | S-M |
| 5 | UI-02 | « Annuler l'installation programmée » sur la fiche et le suivi | M |
| 6 | UI-06 | Prérequis vérifiés à l'affichage du formulaire d'installation | M |
| 7 | UI-01 | Erreurs dans le gabarit, formulaire conservé (5 formulaires d'abord) | M puis L |
| 8 | UI-07 | Suivi avec états visuels, consigne, étape en échec | M |
| 9 | UI-19 | Signe de vie du worker et alerte de tâche bloquée | M |
| 10 | UI-10 | Une seule table de libellés d'état | S |
| 11 | UI-15 | Tests destructifs séparés, confirmation conditionnelle | S |
| 12 | UI-09 | Sous-menu Paramètres visible à 900 px | S |
| 13 | UI-11 | Un seul fuseau horaire | S |
| 14 | UI-13 | Réglages Debian : valeurs par défaut visibles, sections repliées | M |
| 15 | UI-17 | Disponibilité des images dans le choix du système | S |

## 7. Quick wins (moins d'une heure chacun)

- UI-03 : ajouter la taille au libellé des disques (la donnée est déjà dans `inventory_json`).
- UI-05 : remplacer `.device-state` par `status_badge` avec une table de tons.
- UI-08 : réécrire la case de confirmation et passer le bouton en `button--danger`.
- UI-10 : faire pointer `device_settings.rs` sur `admin::DEVICE_STATES`.
- UI-12 : `white-space: nowrap` sur les IP et les MAC.
- UI-07 (partiel) : remplacer `install_only` par le titre déjà calculé dans `entry_title` (`activity.rs:434`), ajouter le lien vers la fiche.
- UI-16 : une phrase d'aide sous « Mode d'effacement ».
- UI-18 : traduire « Not found », « Busy », « Method not allowed ».
- UI-24 : « RESET » → mot français.
- UI-25 : texte de la recherche rapide.
- UI-26 : conserver l'identifiant après un échec de connexion.
- UI-27 : apostrophes de `checkpoints.json`.
- UI-14 : écrire « Au moins 12 caractères » sous le mot de passe du modèle.
