# Canaux APT de TWT Deploy

## Résultat attendu

Le dépôt `https://packages.pxetools.com/apt/` sert deux suites, `stable main`
pour les clients et `test main` pour la validation. Chaque push sur `main`
dont **Application behavior** réussit publie dans Test quand la variable de
dépôt `APT_TEST_CHANNEL` vaut `true`. Une fusion ordinaire ne déclenche aucune
publication dans Stable. Stable reste le canal par défaut de la console et du
guide d’installation.

La bêta 71 a mobilisé une PR de version, un tag, une release, une PR de
manifeste puis un lancement de la publication APT. Le parcours ordinaire
devient une PR de version, sa validation dans Test et une décision de William.

## Construction et ordre des versions

1. Une CI sans secrets vérifie le run **Application behavior** du push sur
   `main` du dépôt `TWTCloud/twt-deploy`, puis construit les deux paquets
   `pxe-tools` (amd64 et arm64) et le paquet `pxe-tools-ansible` (all).
   Elle vérifie le checkout propre, le SHA exact, les métadonnées des trois
   paquets et leur installation sur les architectures correspondantes. Les
   runners GitHub `ubuntu-24.04` et `ubuntu-24.04-arm` sont natifs.
2. Une fusion qui augmente `packaging/ci/release-version.txt` par rapport
   à son premier parent utilise ce numéro exact. Les deux changelogs Debian
   doivent porter ce numéro. Une autre fusion utilise
   `<version-de-base>+git.<hauteur>.<sha-court>`. La version de base est la
   plus récente entre le numéro suivi dans le commit et celui de Stable signé.
   La hauteur compte les commits de la chaîne des premiers parents. Avec
   Stable en bêta 73, `dpkg` ordonne les versions Test
   `0.1.0~beta75 < 0.1.0~beta75+git.497.0123456789ab < 0.1.0~beta76`.
   Les paquets utilisent la même version Debian. La version respecte la
   longueur acceptée par les constructeurs. Le schéma 4 de la provenance
   identifie cette règle. Les builds ordinaires des schémas 1 à 3 gardent
   leur version calculée depuis Stable.
3. La publication consomme l’artefact immuable après le succès de la
   première tentative du run de construction. Elle vérifie l’identité
   du dépôt, des workflows et du run **Application behavior**, le SHA
   intégré sur la chaîne des premiers parents de `main`, la version,
   les tailles et les SHA-256. L’accès à la signature reste limité aux
   jobs protégés de `main` dans `prod`. Les artefacts de PR ou de fork
   sont réservés aux vérifications.

Les builds ordinaires qui suivent une version numérotée peuvent mettre à
jour les machines du canal Test avant la promotion de cette version. Une
installation avec `apt install twt-deploy=VERSION` permet de choisir une
version encore indexée. Si le module est installé, sélectionnez le même
numéro pour `twt-deploy-ansible`.

## Isolation, rétention et renouvellement

Le Worker conserve les chemins actuels de Stable. Test dispose de
`dists/test` et de chemins propres pour son pool et ses changelogs.
Un déploiement Test assemble son nouvel arbre avec le snapshot Stable
authentifié et recopie chaque objet Stable à l’identique, y compris les
index signés, les objets by-hash, les paquets et les notes. Le déploiement
contrôle cet invariant avant le chargement du Worker. Une publication
Stable conserve de même le contenu Test qui a déjà été mis en service.

