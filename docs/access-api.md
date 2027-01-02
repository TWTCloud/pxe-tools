# Comptes, droits et API

Dans la console, **Accès → Comptes et droits** permet à un administrateur de créer des comptes, leur attribuer des permissions et les désactiver. Un compte personnalisé reçoit les droits cochés. Le statut d’administrateur donne accès à l’ensemble de la console. La dernière personne disposant de ce statut reste active. Les comptes locaux préexistants deviennent administrateurs lors de la première migration. Le journal de cette page retrace les modifications de comptes et de jetons.

Les droits s’appliquent à l’instance PXE entière. La consultation et les mutations sont indépendantes. Par exemple, un compte d’inventaire peut recevoir `devices.read`, alors qu’un opérateur peut aussi recevoir `devices.power`. La programmation d’une installation peut repartitionner des disques. Les commandes d’effacement et les diagnostics en écriture ont leur propre autorisation. L’activation réseau, TLS, l’administration des comptes et la relance générique des tâches sont réservées aux administrateurs.

En mode Authentik, un administrateur connecté via le proxy de confiance peut activer la gestion des comptes depuis **Comptes et droits**. Son identité devient le premier administrateur. Ajoutez ensuite chaque identité Authentik autorisée en reprenant exactement son identifiant. L’accès hérité du proxy s’applique jusqu’à cette activation.

Avec un fournisseur OpenID Connect (Keycloak, Authentik, Authelia, Cloudflare Access), chaque personne se connecte à un compte local lié à son identité. Une personne inconnue reçoit un code de liaison qu’un administrateur saisit dans **Comptes et droits** ; un administrateur avec mot de passe et sans identité liée reste toujours disponible comme compte de secours. Voir le [guide de connexion OpenID Connect](connexion-oidc.md).

La désactivation d’un compte local ou la réinitialisation de son mot de passe invalide ses sessions et révoque ses jetons. La désactivation d’un compte Authentik bloque son accès à la console et révoque également ses jetons. Les retraits de droits restreignent immédiatement les jetons déjà délivrés. Une opération déjà acceptée n’est pas annulée : une installation ou un effacement en attente aura lieu au prochain démarrage de l’appareil. Une installation programmée peut être annulée depuis son suivi. Pour revenir à une version antérieure de TWT Deploy, restaurez d’abord une sauvegarde antérieure à la mise à niveau, y compris la configuration Authentik.

## Comptes de service

Le jeton d’une personne est révoqué quand son compte est désactivé. Pour qu’un programme ne s’arrête pas ce jour-là, donnez-lui un **compte de service** : il n’appartient à personne, utilise seulement l’API et ne peut jamais se connecter à la console. Il n’a ni mot de passe, ni identité liée, ni statut d’administrateur, et ne reçoit que des droits ouverts à l’API.

1. Dans **Comptes et droits**, un administrateur ajoute un compte de service avec les seuls droits utiles au programme.
2. Il lui crée un jeton. Le secret s’affiche une seule fois.
3. Le journal des accès nomme l’administrateur qui crée le jeton et le service qui le reçoit.

**Changer de jeton sans coupure** : créez un second jeton pour le même compte de service, mettez-le en place dans le programme, vérifiez, puis révoquez l’ancien. Les deux fonctionnent entre-temps. À l’inverse, une rotation remplace le secret aussitôt.

Désactiver un compte de service révoque ses jetons. S’il est réactivé, créez-lui un nouveau jeton.

## Profil

Ouvrez le menu portant votre identifiant, puis **Mon profil**. Un compte local peut modifier son mot de passe avec le mot de passe actuel. Le changement ferme les autres sessions de console et conserve les jetons déjà délivrés. Authentik gère le mot de passe et la session des comptes qui utilisent ce fournisseur. Avec un fournisseur OpenID Connect, **Lier mon compte …** associe le compte connecté à son identité chez ce fournisseur.

## Jetons

Dans le menu de profil, ouvrez **Mes jetons d’API**, puis choisissez un nom, une durée de 1 à 365 jours ou « sans expiration », et les droits d’API à attribuer. Les permissions proposées sont celles que possède le compte émetteur et que l’API prend en charge. Copiez le secret lors de l’émission. Le serveur conserve son empreinte SHA-256. Une rotation remplace le secret et peut modifier les droits du jeton tout en gardant sa date d’expiration. Une révocation invalide le secret pour les requêtes suivantes. Un administrateur peut révoquer les jetons de tous les comptes dans **Accès → Comptes et droits → Jetons de tous les comptes**.

## API JSON v1

