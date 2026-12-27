# Plan : installer une application avec le système

Date : 27 décembre 2026. État du code lu : `main` au commit `eac6c849`. Rien n'est encore codé.

## Le besoin

Choisir une application en même temps que le système, comme le proposent les hébergeurs : on installe une
Debian, on coche Nextcloud, et l'application répond à son adresse quand tout est fini. La même action doit
pouvoir être demandée par l'API, pour qu'un portail ou un script s'en charge sans qu'une personne ouvre la
console.

Trois applications pour commencer : **Nextcloud** (fichiers, agendas), **Dolibarr** (devis, factures, clients)
et **DocuSeal** (faire signer un document). DocuSign n'est pas concerné : c'est un service en ligne payant, il ne
s'installe pas.

Ces installations sont fournies à tous, gratuitement, avec PXE Tools.

## Ce qui existe, et ce qui manque

| Sujet | Aujourd'hui | À faire |
|---|---|---|
| Lancer Ansible après l'installation | Debian et Windows Server | Ubuntu, puis les systèmes RPM |
| Playbooks | Écrits par l'utilisateur, dans un dossier ou un dépôt Git | Des installations fournies, sans dépôt Git à préparer |
| Nombre par machine | Un seul rôle par modèle et par machine | Plusieurs applications sur la même machine |
| Inventaire | À écrire à la main pour une machine installée | Créé par PXE Tools pour une application |
| Suivi | Un journal Ansible | Étapes lisibles, adresse finale, version, contrôle que l'application répond |
| API | Lancer une installation Debian ; Ansible arrive au lot 4 de [plan-api.md](plan-api.md) | Lister, installer, suivre et mettre à jour une application |

## Ce que voit l'utilisateur

1. Dans l'assistant d'installation, une étape **Applications**, facultative. Elle propose les applications, avec
   la mémoire et le disque conseillés pour chacune.
2. Pour chaque application cochée : son adresse (`fichiers.exemple.fr`), l'e-mail et le nom de la première
   personne, la langue.
3. L'installation se suit comme les autres. À la fin, un lien ouvre l'application.
4. La fiche de la machine liste ses applications : version, état, dernière sauvegarde, boutons **Mettre à jour**
   et **Sauvegarder**.

Une application s'ajoute aussi plus tard, sur une machine déjà installée ou sur un serveur existant.

## Comptes et mots de passe

**Aucun mot de passe par défaut, et aucun mot de passe demandé dans l'assistant.** La personne donne son e-mail,
puis choisit son mot de passe dans l'application elle-même, par un lien personnel à usage unique.

Pourquoi : un mot de passe saisi dans un portail traverserait le portail, PXE Tools, Ansible et leurs journaux. Un
mot de passe par défaut envoyé par e-mail y reste souvent pour toujours.

| Application | Premier compte | Lien pour choisir le mot de passe | Connexion par un fournisseur OpenID Connect |
|---|---|---|---|
| Nextcloud | `occ user:add --generate-password --email` | Prévu : message de bienvenue, ou `occ user:welcome --reset-password` | Oui, par une application Nextcloud |
| Dolibarr | Variables `DOLI_ADMIN_LOGIN` et `DOLI_ADMIN_PASSWORD_FILE`, avec un mot de passe tiré au hasard | Fonction « mot de passe oublié », à essayer | Oui depuis la version 18, avec des retours mitigés : à essayer |
| DocuSeal | Aucune variable prévue : la page `/setup` crée le premier compte | Fonction « mot de passe oublié », présente dans le code, à essayer | Non dans la version libre |

Règles :

- Le mot de passe provisoire est tiré au hasard **sur la machine**. Il n'est ni renvoyé par l'API, ni écrit dans un
  journal, ni gardé par PXE Tools.
- **L'adresse n'ouvre au public qu'une fois le premier compte créé.** Sinon, le premier visiteur de `/setup` dans
  DocuSeal deviendrait administrateur. Dans Dolibarr, le compte `admin` / `admin` proposé par défaut n'est jamais
  utilisé et l'installateur est verrouillé.
- L'envoi du lien demande un serveur d'e-mails, réglé une fois dans PXE Tools. Sans lui, la console montre **une
  seule fois** un mot de passe provisoire, à changer à la première connexion.
- Une demande peut fournir un fournisseur OpenID Connect. La personne n'a alors aucun mot de passe de plus, quand
  l'application le permet.

## Installation sur la machine

- **Images officielles** de chaque projet, à version fixée et vérifiée par empreinte. Pas de version `latest`.
- **Un dossier et une base de données par application.** Retirer l'une ne touche pas les autres.
- **Un seul serveur web en façade**, qui reçoit les adresses et gère les certificats. Trois cas : certificat public
  automatique, machine placée derrière un serveur web existant, ou réseau local.