Test indexe les huit dernières versions selon leur ordre sur `main`.
Trois paquets de 25 Mio au maximum par version donnent un budget de 600 Mio
pour les paquets de Test, avec une marge sous le plafond de 1 Gio d’un
snapshot. Le nombre d’index conservés est lui aussi borné. Chaque objet
reste sous 25 Mio et le Worker assemblé reste sous le plafond de
20 000 fichiers du plan Free. Ces budgets complètent les limites et la
rotation décrites dans le [guide CI](../../packaging/ci/README.md).
[Limites des assets Workers](https://developers.cloudflare.com/workers/platform/limits/)

La publication inscrit un manifeste par version dans le snapshot Test.
La signature de l’index couvre les empreintes des objets du snapshot,
dont le manifeste. Le manifeste lie version, dépôt, commit, identifiants
des runs, tailles et empreintes des trois paquets. Le snapshot Stable
garde à son tour la preuve de la promotion. Ce stockage voyage avec les
index signés et reste vérifiable après expiration des artefacts de
construction lors des renouvellements. Le fichier
`packaging/ci/release-manifest.json` reste disponible pour la procédure
de secours et la reprise de la stable historique.

Toutes les mutations d’APT partagent une file de publication. Les deux
index sont renouvelés sur le cycle de deux jours, avec une validité de
sept jours. Si la variable Test est désactivée, le renouvellement Stable
continue. Une suite Test déjà présente est recopiée et son index expire
selon sa date. La reprise rapproche le snapshot public du snapshot
authentifié avant de modifier le Worker et contrôle les deux index après
déploiement. Une exécution interrompue reprend uniquement la même opération
ou un état authentifié déjà déployé. Un écart indéterminé bloque l’écriture.
L’amorçage Stable conserve le 404 HTTPS explicite et l’absence de snapshot
antérieur comme préconditions. Le premier Test exige à son tour une absence
confirmée de suite Test et un Stable authentifié. La transition de primaire
garde les contrôles des deux clés et des objets immuables.
[File d’attente GitHub Actions](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency)

## Promotion

Le geste proposé est un lancement manuel sur `main` par William de
**Promote APT version**, avec le numéro exact testé. Il réutilise
l’environnement `prod` déjà réservé à `main`. Les builds ordinaires
`+git` sont exclus. L’approbation par environnement protégé demanderait
un réglage supplémentaire et un mécanisme pour sélectionner le numéro.

La promotion vérifie que le numéro et les trois paquets figurent encore
dans les index publics signés de Test. Elle télécharge les fichiers
depuis leurs chemins publics et compare leurs octets avec l’artefact
du run de construction. Elle vérifie le manifeste signé, la version
suivie sur le SHA de construction et les deux changelogs à ce SHA.
Un artefact expiré, une version sortie de Test, un conflit de tag ou un
écart de provenance ou d’octets arrête la promotion avant publication.

La promotion publie alors les trois fichiers exactement tels que servis
par Test dans un nouveau snapshot Stable. Après vérification publique de
Stable, elle crée le tag sur le SHA exact de `main` et met en avant la
release GitHub avec les notes du socle et les trois `.deb`. Une relance
de la même décision vérifie le snapshot, le tag et les éventuels assets
déjà présents avant de terminer les étapes manquantes. Toute divergence
arrête l’opération. Le renouvellement Stable peut utiliser la preuve
signée même si la création de la release est encore à reprendre.

## Console et préparation locale

Le réglage **Canal de mise à jour** propose Stable et Test. Le changement
invalide l’offre de mise à jour en attente. L’outil de mise à jour utilise
une source APT temporaire limitée à la suite choisie, avec l’URI et le
trousseau approuvés. L’installation revalide le canal et les versions
proposées. En revenant à Stable, la console conserve la version installée
jusqu’à ce qu’une version Stable plus récente soit disponible. Un retour
à une version inférieure demande une action explicite hors de ce parcours.
La désinstallation reconnaît une source approuvée avec l’une ou l’autre
suite en conservant ses contrôles de propriété.

`packaging/ci/prepare-release.py` prépare localement le prochain numéro et
les deux brouillons Debian d’après les PR fusionnées depuis le dernier tag
APT. William peut les relire et les corriger avant d’ouvrir la PR de version.
La construction Docker garde son workflow propre.

## Livraison et validation

Chaque lot passe par sa PR. La spécification précède la construction et
la publication Test avec le renouvellement compatible, puis la promotion
Stable. La console et l’outil local peuvent avancer en parallèle. Le
guide CI décrit les deux parcours en quelques lignes et renvoie à la
procédure de secours. Les guides français et anglais décrivent
l’abonnement à Test et la promotion.

- Vérifier l’ordre Debian des versions, les manifestes, la provenance,
  la rétention, les deux suites, l’isolation des octets Stable et les
  reprises après interruption sur des données fictives.
- Exécuter sur les PR concernées la construction et le mode d’essai Test
  et promotion avec des paquets fictifs pour la publication, sans
  signature, déploiement, tag ni release. Conserver les tests de
  transition et de signature avec les clés éphémères existantes.
- Tester l’outil de mise à jour avec les deux suites dans le test APT
  d’intégration existant, y compris un retour vers une Stable plus
  ancienne et une offre issue de l’autre canal.
- Vérifier les workflows avec `actionlint`, attendre la CI sur la tête
  exacte de chaque PR et contrôler la santé de Stable après chaque fusion.
  Suivre le cron existant et contrôler son index public sans déclencher
  de publication pendant la livraison.

## Choix à confirmer

- Au premier passage avec William, activer `APT_TEST_CHANNEL=true` dans
  les variables du dépôt, puis constater une publication Test et la
  conservation exacte des objets Stable.
- Confirmer avec William le lancement par numéro comme geste de
  promotion, puis faire ensemble la première promotion réelle. Le choix
  proposé réutilise les accès et l’environnement existants.