Envoyez le secret dans l’en-tête `Authorization: Bearer <jeton>` sur la console HTTPS. Envoyez `Content-Type: application/json` pour les requêtes POST. L’API n’a pas besoin d’être joignable depuis Internet.

| Méthode et chemin | Droit requis |
| --- | --- |
| `GET /api/v1/devices` et `GET /api/v1/devices/{id}` | `devices.read` |
| `POST /api/v1/devices` | `devices.write` |
| `POST /api/v1/devices/{id}/actions/{reboot,shutdown,rediscover}` | `devices.power` |
| `GET /api/v1/devices/{id}/deployment-options` | `deployments.write` |
| `GET /api/v1/presets` et `GET /api/v1/presets/{id}` | `presets.read` |
| `POST /api/v1/deployments` | `deployments.write` |
| `GET /api/v1/deployments` et `GET /api/v1/deployments/{id}` | `activity.read` et `deployments.write` |
| `POST /api/v1/deployments/{id}/cancel` | `deployments.write` |
| `GET /api/v1/installations` et `GET /api/v1/installations/{id}` | `activity.read` |
| `GET /api/v1/jobs` et `GET /api/v1/jobs/{id}` | `jobs.read` |
| `GET /api/v1/images` et `GET /api/v1/images/{id}` | `images.read` |
| `POST /api/v1/devices/{id}/ansible/{redeploy,retry}` | `ansible.run` |
| `GET /api/v1/remote-hosts` et `GET /api/v1/remote-hosts/{id}` | `remote_hosts.read` |
| `POST /api/v1/remote-hosts` | `remote_hosts.write` |
| `POST /api/v1/remote-hosts/{id}/verify` et `POST /api/v1/remote-hosts/{id}/runs` | `remote_hosts.read` et `ansible.run` |
| `GET /api/v1/remote-hosts/{id}/runs` et `GET /api/v1/remote-hosts/{id}/runs/{run}` | `remote_hosts.read` |
| `GET /api/v1/applications` et `GET /api/v1/application-installs/{id}` | `applications.read` |
| `POST /api/v1/application-installs`, puis `POST /api/v1/application-installs/{id}/update` ou `/backup` | `applications.write` |
| `POST /api/v1/application-installs/{id}/initial-access` ou `/reset-access` | `applications.access` |
| `GET /api/v1/openapi.json` | tout jeton valide |

`openapi.json` décrit chaque adresse, ses droits, ses champs et ses erreurs au format OpenAPI 3.1. Donnez-le à un générateur de client ou à un outil d’essai. Le même fichier est lisible dans [le dépôt](../server/src/web/api/openapi.json).

Les collections utilisent `?page=1` avec 100 entrées par page et renvoient `items`, `page` et `next_page`. L’ajout d’un appareil attend un objet contenant `mac` et, éventuellement, `hostname`. Il renvoie `201` et l’identifiant de l’appareil. Les commandes d’alimentation, d’inventaire et d’annulation attendent un objet vide `{}`. Les commandes d’alimentation ou d’inventaire renvoient `202` à l’acceptation. La réalisation de l’opération dépend de l’état de l’appareil.

Un jeton absent, expiré ou révoqué renvoie `401`. Un jeton valide dont les droits sont insuffisants renvoie `403` avec le droit attendu dans `scope`. Les autres refus renvoient `error`, un code stable, et selon le cas `message`, une phrase en français, et `field`, le champ en cause. Une réponse peut gagner de nouveaux champs : ignorez ceux que vous ne connaissez pas.

Chaque ajout, commande, vérification, lancement ou annulation figure dans le journal des accès, avec le compte et le jeton. Une demande refusée, ou renvoyée avec la même clé, ne fait rien et n’y ajoute rien.

Un jeton émis avant une mise à jour garde ses droits : pour lui en ajouter, renouvelez-le ou créez-en un autre.

## Installer une machine par l’API

**Une installation efface le disque choisi.** L’API applique les mêmes contrôles que la console. Elle installe Debian à partir d’un modèle guidé qui contient un mot de passe ou une clé SSH et n’autorise pas la connexion de `root`. Les autres systèmes se lancent depuis la console.

