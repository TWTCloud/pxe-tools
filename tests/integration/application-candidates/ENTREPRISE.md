# Qualification des services d’entreprise

GLPI et Paperless-ngx ont rejoint le catalogue après le cycle complet et une restauration sur une seconde VM Debian 13 pour chaque architecture. Les recettes ont vérifié la connexion et les données restaurées après le redémarrage de Docker sur Hyper-V AMD64 et Virtualization.framework ARM64.

## GLPI

Les versions 12.0.3 et 12.0.2 sont publiées par GLPI. Les index épinglés dans le manifeste contiennent chacun des images Linux AMD64 et ARM64. Le code GLPI est sous GPL v3 ou ultérieure. Le dépôt de construction de son image officielle est sous licence MIT. [Version 12.0.3](https://github.com/glpi-project/glpi/releases/tag/12.0.3) · [Version 12.0.2](https://github.com/glpi-project/glpi/releases/tag/12.0.2) · [Licence de GLPI](https://github.com/glpi-project/glpi/blob/12.0.3/LICENSE) · [Image officielle](https://github.com/glpi-project/docker-images) · [Licence du dépôt de construction](https://github.com/glpi-project/docker-images/blob/main/LICENSE)

Les étiquettes du registre `12.0.3` et `12.0.2` pointaient le 29 décembre vers des images de développement contenant respectivement `12.0.4-dev` et `12.0.3-dev`. Les empreintes du manifeste proviennent des publications GitHub Actions des deux versions stables. Les index, les architectures, les commits sources inscrits dans les configurations OCI et la disponibilité des couches ont été vérifiés dans GHCR. [Publication de GLPI 12.0.3](https://github.com/glpi-project/glpi/actions/runs/46866082309/job/143418461850) · [Publication de GLPI 12.0.2](https://github.com/glpi-project/glpi/actions/runs/43184158836/job/131070686569)

Le lancement automatique de l’installateur est désactivé. L’adaptateur appelle la commande d’installation de GLPI dans un conteneur temporaire. Le mot de passe de la base arrive sur l’entrée standard et reste en mémoire pendant l’appel à la commande. Avant le démarrage du serveur web, l’adaptateur renomme le compte administrateur initial, lui donne le secret tiré par TWT Deploy, règle son adresse et désactive les trois autres comptes livrés avec un mot de passe fixe. L’installation et les migrations passent par les commandes GLPI et la façade filtre les chemins de l’installateur. Apache transmet à PHP le protocole HTTPS annoncé par la façade privée et les cookies de session restent marqués `Secure`. [Commande d’installation](https://github.com/glpi-project/glpi/blob/12.0.3/src/Glpi/Console/Database/InstallCommand.php) · [Comptes initiaux](https://github.com/glpi-project/glpi/blob/12.0.3/install/empty_data.php)

La sauvegarde arrête GLPI avant MariaDB et archive le dossier persistant, les fichiers de configuration et la base. La recette vérifie la connexion à la page de préférences, le refus des quatre anciens identifiants, les chemins d’installation fermés et la conservation d’une fiche fournisseur et d’un fichier, y compris après un échec provoqué de la mise à jour.

## Paperless-ngx

Les versions 3.6.3 et 3.6.2 sont publiées par Paperless-ngx sous GPL v3. Les index épinglés contiennent chacun des images Linux AMD64 et ARM64. PostgreSQL 18 et Valkey suivent l’exemple Compose du projet. [Version 3.6.3](https://github.com/paperless-ngx/paperless-ngx/releases/tag/v3.6.3) · [Version 3.6.2](https://github.com/paperless-ngx/paperless-ngx/releases/tag/v3.6.2) · [Licence](https://github.com/paperless-ngx/paperless-ngx/blob/v3.6.3/LICENSE) · [Exemple Compose](https://github.com/paperless-ngx/paperless-ngx/blob/v3.6.3/docker/compose/docker-compose.postgres.yml)

Les migrations intégrées à l’image s’achèvent avant le contrôle privé de la page de connexion. L’adaptateur crée ensuite un superutilisateur avec Django avant d’ouvrir la façade. Il reçoit son secret par l’entrée standard. Les inscriptions sont désactivées et leurs chemins sont filtrés. La recette vérifie l’accès au répertoire des comptes, importe un document via l’API officielle, puis vérifie que sa fiche et ses octets d’origine résistent à une mise à jour, à un retour arrière et à une restauration. [Réglages Paperless-ngx](https://docs.paperless-ngx.com/configuration/) · [Route d’import de document](https://github.com/paperless-ngx/paperless-ngx/blob/v3.6.3/src/paperless/urls.py)

## Vaultwarden

Versions relevées dans le registre du projet. Les deux index fournissent des images Linux AMD64 et ARM64. Vaultwarden est distribué sous AGPL v3. [Version 1.38.0](https://github.com/dani-garcia/vaultwarden/releases/tag/1.38.0) · [Version 1.37.5](https://github.com/dani-garcia/vaultwarden/releases/tag/1.37.5) · [Image officielle](https://hub.docker.com/r/vaultwarden/server) · [Licence](https://github.com/dani-garcia/vaultwarden/blob/1.38.0/LICENSE.txt)

| Version | Empreinte de l’index OCI |
| --- | --- |
| `1.38.0` | `sha256:56a42f2a8c00a9cdc4ba9e4bcbbe752799d2fa602544b380aa487ca1013ff950` |
| `1.37.5` | `sha256:4fe17f415f90087377d37c755e0ea3cf189dcc6794e49cdd2a9adbb4937d9e1f` |

Le mot de passe maître sert au client à protéger la clé du coffre. Une invitation Vaultwarden autorise l’inscription, puis le client prépare les clés et termine la création du compte. Une réinitialisation qui reçoit seulement un nouveau mot de passe, comme celle du catalogue, exige un dispositif de récupération configuré à l’avance. Garder hors catalogue tant qu’un parcours compatible avec ces clés et l’accès initial n’est pas défini. Première recette possible sur un réseau privé avec le client Web officiel, une entrée et une pièce jointe de test. Vérifier la réouverture et le déchiffrement après restauration sur une autre VM, puis qualifier une récupération qui préserve les données sans conserver le secret initial dans TWT Deploy. [Inscription et invitations Vaultwarden](https://github.com/dani-garcia/vaultwarden/wiki/Disable-registration-of-new-users) · [Récupération du mot de passe maître](https://bitwarden.com/help/forgot-master-password/) · [Récupération d’un compte d’organisation](https://bitwarden.com/help/recover-a-member-account/)
