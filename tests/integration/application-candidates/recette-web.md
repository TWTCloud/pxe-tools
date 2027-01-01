# Recette des applications web

Les versions et les empreintes des index OCI figurent dans les manifestes
des applications. Les index officiels ont été vérifiés le 29 décembre 2026 pour
`linux/amd64` et `linux/arm64`.

| Application | Version initiale → mise à jour | Licence vérifiée | Image et notes de version |
| --- | --- | --- | --- |
| WordPress | 7.1.5 → 7.2.0 | [GPL-2.0-or-later](https://wordpress.org/about/license/) | [Image officielle WordPress](https://hub.docker.com/_/wordpress/) · [Archives WordPress](https://wordpress.org/download/releases/) |
| Umami | 3.5.0 → 3.5.1 | [MIT 3.5.0](https://github.com/umami-software/umami/blob/v3.5.0/LICENSE) · [MIT 3.5.1](https://github.com/umami-software/umami/blob/v3.5.1/LICENSE) | [Images du projet](https://github.com/umami-software/umami/pkgs/container/umami) · [Umami 3.5.1](https://github.com/umami-software/umami/releases/tag/v3.5.1) |
| Gitea | 28.5.0 → 29.0.0 | [MIT 28.5.0](https://github.com/go-gitea/gitea/blob/v28.5.0/LICENSE) · [MIT 29.0.0](https://github.com/go-gitea/gitea/blob/v29.0.0/LICENSE) | [Images du projet](https://hub.docker.com/r/gitea/gitea) · [Gitea 29.0.0](https://github.com/go-gitea/gitea/releases/tag/v29.0.0) |

## Comportement des applications

- WordPress initialise le site et le compte par le cœur PHP et utilise
  MariaDB. Le cœur est livré en lecture seule par l’image et ses migrations
  s’exécutent lors de la mise à jour. `wp-content` reste accessible à
  l’application pour les extensions, thèmes et fichiers téléversés. Le
  scénario contrôle la connexion administrateur, les pages d’installation
  et la conservation d’une option avec un fichier. [Initialisation du
  cœur](https://developer.wordpress.org/reference/functions/wp_install/) ·
  [Migration du cœur](https://developer.wordpress.org/reference/functions/wp_upgrade/)
- Umami exécute la migration PostgreSQL officielle avant de démarrer le
  serveur web. Son unique ligne initiale d’administration reçoit un mot de
  passe généré par TWT Deploy, vérifié par l’API avant l’ouverture de la
  façade. La réinitialisation remet le mot de passe au même compte. Le
  scénario contrôle la connexion, le refus des identifiants d’origine et la
  restauration d’un site suivi. [Paramètres et installation](https://docs.umami.is/docs/install) ·
  [Migration initiale](https://github.com/umami-software/umami/blob/v3.5.1/prisma/migrations/01_init/migration.sql) ·
  [Fonctions de hachage PostgreSQL](https://www.postgresql.org/docs/15/pgcrypto.html)
- Gitea utilise l’image rootless et PostgreSQL. L’installation est verrouillée
  dans la configuration et l’administrateur local est créé avant l’ouverture
  de la façade. En 28.5.0, l’outil de création applique un mot de passe aléatoire
  temporaire via sa sortie privée. Le mot de passe remis passe ensuite par
  l’API locale avec un jeton d’administration révoqué après la demande. La
  reprise par TWT Deploy révoque aussi un jeton orphelin du compte géré avant
  la prochaine remise en service ou réinitialisation. Lors d’un redémarrage
  autonome de Docker, cette révocation attend la prochaine action de reprise
  de TWT Deploy. La version 29.0.0 reçoit le secret initial directement sur
  l’entrée standard. Les
  dépôts Git sont servis en HTTPS. Le scénario vérifie la connexion et la
  restauration d’un dépôt avec une révision ainsi que la révocation sélective
  d’un jeton orphelin. [Image rootless](https://docs.gitea.com/installation/install-with-docker-rootless/) ·
  [Création en 28.5.0](https://github.com/go-gitea/gitea/blob/v28.5.0/cmd/admin_user_create.go) ·
  [Création en 29.0.0](https://github.com/go-gitea/gitea/blob/v29.0.0/cmd/admin_user_create.go)

Les trois scénarios vérifient le remplacement de données et de fichiers après
une restauration et après une mise à jour interrompue. La mise au catalogue
dépend de la réussite de la restauration et de sa vérification sur un autre
serveur. Le relevé du banc indique les architectures effectivement essayées.

WordPress a passé le cycle complet et la restauration sur une seconde VM
Debian 13, sur Hyper-V AMD64 et Virtualization.framework ARM64. Son manifeste
est dans le catalogue.

Umami a passé le même cycle sur les deux architectures. Une recette dédiée
a validé l’installation neuve de 3.5.1, la réinitialisation et l’absence du
secret dans les sorties `psql` et PostgreSQL en cas de refus pendant `COPY`.

Gitea a passé le même cycle sur les deux architectures. Les deux VM natives
ont aussi vérifié le premier compte sur une installation neuve de 29.0.0.
