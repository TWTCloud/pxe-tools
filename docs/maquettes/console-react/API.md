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
| `GET /admin/notifications` (existe) | ajouter effacement et annulation ; liens vers les nouvelles adresses | connecté | `web/notifications.rs` | A4 |

### Appareils et installation

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET devices?q&group&state&sort&page&per_page` | liste, `display_state`, présence, dernière opération, système installé, compteurs ; recherche aussi par numéro de série | devices.read | `web/fleet.rs` | A1 |
| `POST devices` | `{mac,hostname?}` → 201 | devices.write | `devices::register` | A1 |
| `GET devices/{id}` | identité, inventaire filtré, demande en attente, opération annulable ou non, blocages, actions permises avec leur motif, réservation | devices.read | `readiness`, `command_status`, `busy` | A1 |
| `GET devices/{id}/history` | démarrages, événements, installations, historique des disques | devices.read | `inventory`, `disk_history` | A1 |
| `GET devices/{id}/inventory.json` | relevé complet | administrateur | `inventory::render` | A1 |
| `PATCH devices/{id}` | `{notes?,boot_mode?,local_boot_source?}` | devices.write | `device_settings` | A2 |
| `POST devices/{id}/status` | `{status:"discovered"\|"installed"}` | devices.write | `correct_status`, restreint | A2 |
| `POST devices/delete` | `{ids,confirm:"SUPPRIMER"}` | devices.delete | `devices/removal.rs` | A2 |
| `POST devices/{id}/actions/{reboot\|shutdown\|rediscover}` | 202 `{queued_for}` | devices.power | `device_operations.rs` | A2 |
| `POST devices/{id}/actions/{rescue\|rescue-exit}` | 202 | administrateur | idem | A2 |
| `DELETE devices/{id}/pending-command` | 204 ; annule aussi la tâche serveur | devices.power | à compléter | A2 |
| `POST devices/{id}/disktests`, `PATCH`/`DELETE …/current` | `{disks:[{disk,mode}],parallel,post_action,confirm?}` | disks.diagnose, disks.wipe si écriture | `devices/diagnostics.rs` | A2 |
| `POST devices/{id}/wipes` | `{targets:[{disk,mode}],post_action,confirm:"EFFACER"}` | disks.wipe | `devices/wipe.rs` | A2 |
| `GET devices/{id}/install-options` | familles, images avec motif de refus, modèles, disques, modes réseau, langues | deployments.write | `devices/systems.rs`, `readiness` | A3 |
| `POST devices/{id}/install/{debian\|linux\|windows}` | 201 `{action_id?}` | deployments.write | `plan_installation`, `linux`, `windows` | A3 |
| `POST devices/{id}/install/debian-advanced/{review\|start}` | empreinte de revue, confirmations | deployments.write | `devices/advanced.rs` | A3 |
| `GET`/`DELETE devices/{id}/windows-assignment`, `DELETE …/reservation` | suivi de l'affectation (servie, appliquée, premier démarrage) ; 204 | deployments.write | `windows`, `RemoveReservation` | A3 |
| `POST bulk/preflight`, `bulk/install` | JSON existant, entrée passée en JSON | deployments.write | `devices/bulk.rs` | A3 |

### Suivi et activité

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET actions/{id}` | type, état, étapes datées (dont « supposée »), dernier signal, événements, progression, cause d'échec, `cancellable`, `closable` | activity.read | `activity::task`, `steps` | A4 |
| `POST actions/{id}/cancel` | → `{device_status}` (état **précédent** restauré) | deployments.write | `cancel_scheduled` | A4 |
| `POST actions/{id}/close` | `{confirm:true}` → `{device_status,outcome_unknown}` ; l'événement de clôture est toujours journalisé | activity.close | `activity::close` | A4 |
| `GET /actions/{id}/log/{install\|ansible}` (existe) | journal | logs.read | tel quel | A4 |
| `GET jobs?filter&page`, `GET jobs/{id}`, `POST jobs/{id}/retry` | tâches du serveur : liste, détail avec journal, relance (jeton Red Hat à ressaisir) | jobs.read ; logs.read ; administrateur | `web/jobs.rs` | A4 |
| `GET activity?type&status&device&q&page` | activité, **inventaires compris** ; distingue annulation et clôture | activity.read | CTE `ACTIVITY` + `discoveries` | A4 |
| `GET home` | PXE, service de traitement, compteurs, appareils prêts et à suivre, images, activité récente ; chaque partie selon les droits | par partie | `web/overview.rs`, `worker_status` | A4 |

