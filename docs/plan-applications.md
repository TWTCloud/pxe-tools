# Plan : installer une application avec le système

Date : 27 décembre 2026. État du code lu au départ : `main` au commit `eac6c849`.

## Le besoin

Choisir une application en même temps que le système, comme le proposent les hébergeurs : on installe une
Debian, on coche Nextcloud, et l'application répond à son adresse quand tout est fini. La même action doit
pouvoir être demandée par l'API, pour qu'un portail ou un script s'en charge sans qu'une personne ouvre la
console.

Trois applications pour commencer : **Nextcloud** (fichiers, agendas), **Dolibarr** (devis, factures, clients)
et **DocuSeal** (faire signer un document). DocuSign n'est pas concerné : c'est un service en ligne payant, il ne
s'installe pas.

Ces installations sont fournies avec TWT Deploy.

## Ce qui existe, et ce qui manque

| Sujet | Aujourd'hui | À faire |
|---|---|---|
| Lancer Ansible après l'installation | Debian et Windows Server | Ubuntu, puis les systèmes RPM |
| Playbooks | Écrits par l'utilisateur, dans un dossier ou un dépôt Git | Des installations fournies, sans dépôt Git à préparer |
| Nombre par machine | Un seul rôle par modèle et par machine | Plusieurs applications sur la même machine |
| Inventaire | À écrire à la main pour une machine installée | Créé par TWT Deploy pour une application |
| Suivi | Un journal Ansible | Étapes lisibles, adresse finale, version, contrôle que l'application répond |
| API | Lancer une installation Debian ; Ansible arrive au lot 4 de [plan-api.md](plan-api.md) | Lister, installer, suivre et mettre à jour une application |

## Ce que voit l'utilisateur

1. **Choisir.** L’étape **Applications** de l’assistant est facultative. Chaque application indique à quoi elle sert,
   les ressources conseillées en Go et les ressources insuffisantes connues grâce à l’inventaire.
2. **Régler.** Saisissez l’**Adresse de l’application** (`fichiers.exemple.fr`) et les informations du premier compte.
   Choisissez le mode d’accès. Les réglages propres à l’application et l’**Envoi des e-mails** sont dans des volets
   repliés qui s’ouvrent si un champ contient une erreur.
3. **Attendre.** Une barre avance selon les étapes réelles : machine, base de données, application, certificat,
   contrôle. Elle reste visible pendant une opération ou après une interruption.
4. **Ouvrir.** Suivez le lien de l’adresse, copiez-le ou utilisez **Ouvrir l’application**. L’encadré « Tout est prêt »
   indique quand le premier accès expire. **Afficher l’accès** permet de copier l’identifiant et le mot de passe.
5. **Suivre.** La fiche indique la version, l’état **En service** après une installation réussie et la dernière
   sauvegarde. Le menu **Actions** permet de sauvegarder, réinitialiser l’accès, restaurer ou retirer une application
   selon les droits et l’état.
6. **Mettre à jour.** La page **Applications** réunit les applications de tous les serveurs, avec leur version et la
   nouvelle version proposée. Chaque fiche montre les nouveautés, lance la mise à jour après confirmation et suit ses
   étapes. Aucune version ne s’installe sans cette demande.

### Versions d’une application

- **Version fixe.** Une version désigne des images par leur empreinte et des fichiers par la leur. TWT Deploy garde la
  fiche de chaque version installée : elle ne change plus, même si le catalogue évolue.
- **Catalogue.** Avec les paquets APT, TWT Deploy lit le catalogue du paquet `twt-deploy-ansible` publié, sans
  l’installer. La signature du dépôt et l’empreinte du paquet sont vérifiées avant toute lecture. Un catalogue refusé
  n’est pas utilisé et la console le signale. Avec Docker et RPM, le catalogue reste celui livré avec TWT Deploy.
- **Échec.** L’adresse reste fermée pendant la mise à jour. Si l’application ne répond pas, l’ancienne version et ses
  données sont remises. Rien n’est relancé sans demande.
- **Rester sur une version.** La fiche bloque les mises à jour de l’application, y compris par l’API, jusqu’à ce
  que ce choix soit levé.
