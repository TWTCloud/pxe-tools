# Ce que la nouvelle console demande au moteur

Comparaison entre la maquette ([`reference/`](reference/README.md)) et `server/`, faite le 22 décembre 2026 par
lecture du code (`main`, fusion de la PR 375). Rien n'a été exécuté contre un serveur : les tâches qui
s'appuient sur une ligne « le moteur fait ceci » la vérifient par un test avant de s'y fier. Les numéros de
ligne ne sont pas repris, ils vieillissent ; les chemins sont sous `server/src/`.

## 1. Point de départ

- La console est écrite en HTML par `web/`, sur hyper 1 avec un aiguillage manuel (`web.rs`). Il n'y a pas
  d'API JSON de session.
- `/api/v1/` existe (`web/api.rs`) mais n'accepte qu'un jeton Bearer et ne couvre ni réglages ni comptes. La
  console ne l'utilise pas.
- JSON déjà servi avec la session : `/admin/notifications`, `/admin/session`, `/settings/updates/status`,
  installation groupée (`bulk-preflight`, `bulk-install`), dossiers de stockage, envoi d'ISO
  (`/api/media/upload`), réinitialisation d'usine, état d'une tâche.
- La console n'accepte que **2 requêtes authentifiées simultanées** (`web/admin.rs`, sémaphore), la troisième
  reçoit un 503.
- Les écritures n'acceptent que `application/x-www-form-urlencoded` ; la seule protection CSRF est le contrôle
  exact de l'en-tête `Origin`, avec un cookie `SameSite=Strict`.
- Un `fetch` ne prolonge pas la session : il faut le battement `POST /admin/session`. Sans session, la réponse
  est 401 avec `x-pxe-login-required` (en-tête de requête `x-pxe-console-request: 1`).
- La politique de sécurité du contenu interdit tout style ou script injecté.
- Appliquer les réglages réseau redémarre la console.

## 2. Règles de l'API

- Préfixe `/admin/api/`, derrière la session de la console, avec **la même table de droits** que les pages
  (`web/admin.rs`, `web/access.rs`).
- Toute écriture exige l'`Origin` attendue et `Content-Type: application/json`, avec une taille limitée. Aucun
  en-tête CORS.
- Erreurs : `{ "error": code, "message": phrase en français, "field": champ éventuel }`, statuts 403, 404,
  409, 422.
- Dates en ISO 8601 avec `Z` (la base les garde en UTC sans suffixe).
- Jamais `install_config_json` brut, ni empreinte ou mot de passe chiffré, ni secret scellé : au plus
  « défini » ou « non défini ».
- La logique est extraite des gestionnaires HTML et **partagée** avec eux, jamais recopiée.

## 3. API à créer

La colonne « Tâche » renvoie à [`PLAN.md`](PLAN.md).