Il faut un appareil déjà inventorié et un jeton avec `deployments.write` et `activity.read` : le suivi demande les deux. Pour un programme, prenez le jeton d’un [compte de service](#comptes-de-service). Dans les exemples, `$PXE` contient l’adresse de la console et `$JETON` le secret. Si le certificat vient de l’autorité locale de TWT Deploy, donnez cette autorité à `curl` avec `--cacert` ; ne coupez pas la vérification.

### 1. Choisir

```bash
curl -sS -H "Authorization: Bearer $JETON" "$PXE/api/v1/devices/7/deployment-options"
```

```json
{
  "device_id": 7,
  "ready": true,
  "blockers": [],
  "images": [{"id": 1, "distribution": "debian", "codename": "trixie", "version": "13.7.0"}],
  "presets": [{"id": 3, "name": "Serveur", "hostname_pattern": "srv-", "image_ids": [1]}],
  "disks": [{"path": "/dev/sda", "kind": "serial", "value": "DEMO-01", "size_bytes": 64000000000, "model": null}]
}
```

`presets` ne contient que les modèles guidés qui conviennent à cet appareil, avec leurs images. Tout est revérifié au lancement. Si `ready` vaut `false`, `blockers` donne les raisons.

### 2. Lancer

```bash
curl -sS -X POST "$PXE/api/v1/deployments" \
  -H "Authorization: Bearer $JETON" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: commande-2026-0001" \
  -d '{
    "device_id": 7,
    "preset_id": 3,
    "image_id": 1,
    "hostname": "srv-demo",
    "disk": {"path": "/dev/sda", "kind": "serial", "value": "DEMO-01"},
    "start_now": true,
    "confirm": "EFFACER"
  }'
```

```json
{"id": 42}
```

- `disk` reprend `path`, `kind` et `value` tels que les donne `deployment-options`. Si l’inventaire ne les confirme plus, la demande est refusée.
- `confirm` vaut `EFFACER`. Sans lui, rien n’est lancé.
- `start_now` demande le redémarrage de l’appareil. Sans lui, l’installation attend le prochain démarrage par le réseau.
- `Idempotency-Key` est obligatoire : une clé par installation voulue, de 1 à 128 caractères ASCII sans espace. Si la réponse se perd, renvoyez **la même demande avec la même clé** : vous recevez la même installation, avec le statut `200` et l’en-tête `Idempotency-Replayed: true`, même si elle est terminée ou annulée. Une demande refusée ne consomme pas sa clé.

| Statut et code | Que faire |
| --- | --- |
| `409 device_not_ready` | L’appareil est occupé ou pas prêt : lire `message` |
| `409 disk_not_found`, `disk_ambiguous`, `disk_changed` | Relire `deployment-options` et vérifier la machine avant de recommencer |
| `409 refused` | L’image ou le modèle ne convient plus, ou son playbook n’est pas approuvé : lire `message` et `field` |
| `422 confirmation_required` | Ajouter la confirmation |
| `422 preset_needs_password` | Choisir un modèle de la liste `presets`, ou lancer depuis la console |
| `422 idempotency_key_reused` | La clé a servi à une autre demande : en prendre une nouvelle |
| `422 invalid_request` | Corriger le champ indiqué |
| `400 idempotency_key_required`, `invalid_idempotency_key`, `invalid_json` | Corriger l’en-tête ou le JSON |
| `503` | Renvoyer la même demande avec la même clé |

### 3. Suivre et lire le résultat

```bash
curl -sS -H "Authorization: Bearer $JETON" "$PXE/api/v1/deployments/42"
```

```json
{
  "id": 42,
  "device_id": 7,
  "status": "running",
  "requested_by": "exploitation",
  "created_at": "2026-12-27T08:00:00Z",
  "ended_at": null,
  "last_signal_at": "2026-12-27T08:04:10Z",
  "can_cancel": false,
  "steps": [{"code": "partitioning_started", "label": "Installation du système d’exploitation", "state": "current", "at": "2026-12-27T08:03:02Z"}],
  "failure": null,
  "ansible_failed": false
}
```

Relisez cette adresse toutes les 30 secondes environ. L’installation est finie quand `status` vaut :

- `success` : le système est installé, et le playbook du modèle appliqué s’il en a un ;
- Pour le statut `failed`, `failure` donne l’étape, la raison et le message de l’appareil (`reported`).
  Le champ facultatif `partitioning_reported` indique si l’appareil a signalé le début de l’étape de
  partitionnement. Ce jalon peut précéder la première écriture. `disk_erased` vaut `true` uniquement
  si une opération d’effacement s’est terminée avec succès pour ce déploiement. `ansible_failed`
  indique que le système est installé et que le playbook a échoué.
- `cancelled` : annulée avant de commencer ;
- `closed` : suivi clôturé à la main dans la console, résultat inconnu.

Avant cela, `pending` attend l’appareil et `running` indique qu’il a commencé.

### 4. Annuler avant le début

```bash
curl -sS -X POST "$PXE/api/v1/deployments/42/cancel" \
  -H "Authorization: Bearer $JETON" -H "Content-Type: application/json" -d '{}'
```

Une installation commencée n’est plus annulable : la réponse est `409 not_cancellable`. Une réinstallation lancée depuis la console, qui efface d’abord les disques, s’annule seulement depuis la console.

## Configurer un serveur existant par l’API

TWT Deploy peut appliquer un playbook à un serveur qu’il n’a pas installé, appelé ici **serveur distant**. L’API ajoute le serveur, vérifie son identité, joue le playbook et donne le résultat.

**L’API ne joue que des playbooks approuvés.** Dans les réglages Ansible, un administrateur doit exiger l’approbation des sources, puis approuver le playbook. La console peut se passer de cette approbation, l’API non. Des sources approuvées demandent aussi un inventaire Ansible explicite, hors du dépôt (`ANSIBLE_INVENTORY`).

**Donnez `remote_hosts.write` avec prudence** : ce droit choisit les machines qui reçoivent les playbooks, donc les secrets que ces playbooks contiennent. Un programme qui rejoue seulement un playbook n’a besoin que de `remote_hosts.read` et `ansible.run`. Ces droits sont nouveaux : aucun compte et aucun jeton existant ne les a, sauf les administrateurs, qui peuvent les donner.

### 1. Ajouter le serveur avec son empreinte

Sur le serveur, lisez l’empreinte de sa clé SSH :

```bash
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

```bash
curl -sS -X POST "$PXE/api/v1/remote-hosts" \
  -H "Authorization: Bearer $JETON" \
  -H "Content-Type: application/json" \
  -d '{
    "name": "srv-distant",
    "address": "192.0.2.10",
    "playbook": "site",
    "fingerprint": "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
  }'