- **Revenir à une version.** Si l’ancienne version sait lire les données actuelles, elles sont conservées. Sinon, la
  sauvegarde faite avant la mise à jour est restaurée : la fiche indique les données perdues et demande de saisir le nom
  de l’application.

Une application s'ajoute aussi plus tard, sur une machine déjà installée ou sur un serveur existant.

### Réglages de chaque application

| Application | Proposés au départ |
|---|---|
| Nextcloud | Espace par personne, agenda et contacts, envoi des e-mails |
| Dolibarr | Nom et pays de l'entreprise, modules à activer (clients, devis, factures, stock) |
| DocuSeal | Nom de l'entreprise, fuseau horaire, envoi des e-mails |
| TWT Status, TWT Cast | Adresse et compte d'administration ; le reste se règle dans l'application |

Chaque application **décrit ses champs dans un fichier** avec leur nom, leur type, leur valeur par défaut et le volet
auquel ils appartiennent. Le fichier indique aussi s’ils sont obligatoires ou secrets. La console et l’API lisent
cette description. Une nouvelle application, ou un nouveau champ comme une clé d'API
ou un robot Telegram, n'oblige donc pas à refaire un écran. Une valeur secrète s'écrit, mais ne se relit jamais.

Tout le reste se règle ensuite dans l'application elle-même.

## Comptes et mots de passe

**Un mot de passe différent à chaque installation, tiré au hasard et montré à la fin.** Jamais de mot de passe par
défaut, jamais d'envoi par e-mail.

- Il se copie après **Afficher l’accès**, dans l’encadré « Tout est prêt », pendant **24 heures au plus**. Il est chiffré
  en attendant, puis supprimé de TWT Deploy. L’encadré disparaît après la lecture ou à l’expiration.
- Ensuite, **Réinitialiser l'accès** en crée un nouveau, montré une seule fois. Les données ne changent pas.
- L'écran conseille de le changer à la première connexion.
- Il n'apparaît dans aucun journal, ni dans la ligne de commande d'un programme.
- **L'adresse n'ouvre au public qu'une fois le premier compte créé.** Sinon, le premier visiteur de `/setup` dans
  DocuSeal deviendrait administrateur. Dans Dolibarr, le compte `admin` / `admin` proposé par défaut n'est jamais
  utilisé et l'installateur est verrouillé.

| Application | Premier compte | Réinitialiser | Connexion par un fournisseur OpenID Connect |
|---|---|---|---|
| Nextcloud | `occ user:add --password-from-env` | `occ user:resetpassword` | Oui, par une application Nextcloud |
| Dolibarr | `DOLI_ADMIN_LOGIN`, `DOLI_ADMIN_PASSWORD_FILE` | À essayer | Oui depuis la version 18, avec des retours mitigés : à essayer |
| DocuSeal | Aucune variable prévue : la page `/setup` crée le premier compte | À essayer | Non dans la version libre |

Une demande peut fournir un fournisseur OpenID Connect. La personne n'a alors aucun mot de passe de plus, quand
l'application le permet.

### TWT Status et TWT Cast

Les deux applications sont au catalogue avec leurs dernières versions publiées. Aucune version Test n'y entre.

| Application | Version proposée | Version précédente | Architectures |
|---|---|---|---|
| TWT Status | 1.5.0 | 1.4.0 | AMD64 et ARM64 |
| TWT Cast | 0.9.0-beta1 | 0.8.3-beta1 | AMD64 |

- TWT Status 1.5.0 n'a pas de réinitialisation locale du mot de passe. **Réinitialiser l'accès** est refusé, le mot de
  passe en place reste valable et la récupération passe par l'e-mail du compte. L'adaptateur est prêt pour la commande
  locale de la version suivante.
- TWT Cast ne publie pas encore d'image ARM64 hors du canal Test. L'installation est refusée sur une cible ARM64 avant
  toute modification.

### TWT SMS

TWT SMS reste réservé à un usage interne, hors du catalogue TWT Deploy.

## Installation sur la machine