- **Relancer ne casse rien.** Une deuxième exécution ne change ni les comptes, ni les données, ni les secrets.
- **Mise à jour** : sauvegarde, nouvelle version, contrôle que l'application répond, retour à la version précédente
  avec ses données si le contrôle échoue. Nextcloud ne saute jamais une version majeure.
- **Sauvegarde** : base et fichiers du même instant, dans un dossier choisi. Rien n'est supprimé par défaut.
- **Restauration** : sur la même machine ou sur une machine neuve. Une application n'entre dans la liste qu'après une
  restauration complète réussie.
- **Retrait** : demande une confirmation dans la console. Les données restent, sauf choix contraire explicite.

DocuSeal garde sa mention d'origine à l'écran : sa licence l'exige.

### Où vit le code

Dans ce dépôt, sous `modules/applications/`, livré par un paquet facultatif `pxe-tools-applications` qui dépend de
`pxe-tools-ansible`. L'utilisateur n'a aucun dépôt Git à créer.

Ces fichiers sont signés avec le reste du logiciel. Ils n'ont donc pas à passer par l'approbation des sources, qui
reste entière pour les playbooks de l'utilisateur. Un playbook personnel et des applications fournies peuvent se
suivre sur la même machine : le playbook personnel passe en premier.

## Par l'API

L'API reprend les contrôles de la console, comme décidé dans [plan-api.md](plan-api.md).

| Méthode et chemin | Rôle | Droit |
|---|---|---|
| `GET /api/v1/applications` | Applications proposées, version, champs demandés, taille conseillée | `applications.read` |
| `POST /api/v1/application-installs` | Installer sur une machine ou un serveur connu | `applications.write` |
| `GET /api/v1/application-installs/{id}` | Étape, adresse, version, raison d'un échec | `applications.read` |
| `POST /api/v1/application-installs/{id}/update` | Mettre à jour | `applications.write` |
| `POST /api/v1/application-installs/{id}/backup` | Sauvegarder | `applications.write` |
| `POST /api/v1/application-installs/{id}/access-link` | Envoyer un nouveau lien à la personne prévue | `applications.write` |

- `Idempotency-Key` est obligatoire : une demande envoyée deux fois n'installe qu'une fois.
- La réponse ne contient jamais de mot de passe ni de lien d'accès.
- Retirer une application et restaurer une sauvegarde restent dans la console : ces actions détruisent des données.
- Un droit nouveau n'est jamais donné à un jeton déjà émis.

## Essais

| Quoi | Où |
|---|---|
| Installation, deuxième exécution sans changement, sauvegarde, restauration, mise à jour depuis la version précédente | CI GitHub, en `amd64` et `arm64`, à chaque changement |
| Page de connexion atteinte, premier compte utilisable, `/setup` et installateurs fermés | CI GitHub |
| Debian installée par le réseau, puis les trois applications sur la même machine | Une vraie machine virtuelle, une fois avant la publication |
| Même demande par l'API, envoyée deux fois | CI GitHub, puis la même machine virtuelle |

## Lots

| Lot | Contenu | Dépend de |
|---|---|---|
| 1. Installations | Les trois applications et leur façade web, avec sauvegarde, restauration et mise à jour, essayées dans la CI. Sans paquet ni écran. | rien |
| 2. Moteur | Plusieurs applications par machine, inventaire créé par PXE Tools, suivi par étapes, paquet facultatif | 1, et la pile de la console |
| 3. API | Les routes ci-dessus, sur une machine installée ou un serveur existant | 2, et le lot 4 de [plan-api.md](plan-api.md) |
| 4. Console | Étape « Applications » de l'assistant, liste sur la fiche de la machine | 2 |
| 5. Autres systèmes | Ansible après Ubuntu, puis après les systèmes RPM | 2 |
| 6. Machine créée sur demande | Copie d'un modèle de machine virtuelle, puis installation de l'application | 3, et le raccordement à un hyperviseur |

Le lot 1 n'écrit que dans son dossier et sa CI. Il ne retarde pas la console.

## Hors périmètre

- Un magasin de dizaines d'applications. Chaque application ajoutée se suit à chaque nouvelle version.
- L'achat, la facturation et le choix des adresses : c'est le rôle du portail qui appelle l'API.
- La messagerie : héberger des boîtes aux lettres est un autre métier.

## Sources

- [Comptes Nextcloud en ligne de commande](https://docs.nextcloud.com/server/latest/admin_manual/occ_users.html)
- [Image officielle de Dolibarr](https://github.com/Dolibarr/dolibarr-docker),
  [connexion OpenID Connect](https://wiki.dolibarr.org/index.php/Authentication,_SSO_and_SSL)
- [DocuSeal](https://github.com/docusealco/docuseal), sa page `/setup` (`app/controllers/setup_controller.rb`) et ses
  [conditions ajoutées à l'AGPL](https://github.com/docusealco/docuseal/blob/master/LICENSE_ADDITIONAL_TERMS)