### Session et coquille

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET me` | identité, droits, mode de connexion, rubriques visibles, version formatée | connecté | `access::account`, `profile` | S3 |
| `GET /admin/notifications` (existe) | ajoute effacements et annulations ; `app` donne l’écran de la nouvelle console | connecté | `web/notifications.rs` | A4 |

### Appareils et installation

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET devices?q&group&state&sort&page&per_page` | liste, `display_state`, présence, dernière opération, système installé, compteurs ; recherche aussi par numéro de série et par numéro d’appareil (`#42` seul, `42` en tête) ; `sort=seen` : dernière apparition | devices.read | `web/fleet.rs` | A1 |
| `POST devices` | `{mac,hostname?}` → 201 | devices.write | `devices::register` | A1 |
| `GET devices/{id}` | identité, inventaire filtré, demande en attente, opération annulable ou non, blocages, actions permises avec leur motif, réservation | devices.read | `readiness`, `command_status`, `busy` | A1 |
| `GET devices/{id}/history` | démarrages, événements, installations, historique des disques | devices.read | `inventory`, `disk_history` | A1 |
| `GET devices/{id}/inventory.json` | relevé complet | administrateur | `inventory::render` | A1 |
| `PATCH devices/{id}` | `{notes?,boot_mode?,local_boot_source?}` | devices.write | `device_settings` | A2 |
| `POST devices/{id}/status` | 204 ; `{status:"discovered"\|"installed"\|"failed"\|"unknown"}` | devices.write | `correct_status`, restreint | A2 |
| `POST devices/delete` | `{ids,confirm:"SUPPRIMER"}` → `{deleted,in_progress,missing}` | devices.delete | `devices/removal.rs` | A2 |
| `POST devices/{id}/actions/{reboot\|shutdown\|rediscover}` | 202 `{queued_for}` | devices.power | `device_operations.rs` | A2 |
| `POST devices/{id}/actions/{rescue\|rescue-exit}` | 202 | administrateur | idem | A2 |
| `POST devices/{id}/actions/identify` | 204 ; l’écran d’un appareil en découverte affiche un bandeau pendant une minute, 409 sinon | devices.power | `discovery::poll` | — |
| `DELETE devices/{id}/pending-command` | 204 ; annule aussi la tâche serveur | devices.power | à compléter | A2 |
| `POST devices/{id}/disktests`, `DELETE …/disktests/current` | `{disks:[{disk,mode}],parallel,post_action,confirm?}` → 201 `{action_id}` | disks.diagnose, disks.wipe si écriture | `devices/diagnostics.rs` | A2 |
| `POST devices/{id}/wipes` | `{targets:[{disk,mode}],post_action,confirm:"EFFACER"}` → 201 `{action_id}` | disks.wipe | `devices/wipe.rs` | A2 |
| `GET devices/{id}/install-options` | familles, images avec motif de refus, modèles, disques, modes réseau, langues | deployments.write | `devices/systems.rs`, `readiness` | A3 |
| `POST devices/{id}/install/{debian\|linux\|windows}` | 201 `{action_id?}` | deployments.write | `plan_installation`, `linux`, `windows` | A3 |
| `POST devices/{id}/install/debian-advanced/{review\|start}` | empreinte de revue, confirmations | deployments.write | `devices/advanced.rs` | A3 |
| `GET`/`DELETE devices/{id}/windows-assignment`, `DELETE …/reservation` | suivi de l'affectation (servie, appliquée, premier démarrage) ; 204 | deployments.write | `windows`, `RemoveReservation` | A3 |
| `GET bulk/models`, `POST bulk/preflight`, `bulk/install` | modèles admis ; JSON existant, entrée passée en JSON | deployments.write | `devices/bulk.rs` | A3 |

`GET devices/{id}/install-options` porte aussi, sous `debian`, le domaine de l'appareil (`domain`), la dernière
configuration (`saved`, nulle quand elle ne peut pas être reprise en guidé) et les réglages fins (`settings`, sous
leurs noms `opt_…`). `POST …/install/debian` accepte les surcharges d'une installation sous les noms des champs de
l'ancien formulaire (`domain`, `admin_user_*`, `root_login_mode`, `opt_…`), toujours en texte ; un champ vide ou
absent garde la valeur du modèle, sauf `domain` absent qui garde celui de l'appareil. `"preset": "0"` reprend la
dernière configuration.