### Systèmes, catalogue, médias

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET systems` | **agrégation à écrire** : images, Windows, RHEL, Proxmox, Alpine ; état, progression, taille connue, actions permises avec motif | images.read | `managed_images`, `winpe::image_library`, `linux_boot::available` | A5 |
| `GET systems/{id}/usages` | modèles et appareils avec la raison | presets.read ou devices.read | `images::model_references` | A5 |
| `PUT systems/{id}`, `POST …/download`, `DELETE systems/{id}` | activer, relancer, supprimer (asynchrone, refus motivés) | images.write | `images::change` | A5 |
| `POST systems/service/prepare` | système de service | images.write | `alpine::queue` | A5 |
| `GET catalog` | familles, versions, architectures, actualisation, automatique, `pxe_ready` | images.read | `catalog()` | A5 |
| `POST catalog/selection`, `catalog/refresh`, `PUT catalog/auto` | | images.write | `queue_image`, `refresh_catalog`, `auto_refresh` | A5 |
| `POST media`, `media/rhel`, `media/windows-evaluation` | import par nom de fichier, lien ou jeton → 202 | images.write | `media`, `rhel::queue` | A5 |
| `POST /api/media/upload` (existe) | binaire, `application/octet-stream` imposé | images.write | tel quel | A5 |
| `GET jobs?ids=` | état, progression, message, octets quand connus | jobs.read, ou images.write pour les médias | `web/jobs.rs` | A5 |
| `GET`/`PUT storage`, `GET`/`POST storage/folders` | dossier d'import | administrateur | `browse_storage`, `create_storage` | A5 |

### Modèles d'installation

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET presets`, `GET presets/{id}` | jamais de secret : `has_password` | presets.read ; presets.write pour le détail | `web/presets.rs` | A6 |
| `POST presets`, `PUT`/`DELETE presets/{id}`, `POST …/duplicate` | champs par famille (9 familles) | presets.write (+ ansible.run) | `create`, `native::save`, `duplicate` | A6 |
| `GET`/`PUT presets/{id}/deployment` | réglages Debian avancés | presets.write | `presets/options.rs`, `debian_fields` | A6 |
| `POST presets/import`, `GET presets/{id}/export` | JSON ≤ 1 Mio, **export sans secret** | presets.write | `preset_import` | A6 |
| `POST presets/git/pull`, `presets/{id}/git/publish`, `…/git/resolve` | `{choice}` | presets.write | `presets::pull` | A6 |

`/presets/{id}.json` renvoie aujourd'hui l'empreinte et le mot de passe chiffré : ne pas la brancher sur la
nouvelle console.

### Réglages

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `GET settings` | découverte, DNS de préremplissage, iPXE, délai de session | settings.read | `web/settings.rs` | A7 |
| `PATCH settings/discovery`, `PUT settings/dns`, `settings/ipxe`, `settings/session` | | settings.write ; attente et session : administrateur | idem | A7 |
| `GET`/`PUT settings/network` | rôle, interfaces, DHCP (passerelle, DNS, confirmation), 202 `{job_id}` | administrateur | `web/onboarding.rs` | A7 |
| `POST settings/pxe/apply`, `pxe/rebuild-grub`, `secure-boot/renew` | 202 `{job_ids}` | administrateur | `web/settings.rs` | A7 |
| `GET`/`PUT`/`DELETE settings/certificate`, `PUT …/acme` | certificat **et** clé ; ACME complet | administrateur | `web/certificates.rs`, `web/acme.rs` | A7 |
| `GET`/`POST settings/console-port` | essai de 120 s, confirmé depuis le nouveau port | administrateur | `web/console_port.rs` | A7 |
| `GET /settings/updates/status`, `POST /settings/updates` (existent) | ajouter `checkedAt` et `autoCheck` | administrateur | `web/updates.rs` | A7 |
| `GET settings/services` | états réellement connus | settings.read | `web/overview.rs` | A7 |
| `POST settings/reset-inventory` | `{confirm:"REINITIALISER"}` | administrateur | `settings::reset` | A7 |
| `GET settings/windows`, `PUT …` | édition Windows | administrateur | `web/settings.rs` | A7 |
| `GET settings/ansible`, `PUT …/git`, `…/module`, `POST …/approve`, `…/vault` | mot de passe de coffre à usage unique | administrateur | `web/ansible_settings.rs` | A8 |
| `POST devices/{id}/ansible/{action}` | relancer, redéployer, automatique | ansible.run | `web/device_ansible.rs` | A8 |

### Comptes

| Méthode et chemin | Réponse ou corps | Droit | Réutilise | Tâche |
|---|---|---|---|---|
| `POST me/password` | `{current,password,confirm}` | compte local | `web/profile.rs` | A9 |
| `GET`/`POST tokens`, `POST tokens/{id}/rotate`, `DELETE tokens/{id}` | secret affiché une seule fois | connecté ; tous les jetons : administrateur | `web/access.rs` | A9 |
| `GET`/`POST accounts`, `PATCH accounts/{id}`, `POST accounts/activate` | 18 droits ; désactivation (pas de suppression) | administrateur | `access::users` | A9 |
| `GET`/`POST`/`PUT`/`DELETE group-rights`, `GET auth` | droits par groupe, fournisseurs | administrateur | `web/access.rs`, `web/oidc.rs` | A9 |
| `GET access-events` | journal des administrations et jetons | administrateur | `web/access.rs` | A9 |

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

