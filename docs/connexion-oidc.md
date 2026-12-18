# Connexion par un fournisseur OpenID Connect

La console peut confier la connexion à un fournisseur OpenID Connect :
Keycloak, Authentik, Authelia, Cloudflare Access ou tout fournisseur conforme.
La page **Connexion** affiche alors un bouton « Se connecter avec … » par
fournisseur. La vérification du retour (`state`, `nonce`, PKCE, audience,
signature) est faite par la bibliothèque [one-auth](https://crates.io/crates/one-auth),
dont PXE Tools reprend les noms de réglages.

Une connexion réussie ouvre la session habituelle de la console : même cookie,
même durée, mêmes règles d’inactivité. **Se déconnecter** ferme la session
PXE Tools seulement ; la session chez le fournisseur reste ouverte.

## Prérequis réseau

- La console doit joindre le fournisseur en HTTPS : document de découverte,
  clés de signature et échange du code. Le certificat du fournisseur doit être
  reconnu par les autorités de certification du système (paquet
  `ca-certificates`). Ajoutez-y votre autorité interne si le fournisseur
  utilise un certificat privé.
- Le HTTP en clair n’est accepté que pour un fournisseur sur la machine même
  (`localhost`, `127.0.0.0/8`, `[::1]`), pour les essais.
- La console ne suit aucune redirection et abandonne une réponse après
  10 secondes.
- Les navigateurs doivent joindre la console et le fournisseur.

## Adresse de retour

Déclarez chez le fournisseur l’adresse de retour suivante, construite avec
l’adresse de la console telle que les navigateurs la saisissent :

```text
https://pxe.example.com/login/oidc/<nom>/callback
```

`<nom>` est le nom du fournisseur dans `AUTH_OIDC_PROVIDERS`. Ajoutez le port
s’il n’est pas 443. Si la console est ouverte sous plusieurs adresses (nom DNS
et adresse IP, par exemple), déclarez chacune. Derrière un proxy inverse,
l’adresse vient de `X-Forwarded-Host`, à condition que le proxy figure dans
`AUTHENTIK_TRUSTED_PROXY_CIDRS` (voir le
[guide d’installation native](native-preparation.md#proxy-inverse)).

## Réglages

| Variable | Rôle |
| --- | --- |
| `AUTH_OIDC_PROVIDERS` | Noms des fournisseurs, séparés par des virgules : 1 à 32 caractères parmi `a-z`, `0-9` et `-`. |
| `AUTH_OIDC_<NOM>_ISSUER` | Émetteur, tel que l’annonce la découverte du fournisseur. |
| `AUTH_OIDC_<NOM>_CLIENT_ID` | Identifiant du client déclaré chez le fournisseur. |
| `AUTH_OIDC_<NOM>_CLIENT_SECRET_FILE` | Fichier contenant le secret du client. À préférer à `AUTH_OIDC_<NOM>_CLIENT_SECRET`. |
| `AUTH_OIDC_<NOM>_LABEL` | Texte du bouton ; le nom par défaut. |
| `AUTH_OIDC_<NOM>_SCOPES` | Portées demandées en plus d’`openid` ; `openid,email` par défaut. |
| `AUTH_LOCAL_ENABLED` | `true` par défaut. `false` réserve la connexion par mot de passe aux comptes de secours. |

Dans les noms de variables, `<NOM>` s’écrit en majuscules, les `-` devenant
des `_` : `mon-sso` donne `AUTH_OIDC_MON_SSO_ISSUER`. Des réglages invalides
désactivent la connexion par fournisseur et réservent le mot de passe aux
comptes de secours ; la page de connexion le signale et le journal du service
en donne la raison.

Le mode proxy Authentik (`AUTH_MODE=authentik`) et la connexion OIDC ne se
combinent pas : en mode proxy, les adresses `/login/oidc/…` sont refusées.

### Installation native

La console tourne dans `pxe-tools-pxe-http.service`, sous l’utilisateur
`www-data`. Enregistrez le secret puis ajoutez les réglages par un override :

```sh
sudo install -o root -g www-data -m 0640 /dev/null /etc/pxe-tools/oidc-keycloak.secret
sudoedit /etc/pxe-tools/oidc-keycloak.secret
sudo systemctl edit pxe-tools-pxe-http.service
```

```ini
[Service]
Environment="AUTH_OIDC_PROVIDERS=keycloak"
Environment="AUTH_OIDC_KEYCLOAK_ISSUER=https://sso.example.com/realms/main"
Environment="AUTH_OIDC_KEYCLOAK_CLIENT_ID=pxe-tools"
Environment="AUTH_OIDC_KEYCLOAK_CLIENT_SECRET_FILE=/etc/pxe-tools/oidc-keycloak.secret"
Environment="AUTH_OIDC_KEYCLOAK_LABEL=Keycloak"
```

Puis `sudo systemctl restart pxe-tools-pxe-http.service`. Le journal
(`journalctl -u pxe-tools-pxe-http.service`) indique les réglages refusés et
les connexions refusées, sans secret.

### Docker

Passez les mêmes variables au conteneur (`--env` ou `environment:` de
Compose), et le secret par un fichier monté en lecture seule, par exemple un
secret Compose sous `/run/secrets/`.

## Exemples par fournisseur

Seul Keycloak a été essayé avec PXE Tools. Pour les autres, reprenez
l’émetteur exact affiché par le fournisseur : il doit être identique au champ
`issuer` de son document de découverte, à la barre oblique finale près.

- **Keycloak** (essayé avec 26.8.3) : client OpenID Connect confidentiel,
  « Standard flow » activé, PKCE `S256`, adresse de retour déclarée.
  Émetteur : `https://sso.example.com/realms/<realm>`.
- **Authentik** : fournisseur « OAuth2/OpenID », client confidentiel, adresse
  de retour en correspondance stricte. Émetteur :
  `https://authentik.example.com/application/o/<slug>/`.
- **Authelia** : client dans `identity_providers.oidc.clients`, avec
  `redirect_uris`, `scopes: [openid, email]`, `require_pkce: true`,
  `pkce_challenge_method: S256` et `token_endpoint_auth_method: client_secret_basic`.
  Émetteur : l’adresse d’Authelia, par exemple `https://auth.example.com`.
- **Cloudflare Access** : application « SaaS » en OIDC, avec l’adresse de
  retour. Reprenez l’émetteur, l’identifiant et le secret du client affichés
  par le tableau de bord.

## Comptes

Une personne est reconnue par l’émetteur et l’identifiant que le fournisseur
lui attribue (`iss`, `sub`), jamais par son adresse e-mail. Les droits restent
ceux de **Comptes et droits** : les groupes du fournisseur ne sont pas encore
lus.

- **Première connexion d’une personne inconnue** : la console la refuse et lui
  affiche un code de liaison, valable 24 heures. Elle le transmet à un
  administrateur, qui le saisit dans **Comptes et droits**, à la création du
  compte (le mot de passe devient alors facultatif) ou en modifiant un compte
  existant. La personne se reconnecte ensuite. Le code ne dit pas qui l’a
  obtenu : recevez-le par un canal où vous savez qui vous écrit, surtout avec un
  fournisseur ouvert à tous (GitHub, Google).
- **Lier son propre compte** : dans **Mon profil**, saisissez votre mot de passe
  puis **Lier mon compte …**. La liaison est abandonnée si vous vous
  déconnectez avant le retour du fournisseur. Aucune liaison n’est faite
  d’après l’adresse e-mail. Quand `AUTH_LOCAL_ENABLED=false`, seuls les comptes
  de secours peuvent encore se servir de leur mot de passe : les autres
  passent par le code de liaison.
- **Délier** : dans **Comptes et droits**, modifiez le compte et cochez
  l’identité à délier. Les sessions du compte sont fermées.
- Un compte sans mot de passe PXE Tools n’a pas de changement de mot de passe
  dans **Mon profil**.

## Compte de secours

Un compte de secours est un administrateur actif, avec un mot de passe et sans
identité liée. La console en garde toujours au moins un : elle refuse de lier,
de désactiver ou de rétrograder le dernier. Il se connecte par mot de passe même
quand le fournisseur est arrêté ou quand `AUTH_LOCAL_ENABLED=false`. Conservez
son mot de passe hors du fournisseur.

Passer `AUTH_LOCAL_ENABLED` à `false` ne ferme pas les sessions déjà ouvertes
par mot de passe : elles durent jusqu’à leur expiration. Pour les fermer plus
tôt, désactivez puis réactivez les comptes concernés ; leurs jetons d’API sont
alors révoqués.

Le document de découverte reste en mémoire 24 heures : quand le fournisseur
est arrêté, le bouton de connexion mène encore vers lui et l’erreur apparaît
chez lui.

## Passer du mode proxy Authentik à OIDC

Les comptes `sso:` du mode proxy ne servent pas à la connexion OIDC : chaque
personne reçoit un compte local, lié à son identité par un code, et ses droits
sont repris dans **Comptes et droits**. Le compte administrateur local créé à
la configuration initiale devient le compte de secours ; vérifiez que son mot
de passe est connu avant de commencer.

1. Chez le fournisseur, créez le client OpenID Connect avec l’adresse de retour.
2. Retirez du proxy l’authentification déléguée devant la console : il relaie
   les requêtes sans en-tête d’identité.
3. Remplacez `AUTH_MODE=authentik` par les variables `AUTH_OIDC_*`.
   Gardez `AUTHENTIK_TRUSTED_PROXY_CIDRS` si un proxy inverse reste devant la
   console.
4. Redémarrez la console et connectez-vous avec le compte de secours.
5. Demandez à chaque personne de se connecter avec le fournisseur, puis créez
   son compte avec le code reçu.

Pour revenir au mode proxy, rétablissez `AUTH_MODE=authentik` et
l’authentification déléguée du proxy. Les identités liées restent en base,
sans effet.