### Suivi et activité

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET actions/{id}` | type, issue, étapes datées (dont « supposée »), dernier signal, événements, disques, journal d’effacement ou de test, cause d’échec, actions permises | activity.read ; logs.read pour le journal | `activity`, `steps`, `web/failure.rs` | A4 |
| `POST actions/{id}/cancel` | → `{device_status}` (état **précédent** restauré) | deployments.write | `cancel_scheduled` | A4 |
| `POST actions/{id}/close` | `{confirm:true}` → `{device_status,outcome_unknown}` ; l'événement de clôture est toujours journalisé | activity.close | `activity::close` | A4 |
| `GET /actions/{id}/log/{install\|ansible}` (existe) | journal | logs.read | tel quel | A4 |
| `GET jobs?filter&page`, `GET jobs/{id}`, `POST jobs/{id}/retry` | tâches du serveur : liste avec l’alerte du service, détail avec journal, relance (jeton Red Hat à ressaisir) | jobs.read ; logs.read ; administrateur | `web/jobs.rs`, `worker_status` | A4 |
| `GET activity?type&status&device&q&page` | activité, **inventaires compris** ; distingue annulation et clôture | activity.read | CTE `ACTIVITY` + `discoveries` | A4 |
| `GET home` | réseau PXE, service de traitement, étape suivante, images ; les appareils et l’activité viennent de leurs listes ; chaque partie selon les droits | par partie | `web/overview.rs`, `worker_status` | A4 |

### Systèmes, catalogue, médias

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET systems` | **agrégation à écrire** : images, Windows, RHEL, Proxmox, Alpine ; état, progression, taille connue, actions permises avec motif | images.read | `managed_images`, `winpe::image_library`, `linux_boot::available` | A5 |
| `GET systems/{id}/usages` | modèles et appareils avec la raison | presets.read ou devices.read | `images::model_references` | A5 |
| `PUT systems/{id}`, `POST …/download`, `DELETE systems/{id}` | activer, relancer, supprimer (asynchrone, refus motivés) | images.write | `images::change` | A5 |
| `POST systems/{id}/download/cancel` | annuler avec `{"confirmed":true}` → 202. La préparation finale renvoie 409. | images.write | `systems::cancel_download` | A5 |
| `GET systems/service` | Alpine : état, progression, raison d’un échec, versions précédentes, place, actions permises avec motif | images.read | `alpine::latest`, `alpine::retained` | A5 |
| `POST systems/service/prepare` | système de service | images.write | `alpine::queue` | A5 |
| `DELETE systems/service` | retirer Alpine : `{"confirm":"Alpine"}`, refusé tant que PXE en a besoin (asynchrone) | images.write | `alpine::queue_removal` | A5 |
| `GET catalog` | familles, versions, architectures, actualisation, automatique, `pxe_ready` | images.read | `catalog()` | A5 |
| `POST catalog/selection`, `catalog/refresh`, `PUT catalog/auto` | | images.write | `queue_image`, `refresh_catalog`, `auto_refresh` | A5 |
| `POST media`, `media/rhel`, `media/windows-evaluation` | import par nom de fichier ou lien, DVD avec jeton (`{images, token}`), évaluations (`{versions, language}`) → 202 | images.write | `media`, `images/rhel.rs`, `images/windows_catalog.rs` | A5 |
| `GET media/offers` | DVD Red Hat et versions d’évaluation proposés, avec leur état et leurs langues | images.write | `catalog_series` | A5 |
| `POST /api/media/upload` (existe) | binaire, `application/octet-stream` imposé | images.write | tel quel | A5 |
| `GET`/`PUT storage`, `GET`/`POST storage/folders` | dossier d'import | administrateur | `browse_storage`, `create_storage` | A5 |

Fait en A5 : `GET systems` porte aussi les préparations de médias et le système de service (pas de
`GET jobs?ids=`), et `GET catalog` les distributions et Proxmox VE. Le jeton Red Hat, l’évaluation de Windows
Server (`media/offers` donne les choix) et le dossier d’import (`storage`) sont portés depuis.

### Modèles d'installation