```

```json
{"id": 3}
```

- `fingerprint` est obligatoire. Si vous ne pouvez pas la connaître, envoyez à la place `"accept_first_contact": true` : TWT Deploy retient la première empreinte présentée, et rien ne prouve alors que le bon serveur répond.
- `port` vaut 22 par défaut. `account` reprend par défaut le compte technique des réglages Ansible. `root` est refusé.
- L’API n’accepte ni variables ni groupe Ansible. Un serveur qui en a besoin s’ajoute avec `sudo twt-deploy remote add`, puis se lance par l’API.
- Le nom est unique : renvoyer la même demande donne `409 duplicate_server`, sans rien changer.

### 2. Autoriser TWT Deploy, puis vérifier

`GET /api/v1/remote-hosts/3` donne `public_key`, la clé publique de TWT Deploy, la même pour tous les serveurs. Autorisez-la pour le compte de connexion, qui doit obtenir `sudo` sans mot de passe. Python 3 doit être installé. La commande locale `sudo twt-deploy remote prepare srv-distant` affiche une commande qui prépare le serveur.

```bash
curl -sS -X POST "$PXE/api/v1/remote-hosts/3/verify" \
  -H "Authorization: Bearer $JETON" -H "Content-Type: application/json" -d '{}'
```

La réponse donne l’identifiant d’une tâche, à suivre comme à l’étape 4. Le serveur est prêt quand son `state` vaut `ready`.

### 3. Jouer le playbook

```bash
curl -sS -X POST "$PXE/api/v1/remote-hosts/3/runs" \
  -H "Authorization: Bearer $JETON" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: configuration-2026-0001" \
  -d '{}'
