# Plan : piloter TWT Deploy par l'API

Date : 27 décembre 2026. État du code lu : `main` au commit `e35c0db1`.

## Le besoin

Un script ou un autre service doit pouvoir lancer une installation, la suivre et lire son résultat, puis
appliquer une configuration Ansible, sans passer par la console. L'usage vise d'abord les administrateurs.
Ni la console ni l'API n'ont à être exposées sur Internet.

Règle de départ : **l'API reprend les contrôles et les refus de la console**. Elle appelle les mêmes fonctions,
avec un compte réduit aux droits du jeton. Une règle recopiée finirait par diverger.

## Ce que l'API couvre

« Existe » : dans `main`. « Lot n » : à faire. « Exclu » : volontairement absent, avec la raison.

| Action de la console | API v1 |
|---|---|
| Lister et lire les appareils | Existe |
| Ajouter un appareil | Existe |
| Redémarrer, arrêter, refaire l'inventaire | Existe |
| Lister et lire les installations, les tâches et les images | Existe |
| Lister et lire les modèles, sans secret | Existe |
| Savoir ce qu'un appareil peut recevoir : blocages, images, modèles, disques | Existe |
| Installer Debian à partir d'un modèle guidé | Existe |
| Suivre une installation : étapes, fin, raison d'un échec | Existe |
| Annuler une installation qui n'a pas commencé | Existe |
| Créer un compte de service et ses jetons | Existe dans la console. Exclu de l'API : un jeton ne doit pas pouvoir en créer un autre. |
| Ajouter un serveur existant avec son empreinte, lui appliquer un playbook approuvé, lire le résultat | Existe |
| Relancer ou redéployer Ansible sur une machine installée | Existe |
| Installer un autre Linux ou Proxmox VE à partir d'un modèle | Lot 6 |
| Installer Debian avec un partitionnement personnalisé (RAID, LVM, plusieurs disques) | Lot 6 |
| Installer Windows à partir d'un modèle | Lot 6 |
| Remplacer le réseau, le compte ou le playbook du modèle pour une installation | Lot 6, sur demande |
| Installer plusieurs appareils en une demande | Exclu : l'appelant envoie une demande par appareil. |
| Modifier la fiche d'un appareil, corriger son état, retirer une réservation DHCP | À faire sur demande |
| Supprimer un appareil | Exclu pour l'instant : l'historique part avec la fiche. |
| Effacer un disque sans installer, tester un disque en écriture | Exclu : trop destructeur pour un premier périmètre. |
| Tester un disque en lecture seule | À faire sur demande |
| Clôturer un suivi, mode récupération | Exclu : demande quelqu'un devant la machine. |
| Créer, modifier, importer ou supprimer un modèle | Exclu pour l'instant : il porte des comptes et des mots de passe. |
| Télécharger, activer ou retirer une image | À faire sur demande |
| Réseau PXE, certificat, port, mises à jour, réinitialisation | Exclu : réservé aux administrateurs connectés. |
| Comptes, droits, jetons, approbation Ansible | Exclu : ces décisions encadrent l'API elle-même. |

## Format