Fait : toutes les routes du tableau, et `GET presets/options` (séries Debian, éditions Windows, playbooks).
`GET`/`PUT presets/{id}/deployment` porte les réglages Debian champ par champ : `PUT {"fields": {…}}`
n’enregistre que les champs envoyés, et les quatre plans restent des textes JSON. L’export ne contient ni
empreinte, ni mot de passe chiffré, ni identifiants de proxy, ni appareil de référence ; l’import d’un modèle
de même nom et de même famille garde le mot de passe en place. Un modèle Debian créé par la console est un
modèle Debian ordinaire : ses réglages se complètent ensuite.

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET presets`, `GET presets/{id}` | jamais de secret : `has_password` | presets.read ; presets.write pour le détail | `web/presets.rs` | A6 |
| `POST presets`, `PUT`/`DELETE presets/{id}`, `POST …/duplicate` | champs par famille (9 familles) | presets.write (+ ansible.run) | `create`, `native::save`, `duplicate` | A6 |
| `GET`/`PUT presets/{id}/deployment` | réglages Debian avancés | presets.write | `presets/options.rs`, `debian_fields` | A6 |
| `POST presets/import`, `GET presets/{id}/export` | JSON ≤ 1 Mio, **export sans secret** | presets.write | `preset_import` | A6 |
| `POST presets/git/pull`, `presets/{id}/git/publish`, `…/git/resolve` | `{choice}` | presets.write | `presets::pull` | A6 |

`/presets/{id}.json`, l'adresse de l'ancienne console, renvoie le même fichier que `GET presets/{id}/export`.

### Réglages

Fait, sauf l’édition Windows. Les identifiants de tâche partent en `{"job_ids": ["…"]}`, et un refus nomme son
champ (`dhcp.first`, `private_key`, `addresses.0`…). `GET settings/console-port` dit aussi si l’accès est direct ;
l’essai se confirme comme aujourd’hui sur `/settings/console`, servi par le nouveau port : il n’y a pas de route de
confirmation. La clé privée n’est ni renvoyée ni journalisée. La réinitialisation complète garde sa route de
formulaire, `POST /settings/factory-reset`, et la page suit vers `/init`.

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET settings` | découverte, DNS de préremplissage, iPXE, délai de session | settings.read | `web/settings.rs` | A7 |
| `PATCH settings/discovery`, `PUT settings/dns`, `settings/ipxe`, `settings/session` | | settings.write ; attente et session : administrateur | idem | A7 |
| `GET`/`PUT settings/network` | rôle, interfaces, DHCP (passerelle, DNS, confirmation), 202 `{job_ids}` | administrateur | `web/onboarding.rs` | A7 |
| `POST settings/pxe/apply`, `pxe/rebuild-grub`, `secure-boot/renew` | 202 `{job_ids}` | administrateur | `web/settings.rs` | A7 |
| `GET`/`PUT`/`DELETE settings/certificate`, `PUT …/acme` | certificat **et** clé ; ACME complet | administrateur | `web/certificates.rs`, `web/acme.rs` | A7 |
| `GET`/`POST`/`DELETE settings/console-port` | essai de 120 s, confirmé depuis le nouveau port ; annulation | administrateur | `web/console_port.rs` | A7 |
| `GET /settings/updates/status`, `POST /settings/updates` (existent) | l’état porte `checked_at` et `auto_check` | administrateur | `web/updates.rs` | A7 |
| `GET settings/services` | états réellement connus | settings.read | `web/overview.rs` | A7 |
| `POST settings/reset-inventory` | `{confirm:"REINITIALISER"}` | administrateur | `settings::reset` | A7 |
| `GET settings/windows`, `PUT …` | édition Windows ; **non portée**, abandon à confirmer (PARITE.md) | administrateur | `web/settings.rs` | — |
| `GET settings/ansible`, `PUT …/git`, `…/module`, `POST …/approve`, `…/approve-variables`, `…/vault`, `…/webhook-secret` | `approval.variables` contient le texte à relire quand l’approbation est exigée. `approve-variables` reçoit `{digest}` et répond 409 si les variables ont changé. Le coffre est à usage unique et le secret du webhook est rendu à sa création. En lecture seule, la réponse contient uniquement `variable_status` (bilan ou valeur nulle). | administrateur, bilan avec settings.read | `web/ansible_settings.rs` | A8 |
| `POST devices/{id}/ansible/{pull,redeploy,retry}`, `PUT …/auto-deploy` | 202 `{job_id, action_id}` ; la fiche porte `ansible` (droits et refus) | ansible.run | `web/device_ansible.rs` | A8 |