- **Docker et Compose des dépôts de la distribution.** Debian 13 utilise `docker-compose`.
  Ubuntu 24.04 et 26.04 ainsi que Fedora 43 à 45 utilisent `docker compose`.
  Sur Fedora, les paquets `moby-engine`, `docker-cli` et `docker-compose` viennent des dépôts Fedora.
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

Dans ce dépôt, sous `modules/applications/`. Le paquet facultatif `twt-deploy-ansible` et l’image Docker
installent ces fichiers dans `/usr/share/pxe-tools/applications`. L’utilisateur n’a aucun dépôt Git à créer.

Le serveur vérifie ces fichiers avec les empreintes intégrées au binaire. Ils sont dispensés d’approbation des
sources. Un playbook personnel reste soumis à cette approbation et passe en premier lorsque les deux sont prévus
sur la même machine.

## Par l'API

L'API reprend les contrôles de la console, comme décidé dans [plan-api.md](plan-api.md).

| Méthode et chemin | Rôle | Droit |
|---|---|---|
| `GET /api/v1/applications` | Applications proposées, version, champs demandés, taille conseillée | `applications.read` |
| `POST /api/v1/application-installs` | Installer sur une machine ou un serveur connu | `applications.write` |
| `GET /api/v1/application-installs/{id}` | Étape, adresse, version, raison d'un échec | `applications.read` |
| `POST /api/v1/application-installs/{id}/update` | Mettre à jour | `applications.write` |
| `POST /api/v1/application-installs/{id}/backup` | Sauvegarder | `applications.write` |
| `POST /api/v1/application-installs/{id}/initial-access` | Lire une seule fois l'identifiant et le mot de passe du départ | `applications.access` |
| `POST /api/v1/application-installs/{id}/reset-access` | Créer un nouveau mot de passe, rendu une seule fois | `applications.access` |

- `Idempotency-Key` est obligatoire : une demande envoyée deux fois n'installe qu'une fois.
- **Seules ces deux dernières routes rendent un secret**, avec un droit à part et une trace dans le journal des accès. C'est
  une exception assumée à la règle de [plan-api.md](plan-api.md) : sans elle, un portail ne pourrait pas remettre l'accès
  à son client.
- Retirer une application et restaurer une sauvegarde restent dans la console : ces actions détruisent des données.
- Un droit nouveau n'est jamais donné à un jeton déjà émis.

## Essais

| Quoi | Où |
|---|---|
| Installation, deuxième exécution sans changement, sauvegarde, restauration, mise à jour depuis la version précédente | CI GitHub, en `amd64` et `arm64`, à chaque changement |
| Page de connexion atteinte, premier compte utilisable, accès réinitialisé, `/setup` et installateurs fermés, aucun mot de passe dans les journaux | CI GitHub |
| Debian installée par le réseau, puis les trois applications sur la même machine | Une vraie machine virtuelle, une fois avant la publication |
| Même demande par l'API, envoyée deux fois | CI GitHub, puis la même machine virtuelle |

## Lots

| Lot | Contenu | Dépend de | État |
|---|---|---|---|
| 1. Installations | Les trois applications et leur façade web, avec sauvegarde, restauration et mise à jour. Sans paquet ni écran. | aucune | Codé, à essayer |
| 2. Moteur | Plusieurs applications par machine, inventaire créé par TWT Deploy, description des réglages, suivi par étapes, paquet facultatif | 1 | Codé, à essayer |
| 3. API | Les routes ci-dessus, sur une machine installée ou un serveur existant | 2, et le lot 4 de [plan-api.md](plan-api.md) | Codé, à essayer |
| 4. Console | Étape « Applications », suivi, remise d’accès et maintenance sur les fiches | 2, 3 | Codé, à essayer |
| 5. Autres systèmes | Ansible après Ubuntu et les systèmes RPM, applications sur Ubuntu 24.04 et 26.04 et Fedora 43 à 45 | 2 | Codé, à essayer |
| 6. Machine créée sur demande | Copie d'un modèle de machine virtuelle, puis installation de l'application | 3, et le raccordement à un hyperviseur | À faire |

**Le lot 1 peut commencer avant la fin de la nouvelle console.**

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