```

```json
{"id": 58}
```

`Idempotency-Key` suit les mêmes règles que pour une installation : la même demande avec la même clé rend la même tâche, même terminée. Pour rejouer le playbook, prenez une nouvelle clé.

| Statut et code | Que faire |
| --- | --- |
| `409 approval_disabled` | Faire exiger l’approbation des sources par un administrateur |
| `409 playbook_not_approved`, `variables_not_approved` | Faire approuver le playbook ou les variables. Un playbook modifié depuis son approbation est refusé |
| `409 host_key_changed` | L’empreinte a changé : vérifier le serveur. Seul un administrateur le débloque, avec `sudo twt-deploy remote trust` |
| `409 server_not_verified` | Lancer la vérification |
| `409 server_busy` | Attendre la fin de la tâche en cours |
| `409 ansible_disabled` | Activer le module Ansible |

### 4. Lire le résultat

```bash
curl -sS -H "Authorization: Bearer $JETON" "$PXE/api/v1/remote-hosts/3/runs/58"
```

```json
{
  "id": 58,
  "type": "run",
  "status": "success",
  "message": "Provisionnement Ansible OK (srv-distant/site)",
  "requested_by": "exploitation",
  "created_at": "2026-12-27T10:00:00Z",
  "started_at": "2026-12-27T10:00:02Z",
  "ended_at": "2026-12-27T10:01:40Z"
}
```

`pending` attend son tour, ou le déverrouillage du coffre Ansible. `running` est en cours. `success` et `failed` sont définitifs. `message` donne la raison d’un échec. L’API ne donne ni la sortie d’Ansible ni les variables, qui peuvent contenir un secret : lisez le journal dans la console ou avec `sudo twt-deploy remote log`.

### Relancer Ansible sur une machine installée

`POST /api/v1/devices/{id}/ansible/redeploy` rejoue le playbook de la machine. `POST /api/v1/devices/{id}/ansible/retry` relance la phase Ansible en échec de sa dernière installation. Les deux attendent `{}` et une clé `Idempotency-Key`, et exigent la même approbation. La réponse donne `job_id` et `deployment_id` :

- pour `redeploy`, suivez `GET /api/v1/jobs/{job_id}`, avec le droit `jobs.read` ;
- pour `retry`, suivez `GET /api/v1/deployments/{deployment_id}`, avec les droits du suivi d’une installation. L’installation doit avoir été programmée avec des sources approuvées.

## Installer une application par l’API

Installez le paquet facultatif `pxe-tools-applications` correspondant à votre version de TWT Deploy et activez le module Ansible système. Le playbook installe Docker et Compose depuis les dépôts de la cible, sur Debian 13, Ubuntu 24.04 ou 26.04, et Fedora 43 à 45. Sur Fedora, retirez `podman-docker` avant de demander une installation.

La machine doit avoir été installée par TWT Deploy avec son accès Ansible ou déclarée comme serveur distant et vérifiée. Le catalogue et les playbooks fournis sont vérifiés par TWT Deploy. Leurs champs et leurs tailles conseillées sont accessibles par `GET /api/v1/applications`.

Envoyez `POST /api/v1/application-installs` avec un seul identifiant de cible parmi `device_id` et `remote_host_id`, l’identifiant catalogue `application`, les `settings`, et la `facade`. Vous pouvez choisir une `version` du catalogue. Les modes de façade et les prérequis sont décrits dans le [guide du module](../modules/applications/README.md#choisir-la-façade).

```json
{
  "remote_host_id": 3,
  "application": "nextcloud",
  "facade": {"mode": "behind"},
  "settings": {
    "hostname": "fichiers.example.test",
    "admin_login": "gestionnaire",
    "admin_name": "Compte de gestion",
    "admin_email": "gestionnaire@example.test"
  }
}
```

`Idempotency-Key` est obligatoire pour l’installation, la mise à jour, la sauvegarde et la réinitialisation de l’accès. Renvoyez la même demande avec la même clé, y compris après un redémarrage ou un changement de jeton du même compte. Une clé utilisée pour une demande différente donne `422 idempotency_key_reused`. Une demande refusée peut être corrigée avec la même clé.

L’installation renvoie `201` avec `id`. Suivez `GET /api/v1/application-installs/{id}` pour connaître l’adresse, la version, l’opération, l’étape et la raison d’un éventuel échec. Les états sont `pending`, `running`, `success`, `failed` et `interrupted`. Une installation, une mise à jour ou une sauvegarde déjà enregistrée renvoie le même identifiant avec `200` et `Idempotency-Replayed: true`.

`update` et `backup` renvoient `202` après programmation. Pour la mise à jour, envoyez `{}` pour demander la version courante du catalogue ou indiquez `version`. Une application que la console fait rester sur sa version refuse la mise à jour : `409 application_version_kept`. Pour la sauvegarde, envoyez `{}`. Après succès, `last_backup` indique le chemin de l’archive privée sur la cible.

- Pour l’accès initial, attendez que `initial_access_available` soit vrai, puis envoyez `{}` à `initial-access`.
- Pour réinitialiser, envoyez `{}` à `reset-access` avec une nouvelle clé. Tant que vous recevez `202`, renvoyez cette même demande avec cette clé. Après succès, le premier retrait reçoit `200`. En cas de coupure pendant l’exécution, vérifiez l’état et la cible avant de demander une nouvelle réinitialisation.

Ces deux retraits renvoient `login` et `password` une seule fois, au plus tard dans les 24 heures, avec `Cache-Control: no-store`. Le journal des accès trace la remise. Si le secret a expiré, a déjà été remis ou si l’opération a échoué, la réponse est `409 access_unavailable`. Changez le mot de passe à la première connexion.