L’installation du module passe par la route de formulaire `POST /settings/updates` (`action=install-ansible`). La
suppression de l’ancienne clé privée enregistrée en base n’est pas portée (PARITE.md, abandon à confirmer).

### Comptes

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET me/sign-in` | état du mot de passe, moyens de connexion, fournisseurs qu’il reste à lier | connecté | `web/profile.rs` | A9 |
| `POST me/password` | `{current,password,confirm}` → `{signed_out}` et le cookie de la session rouverte ; essais comptés comme des connexions | compte local | `web/profile.rs` | A9 |
| `GET tokens` (`?all=true`), `POST tokens`, `POST tokens/{id}/rotate`, `DELETE tokens/{id}` | secret rendu à la création et au renouvellement seulement | connecté ; `all` et les jetons d’autrui : administrateur | `web/access.rs` | A9 |
| `GET`/`POST accounts`, `PATCH accounts/{id}`, `POST accounts/activate` | 18 droits ; un champ absent du `PATCH` garde sa valeur ; désactivation, pas de suppression | administrateur | `web/access.rs` | A9 |
| `POST group-rights`, `PUT`/`DELETE group-rights/{id}` | droits par groupe ; la liste est rendue par `GET accounts` | administrateur | `web/access.rs`, `web/oidc.rs` | A9 |
| `GET access-events` | 30 derniers changements de comptes, droits et jetons | administrateur | `web/access.rs` | A9 |

La liaison d’un fournisseur passe par la route de formulaire `POST /admin/profile/oidc/{nom}` ; avec
`retour=app`, elle ramène à « Mon compte » de la nouvelle console (`#/compte?identity=…`).

## 4. Ce qui change dans le comportement du moteur

| Changement | Pourquoi | Tâche |
|---|---|---|
| Accepter `/api/install-end` après une clôture, tant que personne n'a corrigé l'état | Aujourd'hui la clôture marque l'installation `aborted` : la fin reçoit 409 et l'installateur Debian, Linux ou Proxmox peut finir en erreur, alors que la console dit qu'il « peut continuer ». | S4 |
| Relever ou séparer la limite de 2 requêtes simultanées | La console React charge plusieurs ressources à la fois. | S3 |
| Lecteur JSON borné avec contrôle d'`Origin` | Seuls les formulaires sont lus aujourd'hui. | S3 |
| Servir `/app/` avec sa propre politique de contenu (`script-src 'self'; connect-src 'self'`) | La politique actuelle n'admet que des scripts à empreinte. | S2 |
| Cause d'échec en français (message et marche à suivre par étape) | La maquette l'affiche ; le moteur ne garde que le signalement brut. | A4 |
| Journaliser la clôture sur les deux routes, et lister les inventaires dans l'activité | Sinon l'activité ne peut ni distinguer « clôturé » ni montrer un inventaire. | A4 |

## 5. Là où la maquette promet plus que le moteur

Traités par la tâche M1 le 22 décembre 2026. Sauf mention contraire, **le texte s'adapte au moteur**.
« → M2 » : renvoyé, en tout ou partie, au dessin des écrans manquants.

### Appareils et actions

1. [x] Redémarrer, refaire l'inventaire, récupération, test : rien ne garantit que l'appareil redémarre (SSH, puis
   réveil réseau, qui ne redémarre pas une machine allumée).
    - Fait. Fiche, fenêtres et suivi : « s’il ne redémarre pas, faites-le à la main ».
2. [x] Un effacement redémarre la machine dès qu'il le peut et **n'a pas d'annulation** ; l'inventaire demandé non
   plus.
    - Fait. La fenêtre d’effacement et celle d’inventaire le disent.
3. [x] L'effacement vise plusieurs disques, avec un mode par disque et une action finale.
    - Fait. Fenêtre « Effacer des disques » : cases par disque, mode par disque, action finale.