À corriger dans la maquette (tâche M1) avant d'écrire les écrans. Sauf mention contraire, **le texte s'adapte
au moteur**.

### Appareils et actions

1. Redémarrer, refaire l'inventaire, récupération, test : rien ne garantit que l'appareil redémarre (SSH, puis
   réveil réseau, qui ne redémarre pas une machine allumée).
2. Un effacement redémarre la machine dès qu'il le peut et **n'a pas d'annulation** ; l'inventaire demandé non
   plus.
3. L'effacement vise plusieurs disques, avec un mode par disque et une action finale.
4. Sept tests de disque, dont trois écrivent (`DETRUIRE`) : ces trois-là vont dans « Effacer un disque ».
5. Les actions sont aussi refusées pendant un effacement ou un test.
6. La suppression reste permise pendant une opération : la fenêtre doit le dire.
7. « Jamais démarré » : l'état `unknown` a en réalité déjà été vu sur le réseau ; il manque un état
   « effacement en cours ».
8. « Dernier démarrage par le réseau » : à lire dans les sessions de démarrage, pas dans `last_seen_at`.
9. Contenu lisible des disques, disque « système », santé « à surveiller » : à déduire des partitions et des
   compteurs SMART, pas fournis tels quels.
10. « Démarrage sur son disque » est sans effet sur un appareil prêt, en échec ou pas encore inventorié.
11. « Redémarrez le serveur PXE Tools » quand le traitement est arrêté : le service est `pxe-tools-worker`.

### Installation

12. Debian : image **et** modèle, tous deux requis ; le compte vient du modèle.
13. Adresse fixe : Debian seulement, avec préfixe (pas masque) et champ DNS ; la réservation DHCP manque.
14. Autres Linux et Proxmox : UEFI, DHCP seul, numéro de série du disque obligatoire, mot de passe confirmé ;
    Proxmox demande un nom complet (FQDN) et une adresse électronique.
15. Windows : langue, clé de produit Server, mot de passe de 8 à 127 caractères, nom de 15 caractères au plus ;
    **une seule affectation à la fois sur tout le serveur**, qui expire au bout d'une heure, sans suivi.
16. Installation groupée : le redémarrage est **décoché** par défaut ; plusieurs disques sont admis avec un
    partitionnement personnalisé ; une vérification préalable existe.
17. Après un échec, seul un nouvel inventaire (ou une correction d'état) débloque l'appareil.
18. Annuler rend l'état précédent, pas toujours « Prêt à installer ».

### Systèmes et modèles

19. Pas de taille avant téléchargement (sauf Red Hat), pas de total occupé, pas d'octets pour les
    distributions, pas d'annulation d'un téléchargement.
20. Versions majeures seulement pour Alma, Rocky, Fedora et CentOS ; Windows proposé : Server d'évaluation
    2025 et 2022. arm64 existe.
21. L'actualisation automatique est désactivée par défaut, et une actualisation **peut retélécharger** une image
    Debian modifiée.
22. Proxmox exige le service PXE actif.
23. Images : états « en attente », « suppression en cours », « fichiers manquants » ; la suppression est
    asynchrone et aussi refusée pour un modèle, un transfert, le secours ou une opération.
24. ISO locale : un nom de fichier dans le dossier d'import (`/srv/http/media/inbox`), pas un chemin ;
    empreinte obligatoire pour Windows. Red Hat ne s'envoie pas depuis le navigateur.
25. Un modèle Windows n'a ni compte ni mot de passe. Les neuf familles ont des modèles, facultatifs hors Debian
    et Windows. Le dépôt Git des modèles est global, pas choisi à l'import.

### Réglages et comptes

26. Réseau : passerelle, DNS et confirmation pour le rôle serveur DHCP ; sous-réseau PXE et annonce proxy sont
    deux champs ; l'application n'est pas immédiate et redémarre la console.
27. « DNS » de la découverte : il ne fait que préremplir les adresses fixes.
28. Mises à jour : installation de PXE Tools à dessiner ; pas d'installation des paquets système ; redémarrage
    seulement s'il est requis et qu'aucune opération PXE n'est en cours.
29. Aucune sonde « réponse aux appareils » (TFTP, dnsmasq).
30. Certificat et clé séparés, ACME complet ; le changement de port est un essai à confirmer.
31. Pas de suppression de compte (désactivation) ; 18 droits, pas 7 ; droits de jeton limités à ceux de l'API.
32. Le journal des accès n'enregistre ni connexions ni échecs ; les jetons n'ont pas de « dernière
    utilisation ».
33. Le délai de déconnexion va de 1 à 480 minutes (480 par défaut).
34. Menu, recherche et boutons doivent suivre les droits du compte.