- Préfixe `/api/v1/`, en HTTPS, avec `Authorization: Bearer <jeton>`.
- JSON dans les deux sens. Les identifiants sont des nombres, comme aujourd'hui dans l'API v1.
- Collections : `{"items": […], "page": 1, "next_page": null}`, 100 entrées par page.
- Un champ inconnu dans une demande est refusé.
- Une réponse peut gagner un champ sans changer de version ; un champ existant ne change ni de nom ni de sens.
- Les réponses qui contiennent un secret sont limitées aux deux routes de remise d’accès du
  [plan Applications](plan-applications.md#par-lapi). Chaque remise demande un droit distinct et figure au
  journal des accès. Les empreintes de mots de passe, les variables Ansible et les journaux bruts restent privés.

Erreurs : `{"error": "code", "message": "phrase", "field": "champ"}`. Le code est stable et se lit par
programme. La phrase est celle de la console, en français ; `message` et `field` peuvent manquer.

| Statut | Sens |
|---|---|
| 400 | Demande illisible, ou clé d'unicité absente |
| 401 | Jeton absent, expiré ou révoqué |
| 403 | Droit manquant ; `scope` donne lequel |
| 404, 405 | Adresse ou élément inconnu, méthode refusée |
| 409 | Refusé dans l'état actuel : appareil occupé, disque absent, ambigu ou différent |
| 422 | Champ invalide, confirmation absente, clé d'unicité reprise pour une autre demande |
| 503 | Serveur occupé : réessayer |

## Lancer et suivre une installation (lot 2)

| Méthode et chemin | Droit |
|---|---|
| `GET /api/v1/presets`, `GET /api/v1/presets/{id}` | `presets.read` |
| `GET /api/v1/devices/{id}/deployment-options` | `deployments.write` |
| `POST /api/v1/deployments` | `deployments.write` |
| `GET /api/v1/deployments`, `GET /api/v1/deployments/{id}` | `activity.read` et `deployments.write` |
| `POST /api/v1/deployments/{id}/cancel` | `deployments.write` |

Un `deployment` va de la demande au résultat. Une `installation`, déjà dans l'API, n'existe que lorsque la
machine a commencé : elle ne permet donc ni de suivre une attente ni d'annuler. Elle indiquera son `deployment_id`.

Le suivi demande deux droits, car il montre qui a demandé et ce que l'appareil a signalé : un jeton d'avant, qui
peut déjà avoir `activity.read`, n'y gagne rien. Une réinstallation qui efface d'abord les disques se suit par
l'API, mais ne s'annule que dans la console.

**Le disque** est nommé par le chemin, la nature et la valeur de l'identité relevés à l'inventaire, tels que
`deployment-options` les donne. Refus : `disk_not_found`, `disk_ambiguous`, `disk_changed`.

**La confirmation** est `"confirm": "EFFACER"`, le mot que la console demande avant un effacement.

**L'unicité** : l'en-tête `Idempotency-Key` est obligatoire au lancement. La clé est gardée par compte, dans la
transaction qui programme l'installation. La même demande renvoyée rend la même installation, sans en lancer
une autre. La même clé avec un autre contenu est refusée. Une demande refusée ne consomme pas sa clé.

**La trace** : chaque écriture par l'API note le compte, le numéro et le nom du jeton dans le journal des accès.
Une installation et son annulation le notent aussi dans leur suivi, sans le nom du jeton.

**Premier périmètre** : les modèles Debian guidés qui portent leur accès (mot de passe ou clé SSH) et
n'autorisent pas la connexion de `root`. Les autres sont refusés avec la raison. Accepter un mot de passe dans
la demande reste possible plus tard.

## Jetons pour un service (lot 3)

Aujourd'hui, un jeton appartient au compte d'une personne : désactiver ce compte révoque ses jetons. La durée va
de 24 heures à 365 jours, ou sans expiration.

| Voie | Ce qui se passe au départ d'une personne | Coût |
|---|---|---|
| A. Compte de service | Rien : le jeton appartient au service | Une colonne, un formulaire |
| B. Jeton sans propriétaire | Rien, mais droits, journal et révocation sont à refaire à part | Une seconde logique de droits |
| C. Transférer les jetons d'un compte à l'autre | Oubli probable, donc coupure | Un geste manuel au mauvais moment |

**Voie A retenue.** Un compte de service est un compte ordinaire qui ne peut pas se connecter :

- ni mot de passe, ni identité liée, ni accès par un proxy, ni statut d'administrateur ;
- seulement des droits ouverts à l'API ;
- un administrateur le crée, lui donne ses jetons et peut le désactiver, ce qui révoque ses jetons ;
- le journal nomme l'administrateur qui crée le jeton, puis le service qui s'en sert.

**Rotation sans coupure** : un compte peut déjà avoir plusieurs jetons. On crée le nouveau, on le met en place
dans le service, puis on révoque l'ancien. Les deux fonctionnent pendant le changement, et les clés d'unicité
restent valables puisqu'elles suivent le compte. « Renouveler » garde son comportement actuel : il remplace le
secret tout de suite. Aucun délai de grâce à ajouter.

## Ansible et serveurs existants (lot 4)

Le moteur existait déjà : la commande `twt-deploy remote`, la fiche d'un appareil et l'API appellent les mêmes
fonctions (`server/src/remote_hosts.rs`, `server/src/web/device_ansible.rs`).

| Méthode et chemin | Droit |
|---|---|
| `GET /api/v1/remote-hosts`, `GET /api/v1/remote-hosts/{id}` | `remote_hosts.read` |
| `POST /api/v1/remote-hosts` | `remote_hosts.write` |
| `POST /api/v1/remote-hosts/{id}/verify` | `remote_hosts.read` et `ansible.run` |
| `POST /api/v1/remote-hosts/{id}/runs` | `remote_hosts.read` et `ansible.run` |
| `GET /api/v1/remote-hosts/{id}/runs`, `GET /api/v1/remote-hosts/{id}/runs/{run}` | `remote_hosts.read` |
| `POST /api/v1/devices/{id}/ansible/redeploy`, `POST /api/v1/devices/{id}/ansible/retry` | `ansible.run` |

Après une relance sur un appareil, `GET /api/v1/jobs/{job_id}` donne l’état de la tâche avec `jobs.read`.
Pour `retry`, `Location` donne l’adresse du déploiement, et la réponse indique son `deployment_id`.
Avec `activity.read`, retrouver l’entrée correspondante par `deployment_id` dans `GET /api/v1/installations`
et lire son `ansible_status`. `GET /api/v1/installations/{id}` prend l’`id` propre à cette entrée.

**Deux droits nouveaux.** Jusqu'ici, seule la commande locale, lancée en `root`, touchait aux serveurs distants. Aucun
droit de la console ne les ouvrait. Avec `ansible.run` seul, un compte qui relance Ansible sur les machines installées
aurait pu choisir une machine de plus, et lui faire remettre les secrets d'un playbook. L'ajout a son propre droit : un
programme qui rejoue un playbook n'a pas à pouvoir changer de cible.

**L'identité.** L'ajout porte soit `fingerprint`, soit `"accept_first_contact": true`. Sans l'un des deux, il est
refusé. L'API ne coupe jamais la vérification. Si l'empreinte change, le serveur est bloqué, et **seul un
administrateur le débloque, hors de l'API** : un jeton volé ne doit pas pouvoir faire accepter un autre serveur.

**L'approbation.** Exiger l'approbation des sources Ansible est un réglage, désactivé par défaut. La console peut donc
jouer un playbook non approuvé. L'API est plus stricte : si ce réglage est désactivé, elle refuse
(`approval_disabled`). S'il est activé, elle vérifie l'approbation du playbook et de ses variables avant de mettre la
tâche en file, et le moteur la vérifie encore juste avant de l'exécuter. Un administrateur qui désactive le réglage
entre les deux lève aussi cette seconde vérification.

**L'unicité.** `Idempotency-Key` est obligatoire pour jouer un playbook, avec les règles du lot 2. Pour l'ajout, le nom
du serveur est unique : une demande renvoyée est refusée, et la liste montre le serveur déjà ajouté.

**Le résultat** donne l'état, les dates, la raison d'un échec et le demandeur. Il ne donne ni la sortie d'Ansible, ni les
variables, qui peuvent contenir un secret : le journal se lit dans la console.

**Premier périmètre.** L'API n'accepte ni variables ni groupe Ansible : un serveur qui en a besoin s'ajoute hors de
l'API, puis se lance par l'API. Le compte `root` et les adresses de bouclage restent refusés, comme aujourd'hui.
Modifier ou retirer un serveur reste hors de l'API.

**La trace** suit la règle du lot 2 : compte, numéro et nom du jeton.

## Droits

`presets.read` et `deployments.write` deviennent attribuables à un jeton avec le lot 2. **Un jeton déjà émis ne
gagne rien** : ses droits sont enregistrés à sa création, et un droit absent le reste. Un test le vérifie avec un
jeton d'avant la mise à jour. Le lot 4 fait de même pour `ansible.run`, `remote_hosts.read` et `remote_hosts.write`.

## Lots

| Lot | Contenu | Dépend de | État |
|---|---|---|---|
| 1. Plan | Ce document | rien | Fusionné (PR 508) |
| 2. Installation | Modèles, options d'un appareil, lancement, suivi, annulation. Essai réel sur une machine virtuelle avant la fusion. | 1 | Fusionné (PR 509) |
| 3. Comptes de service | Compte sans connexion, jetons créés par un administrateur | 1 | Fusionné (PR 510) |
| 5. Description OpenAPI | Fichier servi par l'API, avec un test qui échoue si une route manque | 2 | Fusionné (PR 511) |
| 4. Ansible et serveurs existants | Ajout avec empreinte, playbook approuvé, résultat | PR 467 | Fait (PR 515) |
| 6. Autres systèmes | Autres Linux, Debian personnalisé, Windows | 2, et le démarrage réseau de ces systèmes | Plus tard |

Essai du lot 2, le 27 décembre 2026, sur Hyper-V : installation de Debian 13.8 lancée et suivie jusqu'au premier
démarrage, demande renvoyée sans doublon, annulation avant le début avec un disque intact. Sur ce client BIOS, trois
étapes sont restées `unreported` alors qu'elles avaient eu lieu : `dhcp_request_install`,
`grub_config_served_install` et `install_reboot_done`. Le correctif ultérieur reconnaît les deux premières étapes
quand PXELINUX demande puis lance son menu et la troisième lors du démarrage réseau suivant ou de l’accusé
du premier démarrage sur disque. Les tests d’intégration couvrent ces deux voies de redémarrage.
[Correctif BIOS](https://github.com/TWTCloud/twt-deploy/commit/6ef1ef66f4739bb3cb614dfc483d6afc5f33bd68) ·
[Tests](../tests/integration/test_bios_install_tracking.py)

Essai du lot 4, le 27 décembre 2026, entre deux machines virtuelles Debian 13 ARM64 : serveur ajouté avec son empreinte,
vérifié, puis configuré par un playbook approuvé ; demande renvoyée sans rejouer le playbook ; clé d'hôte remplacée,
serveur bloqué sans aucune connexion, débloqué seulement par la commande locale ; playbook modifié ou approbation
désactivée, refus sans effet. La relance d'Ansible sur une machine installée n'a été vérifiée que par les tests.

## Plus tard : raccordement à un hyperviseur

Rien n'est à coder pour l'instant. L'autre service demanderait une machine à TWT Deploy, et **ne contacterait
jamais l'hyperviseur lui-même**.

1. TWT Deploy demande à Proxmox VE de copier un modèle de machine virtuelle déjà prêt. C'est plus rapide qu'une
   installation, et le résultat ne change pas d'une fois à l'autre.
2. Il fournit la clé d'hôte SSH à la création. Il connaît donc l'identité de la machine avant la première
   connexion, sans empreinte à recopier.
3. Il applique le playbook approuvé, avec le même suivi qu'aujourd'hui.

Accès à Proxmox VE : un compte dédié, avec un jeton limité au groupe de ressources où TWT Deploy crée ses machines. Il
ne peut ni toucher aux autres machines, ni administrer l'hyperviseur. Le certificat de l'hyperviseur est vérifié.

À vérifier par un essai avant de décider :

- comment remettre la clé d'hôte à la machine copiée sans qu'elle reste lisible dans sa configuration ;
- les droits Proxmox VE minimaux pour copier, régler, démarrer et supprimer une machine ;
- comment retrouver une machine créée quand la réponse de Proxmox VE se perd, pour ne pas en créer deux ;
- qui supprime une machine virtuelle, et avec quelle confirmation.