4. [x] Sept tests de disque, dont trois écrivent (`DETRUIRE`) : ces trois-là vont dans « Effacer un disque ».
    - Fait. « Tester les disques » garde les quatre lectures ; les trois écritures sont dans « Effacer des disques ».
      Action finale automatique, redémarrage ou arrêt.
5. [x] Les actions sont aussi refusées pendant un effacement ou un test.
    - Fait. Menus et boutons grisés pendant une installation, un inventaire, un effacement ou un test.
6. [x] La suppression reste permise pendant une opération : la fenêtre doit le dire.
    - Fait. La fenêtre de suppression le dit quand une opération est prévue ou en cours.
7. [x] « Jamais démarré » : l'état `unknown` a en réalité déjà été vu sur le réseau ; il manque un état
   « effacement en cours ».
    - Fait. États « À inventorier » et « Effacement en cours ». Aucun appareil d’exemple n’est « À inventorier ».
8. [x] « Dernier démarrage par le réseau » : à lire dans les sessions de démarrage, pas dans `last_seen_at`.
    - Fait. Libellé conservé ; la lecture des sessions de démarrage revient à l’API.
9. [x] Contenu lisible des disques, disque « système », santé « à surveiller » : à déduire des partitions et des
   compteurs SMART, pas fournis tels quels.
    - Fait. Onglet Disques : « estimés d’après le relevé SMART et les partitions ».
10. [x] « Démarrage sur son disque » est sans effet sur un appareil prêt, en échec ou pas encore inventorié.
    - Fait. Mention « Sans effet pour l’instant » sur la fiche.
11. [x] « Redémarrez le serveur TWT Deploy » quand le traitement est arrêté : le service est `pxe-tools-worker`.
    - Fait. Accueil et réglages nomment `pxe-tools-worker`.

### Installation

12. [x] Debian : image **et** modèle, tous deux requis ; le compte vient du modèle.
    - Fait. L’assistant exige un modèle Debian et reprend son compte.
13. [x] Adresse fixe : Debian seulement, avec préfixe (pas masque) et champ DNS ; la réservation DHCP manque.
    - Fait. Préfixe et DNS. La réservation DHCP est montrée grisée : la maquette ne relie pas l’assistant aux réglages réseau.
14. [x] Autres Linux et Proxmox : UEFI, DHCP seul, numéro de série du disque obligatoire, mot de passe confirmé ;
    Proxmox demande un nom complet (FQDN) et une adresse électronique.
    - Fait. Confirmation du mot de passe, disque sans numéro de série refusé, adresse automatique seulement. Avec un
      modèle, le compte, le mot de passe et l’adresse e-mail viennent du modèle.
15. [x] Windows : langue, clé de produit Server, mot de passe de 8 à 127 caractères, nom de 15 caractères au plus ;
    **une seule affectation à la fois sur tout le serveur**, qui expire au bout d'une heure, sans suivi.
    - Fait. Les dix langues du moteur, règles du mot de passe (complexité pour Server) et du nom, délai d’une heure.
      Un nouveau Windows remplace celui qui était prévu, avec un avertissement. → M2 : clé de produit d’une ISO Server
      qui n’est pas d’évaluation (le catalogue n’a que des évaluations, qui la refusent).
16. [x] Installation groupée : le redémarrage est **décoché** par défaut ; plusieurs disques sont admis avec un
    partitionnement personnalisé ; une vérification préalable existe.
    - Fait. Redémarrage décoché, choisi avant la vérification préalable ; texte du refus à plusieurs disques corrigé.
