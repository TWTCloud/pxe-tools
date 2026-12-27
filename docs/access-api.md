# Comptes, droits et API

Dans la console, **Accès → Comptes et droits** permet à un administrateur de créer des comptes, leur attribuer des permissions et les désactiver. Un compte personnalisé reçoit les droits cochés. Le statut d’administrateur donne accès à l’ensemble de la console. La dernière personne disposant de ce statut reste active. Les comptes locaux préexistants deviennent administrateurs lors de la première migration. Le journal de cette page retrace les modifications de comptes et de jetons.

Les droits s’appliquent à l’instance PXE entière. La consultation et les mutations sont indépendantes. Par exemple, un compte d’inventaire peut recevoir `devices.read`, alors qu’un opérateur peut aussi recevoir `devices.power`. La programmation d’une installation peut repartitionner des disques. Les commandes d’effacement et les diagnostics en écriture ont leur propre autorisation. L’activation réseau, TLS, l’administration des comptes et la relance générique des tâches sont réservées aux administrateurs.

En mode Authentik, un administrateur connecté via le proxy de confiance peut activer la gestion des comptes depuis **Comptes et droits**. Son identité devient le premier administrateur. Ajoutez ensuite chaque identité Authentik autorisée en reprenant exactement son identifiant. L’accès hérité du proxy s’applique jusqu’à cette activation.

Avec un fournisseur OpenID Connect (Keycloak, Authentik, Authelia, Cloudflare Access), chaque personne se connecte à un compte local lié à son identité. Une personne inconnue reçoit un code de liaison qu’un administrateur saisit dans **Comptes et droits** ; un administrateur avec mot de passe et sans identité liée reste toujours disponible comme compte de secours. Voir le [guide de connexion OpenID Connect](connexion-oidc.md).

La désactivation d’un compte local ou la réinitialisation de son mot de passe invalide ses sessions et révoque ses jetons. La désactivation d’un compte Authentik bloque son accès à la console et révoque également ses jetons. Les retraits de droits restreignent immédiatement les jetons déjà délivrés. Pour revenir à une version antérieure de PXE Tools, restaurez d’abord une sauvegarde antérieure à la mise à niveau, y compris la configuration Authentik.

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
| `GET /api/v1/openapi.json` | tout jeton valide |

`openapi.json` décrit chaque adresse, ses droits, ses champs et ses erreurs au format OpenAPI 3.1. Donnez-le à un générateur de client ou à un outil d’essai. Le même fichier est lisible dans [le dépôt](../server/src/web/api/openapi.json).

Les collections utilisent `?page=1` avec 100 entrées par page et renvoient `items`, `page` et `next_page`. L’ajout d’un appareil attend un objet contenant `mac` et, éventuellement, `hostname`. Il renvoie `201` et l’identifiant de l’appareil. Les commandes d’alimentation, d’inventaire et d’annulation attendent un objet vide `{}`. Les commandes d’alimentation ou d’inventaire renvoient `202` à l’acceptation. La réalisation de l’opération dépend de l’état de l’appareil.

Un jeton absent, expiré ou révoqué renvoie `401`. Un jeton valide dont les droits sont insuffisants renvoie `403` avec le droit attendu dans `scope`. Les autres refus renvoient `error`, un code stable, et selon le cas `message`, une phrase en français, et `field`, le champ en cause. Une réponse peut gagner de nouveaux champs : ignorez ceux que vous ne connaissez pas.

Chaque ajout, commande, lancement ou annulation figure dans le journal des accès, avec le compte et le jeton.

Un jeton émis avant une mise à jour garde ses droits : pour lui en ajouter, renouvelez-le ou créez-en un autre.

## Installer une machine par l’API

**Une installation efface le disque choisi.** L’API applique les mêmes contrôles que la console. Elle installe Debian à partir d’un modèle guidé qui contient un mot de passe ou une clé SSH et n’autorise pas la connexion de `root`. Les autres systèmes se lancent depuis la console.

Il faut un appareil déjà inventorié et un jeton avec `deployments.write` et `activity.read` : le suivi demande les deux. Pour un programme, prenez le jeton d’un [compte de service](#comptes-de-service). Dans les exemples, `$PXE` contient l’adresse de la console et `$JETON` le secret. Si le certificat vient de l’autorité locale de PXE Tools, donnez cette autorité à `curl` avec `--cacert` ; ne coupez pas la vérification.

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
- `failed` : `failure` donne l’étape, la raison, ce que l’appareil a signalé (`reported`) et si le disque a déjà été effacé (`disk_erased`). `ansible_failed` indique que le système est installé mais que le playbook a échoué ;
- `cancelled` : annulée avant de commencer ;
- `closed` : suivi clôturé à la main dans la console, résultat inconnu.

Avant cela, `pending` attend l’appareil et `running` indique qu’il a commencé.

### 4. Annuler avant le début

```bash
curl -sS -X POST "$PXE/api/v1/deployments/42/cancel" \
  -H "Authorization: Bearer $JETON" -H "Content-Type: application/json" -d '{}'
```

Une installation commencée n’est plus annulable : la réponse est `409 not_cancellable`. Une réinstallation lancée depuis la console, qui efface d’abord les disques, s’annule seulement depuis la console.