17. [x] Après un échec, seul un nouvel inventaire (ou une correction d'état) débloque l'appareil.
    - Fait. Fiche et assistant ne proposent que le nouvel inventaire ou la correction d’état.
18. [x] Annuler rend l'état précédent, pas toujours « Prêt à installer ».
    - Fait. Texte de la fenêtre d’annulation ; état, nom, système et modèle restaurés.

### Systèmes et modèles

19. [x] Pas de taille avant téléchargement (sauf Red Hat), pas de total occupé, pas d'octets pour les
    distributions.
    - Fait. Tailles seulement pour Red Hat et les images présentes ; bloc « Place occupée » retiré.
    - Les téléchargements du catalogue peuvent être annulés avec confirmation avant la préparation finale.
20. [x] Versions majeures seulement pour Alma, Rocky, Fedora et CentOS ; Windows proposé : Server d'évaluation
    2025 et 2022. arm64 existe.
    - Fait. Versions majeures, Windows Server 2025 et 2022, choix Intel / AMD ou ARM (Proxmox compris, Windows exclu).
21. [x] L'actualisation automatique est désactivée par défaut, et une actualisation **peut retélécharger** une image
    Debian modifiée.
    - Fait. Actualisation coupée par défaut, avec l’avertissement Debian.
22. [x] Proxmox exige le service PXE actif.
    - Fait. Mention sous Proxmox VE dans le catalogue.
23. [x] Images : états « en attente », « suppression en cours », « fichiers manquants » ; la suppression est
    asynchrone et aussi refusée pour un modèle, un transfert, le secours ou une opération.
    - Fait. Nouveaux états, suppression différée et motifs de refus (modèle, transfert, installation, opération ou
      récupération pour Debian).
24. [x] ISO locale : un nom de fichier dans le dossier d'import (`/srv/http/media/inbox`), pas un chemin ;
    empreinte obligatoire pour Windows. Red Hat ne s'envoie pas depuis le navigateur.
    - Fait. Nom de fichier et dossier d’import, empreinte obligatoire pour Windows, plus d’envoi Red Hat ni
      d’empreinte à saisir pour son DVD.
25. [x] Un modèle Windows n'a ni compte ni mot de passe. Les neuf familles ont des modèles, facultatifs hors Debian
    et Windows. Le dépôt Git des modèles est global, pas choisi à l'import.
    - Fait. Modèles Windows et Windows Server sans compte, neuf familles, « Synchroniser depuis Git » global.

### Réglages et comptes

26. [x] Réseau : passerelle, DNS et confirmation pour le rôle serveur DHCP ; sous-réseau PXE et annonce proxy sont
    deux champs ; l'application n'est pas immédiate et redémarre la console.
    - Fait. Champs ajoutés, confirmation, redémarrage de la console annoncé.
27. [x] « DNS » de la découverte : il ne fait que préremplir les adresses fixes.
    - Fait. Champ renommé « DNS proposé pour les adresses fixes ».
28. [x] Mises à jour : installation de TWT Deploy à dessiner ; pas d'installation des paquets système ; redémarrage
    seulement s'il est requis et qu'aucune opération PXE n'est en cours.
    - Fait. Plus de bouton pour les paquets ni de redémarrage permanent. → M2 : installation de TWT Deploy et redémarrage quand il est requis.
29. [x] Aucune sonde « réponse aux appareils » (TFTP, dnsmasq).
    - Fait. Lignes retirées des services, annonce proxy DHCP comprise.
30. [x] Certificat et clé séparés, ACME complet ; le changement de port est un essai à confirmer.
    - Fait. Deux champs PEM, ACME complet, essai du port à confirmer.
31. [x] Pas de suppression de compte (désactivation) ; 18 droits, pas 7 ; droits de jeton limités à ceux de l'API.
    - Fait. Désactivation et droits de jeton de l’API. → M2 : les 18 droits, groupés par lots.
32. [x] Le journal des accès n'enregistre ni connexions ni échecs ; les jetons n'ont pas de « dernière
    utilisation ».
    - Fait. Journal des changements seulement ; plus de « dernière utilisation ».
33. [x] Le délai de déconnexion va de 1 à 480 minutes (480 par défaut).
    - Fait. Saisie de 1 à 480 minutes, 480 par défaut.
34. [x] Menu, recherche et boutons doivent suivre les droits du compte.
    - → M2 : avec les lots de droits (écart 31).
