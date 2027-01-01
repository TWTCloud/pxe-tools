# Publication APT par Worker

## Parcours ordinaire

1. Sur `main` avec les tags APT du dépôt de référence à jour, lancer
   `python3 packaging/ci/prepare-release.py` pour prévisualiser les notes.
   Lancer avec `--write` pour produire les brouillons locaux, les relire
   puis ouvrir la PR de version.
2. Après fusion et succès d’**Application behavior**, attendre la publication
   du numéro exact dans Test. Sur un serveur de validation abonné à Test,
   installer `twt-deploy=VERSION` et, si utilisé, `twt-deploy-ansible=VERSION`.
   [Abonnement et validation](../../docs/operations.md#canaux-apt-et-promotion)
3. Après validation, William lance **Promote APT version**
   (`apt-channel-promote.yml`) sur `main` avec ce numéro Debian. Le workflow
   rapproche tous les `.deb` servis dans Test de l’artefact du run réussi en
   première tentative sur le SHA exact de `main`. Il publie ces mêmes octets
   dans Stable, crée le tag et met en avant la release GitHub avec les notes
   du socle et tous les paquets, dont le trousseau et les paquets d’échange.

`APT_TEST_CHANNEL=true` est activée depuis le 20 décembre 2026 : chaque
fusion sur `main` publie dans Test. Supprimer la variable suspend Test,
tandis que Stable continue de se renouveler. Faire la première promotion avec
William. La publication utilise le Worker et
l’environnement `prod` déjà en place.

## Contrôles communs

Avant chaque publication, ouvrir la console de la version candidate et contrôler
visuellement les écrans concernés sur ordinateur et sur mobile, en thèmes clair
et sombre. Vérifier aussi les états qui modifient la mise en page, comme un
téléchargement en cours, un message d’erreur ou une confirmation ouverte.

Pour chaque version APT, ajouter les notes du socle et du module Ansible
dans `packaging/changelogs/`, au format Debian et sous le nom
`PAQUET_VERSION_changelog`. Le premier en-tête donne le nom et la version
exacts. L’index signé annonce leur URL pour APT. Le dépôt publie aussi une
copie `.changelog` à côté de chaque `.deb` qui a des notes, pour le
gestionnaire de mises à jour d’Ubuntu et de Zorin. Les notes restent
disponibles pour les anciennes versions conservées.

Pour la reprise, consultez le [guide des instantanés](../../docs/apt-trust-and-recovery.md).

Les constructeurs natifs exigent un checkout Git avec son index : les entrées
copiées doivent être suivies et lisibles selon les modes publics. Une archive
source sans métadonnées Git est refusée ; reconstruisez depuis un checkout
authentifié. Les fichiers suivis mais modifiés restent des entrées possibles :
la revue de leur contenu et des secrets demeure indispensable avant publication.
Un checkout dont les fichiers sont privés (par exemple créé sous `umask 0077`)
est refusé : préparez un checkout public lisible après vérification, sans
modifier les permissions de vos fichiers locaux privés.
Les modes sont normalisés dans le seul arbre temporaire des paquets, sans
modifier le checkout. La CI de construction destinée à la publication exige en
plus que HEAD corresponde au commit approuvé et que l'index et l'arbre de travail
ne présentent aucune modification suivie.

Le dépôt se trouve sous `https://packages.pxetools.com/apt/`. Debian 13 amd64
est la seule plateforme dont le parcours a été validé dans ce guide.

## Clés de signature

Les répertoires [Stable](keys/stable) et [Test](keys/test) contiennent chacun
`archive.gpg` (certificat public binaire), `primary.txt` (empreinte principale)
et `signing.txt` (empreinte de la sous-clé active). Chaque canal a sa propre clé
principale, conservée hors ligne, et ses propres sous-clés. Comparez les
empreintes complètes avant de publier.
Le paquet `twt-deploy-archive-keyring` contient ces deux fichiers publics et les
installe sous `/usr/share/keyrings/`. Le Worker sert les mêmes octets à
l’amorçage sous `/twt-deploy-stable-archive-keyring.gpg` et
`/twt-deploy-test-archive-keyring.gpg`.

Pour remplacer une clé principale, placez les trois fichiers publics sortants
dans `keys/<canal>/previous/`, puis renseignez les nouveaux fichiers actifs
et les secrets de la sous-clé active dans l’environnement `prod`. Stable
utilise `APT_SIGNING_KEY` et `APT_SIGNING_PASSPHRASE`. Test utilise
`APT_TEST_SIGNING_KEY` et `APT_TEST_SIGNING_PASSPHRASE`.
La CI relit les index déjà publiés et leurs archives avec l’un des deux
certificats. Les nouveaux index, le trousseau APT et l’amorçage du Worker
utilisent les clés actives. Stable bascule à son prochain renouvellement
ou à la prochaine promotion. Vérifiez les deux index en ligne, puis
supprimez `previous/` dans chaque canal lorsque les deux signatures utilisent
leurs clés actives.

### Renouvellement d’une sous-clé

1. Avant son expiration, certifiez sa remplaçante et exportez les deux
   sous-clés publiques du canal dans son `archive.gpg`. Gardez
   `signing.txt` et les secrets actifs sur la sous-clé sortante.
2. Faites parvenir le nouveau `twt-deploy-archive-keyring` aux clients
   pendant que les index utilisent encore cette sous-clé. Vérifiez sur des
   clients de ce canal que le paquet est installé et contient la remplaçante.
3. Modifiez `signing.txt` et les secrets de ce seul canal, puis renouvelez
   l’index. Vérifiez ses signatures et un `apt update`. Pendant le
   chevauchement, le certificat du canal permet de vérifier les anciens
   instantanés. Retirez la sous-clé sortante de son trousseau après la fin
   d’usage de ces instantanés. Un serveur qui a manqué la mise à jour du
   trousseau doit relancer l’installateur APT.

### Sous-clé volée

Suspendez la publication du canal et retirez ses secrets CI. Révoquez la
sous-clé avec la clé principale hors ligne, retirez-la du trousseau du
canal et préparez sa remplaçante. Distribuez le certificat actualisé et
vérifiez son empreinte par un canal indépendant. Demandez aux clients de
réinstaller le trousseau vérifié avant de reprendre les mises à jour.
Réexaminez les paquets et archives du canal depuis la dernière preuve sûre
avant de remettre le dépôt en service.

## Secours pour les versions antérieures à l’échange de paquets

### Publication des artefacts qualifiés sur la PR

1. Préparer la version et les changelogs dans une PR du dépôt vers `main`.
   Attendre le succès des workflows candidats APT et Docker pour le SHA exact.
   Noter leurs identifiants de run et vérifier visuellement cette version.
2. Garder la branche à jour avec `main`, puis utiliser la fusion avec commit de
   merge pour conserver le SHA testé. Créer le tag de version sur ce SHA,
   qui est le deuxième parent du commit de fusion. La publication vérifie que
   la PR est fusionnée dans l’historique de `main` protégée et que son arbre
   Git est strictement identique à celui de la version testée.
3. Télécharger l’artefact `pxe-debian-package` du run APT réussi et joindre
   ses paquets à la release GitHub. Dans `release-manifest.json`, renseigner
   `source_commit`, `build_run_id`, le numéro de PR dans `candidate_pr`
   (entier JSON) et les SHA-256 des paquets. Faire valider le manifeste sur
   `main`, puis lancer `apt-release-prepare.yml` sur cette branche.

La publication vérifie les métadonnées du run GitHub, le succès des tests,
le tag, les métadonnées Debian et les SHA-256. Elle compare les octets des
paquets GitHub à l’artefact immuable du run, puis signe un index valable sept
jours. Le run doit avoir réussi à sa première tentative. Les artefacts de PR
sont disponibles trois jours. Une fois publié, le dépôt signé fournit la
preuve nécessaire au renouvellement si l’artefact a expiré.

Après déploiement et vérification de l'index APT public, le workflow nomme la
release GitHub selon son tag `v…` et la marque comme dernière release, même si
sa version contient `beta`. GitHub la considère alors comme une release normale ;
le suffixe du tag et la version Debian indiquent toujours son caractère bêta.
Le contrôle de provenance accepte les deux statuts pendant cette transition.
La mise en avant exige que le manifeste de `main` soit encore identique et que
les fichiers publiés correspondent à ses empreintes. Les releases techniques
de sources et de snapshots ainsi que leurs liens restent disponibles.

Une fusion squash, une différence de contenu ou un candidat indisponible
impose le circuit de construction sur `main` protégée. Déclencher
`apt-package-candidate.yml` sur `main` et omettre `candidate_pr` dans le
manifeste. Le contrôle applicatif post-fusion réutilise la preuve APT du
candidat quand il retrouve cette fusion exacte et le run réussi. Dans les
autres cas, il exécute la suite sur le commit intégré.

Le même workflow lancé sur une autre branche construit les paquets d’une PR à
essayer, conservés trois jours. La publication refuse un run manuel hors de
`main`.

Le manifeste peut aussi approuver le module facultatif `pxe-tools-ansible` en
ajoutant ensemble `ansible_version`, `ansible_package_asset` et
`ansible_package_sha256`. Il doit être issu du même commit et du même run que
le socle, avec la même version ; la CI vérifie ses octets séparément avant
signature. Le premier passage exige l'artefact de construction, et les
renouvellements après expiration exigent sa provenance et son empreinte dans
l'index précédemment signé. Sans ces trois champs, seul le socle est publié.

Une livraison du socle sur les deux architectures approuve aussi
`arm64_package_asset` et `arm64_package_sha256`. Les deux paquets proviennent
du même commit et du même run que le paquet amd64. Les index signés
`binary-amd64` et `binary-arm64` contiennent chacun leur socle et le
module facultatif commun, s'il fait partie de la livraison. Un renouvellement
conserve les objets immuables des deux index et vérifie les deux empreintes.

## Exploitation et reprise du Worker

L'offre des sources des utilitaires doit rester accessible sous les cinq assets
de la release publique `sources-2026-11-12` ; la CI télécharge et vérifie leurs
empreintes avant publication. Les deux grosses archives dépassent la limite de
25 MiB par asset statique de Cloudflare et ne sont donc pas copiées dans le
Worker. Les notices applicatives pointent directement vers cette release.

Les publications réutilisent la release GitHub publique persistante
`apt-snapshots`. L’environnement GitHub `prod` porte les secrets de signature,
`PACKAGES_PXETOOLS_COM` et la
variable `CLOUDFLARE_ACCOUNT_ID`. Le jeton Cloudflare est limité au Worker
de distribution. L’association du domaine est gérée séparément. Un nouvel
ensemble Worker nécessite cette release technique et cette configuration
`prod` avant de pouvoir utiliser `bootstrap`.

Chaque publication archive au préalable un snapshot signé. Les exécutions
APT partagent la même file, et chaque suite renouvelle son index tous les
deux jours. Les index sont valables sept jours. Si Test est désactivé après
avoir été servi, Stable continue de se renouveler et recopie les objets Test
existants, dont l’index expire à la date prévue. Après un push sur `main`,
le job en lecture seule **stable-renewal-readiness** contrôle la signature,
la validité de l’index Stable et la disponibilité de son archive.

Test a son propre pool et ses propres notes. Il indexe les huit versions
les plus récentes d’après l’ordre des commits sur `main`. Les plafonds sont
de 25 Mio par fichier et de 1 Gio par snapshot.
Le Worker assemblé est limité à 20 000 fichiers. La publication conserve les
archives signées sous `test-snapshot-*`. Le dépôt d’un nouvel instantané
s’arrête si la release technique atteint 950 fichiers. Prévoir une décision
de conservation avant d’atteindre ce seuil.
[Limites Cloudflare](https://developers.cloudflare.com/workers/platform/limits/)

Au renouvellement, la CI rapproche le snapshot signé de l’`InRelease`
public et conserve les paquets et les index immuables by-hash SHA256 et
SHA512 qui s’appliquent à chaque suite. La preuve signée du snapshot Stable
suffit pour renouveler une version promue après expiration de son artefact de
construction. Conserver les archives Stable nécessaires à la reprise.
Après une interruption, une relance peut terminer la même publication
quand l’archive signée et l’état public concordent. Vérifier l’état du Worker
avant d’intervenir sur une release si cette concordance échoue. Surveiller
les échecs et agir avant l’expiration de l’index.

Le déploiement associe la nouvelle version du Worker à ses assets. La propagation
mondiale n'est pas instantanée ; l'ancienne et la nouvelle version peuvent
coexister temporairement selon le centre de données. Conserver les anciennes
URLs immuables permet aux clients avec un ancien index de continuer à fonctionner.
Il faut vérifier les réponses publiques, puis tester `apt update`, l'installation,
l'interface et PXE sur les VM isolées avant annonce. La limite de 25 MiB
s'applique aussi à chaque futur paquet, et le nombre d'assets conservés est
limité par l'offre Cloudflare.

### Conservation du dépôt Stable et des archives

La promotion Stable et son renouvellement signent les cinq versions Debian les
plus récentes de chaque couple paquet et architecture. Un paquet `all` figure
dans chacun des index qui le servent. Les paquets de transition
`pxe-tools` et `pxe-tools-ansible` accompagnent le nouveau nom et restent
installables depuis les deux architectures. Le tri est celui de `dpkg`. La
valeur commune pour les versions et les archives est dans
`packaging/native/apt_stable_retention.py`.

Une version qui sort des index peut rester temporairement téléchargeable par
son URL immuable. Le premier instantané réduit conserve les fichiers
historiques jusqu'au `Valid-Until` de son prédécesseur, car les anciens
objets `by-hash` ne portent pas leur date d'expiration. Ensuite, le fichier
`stable-package-grace.json`, couvert par la signature de `Release`, permet
de conserver les paquets des index précédents pendant leur validité. Les
objets SHA-256 et SHA-512 restent servis tant que tous les paquets qu'ils
référencent sont disponibles. La publication suivante qui constate
l'expiration retire les paquets hors fenêtre et les objets qui les
référencent. Un client qui utilise encore une liste expirée doit relancer
`apt update`. La signature contrôle aussi le téléchargement du paquet
hors fenêtre dans sa version GitHub avant de permettre son retrait du Worker.
Un fichier absent ou différent bloque la publication. Restaurer l'offre du
paquet exact avant le prochain renouvellement, en vérifiant le SHA-256 signé.

Pour installer une version encore indexée, demander sa version exacte aux
paquets concernés. Hors fenêtre, télécharger les `.deb` de la version
GitHub correspondante, vérifier les SHA-256 de l'index signé conservé et
installer ensemble les paquets compatibles. Un retour binaire ne restaure
ni les données, ni le schéma de la base. Les versions GitHub, leurs tags,
les offres des sources et les notices dans le dépôt restent nécessaires.
L'installateur public choisit la version candidate courante. Sur ARM64,
utiliser directement APT.

Les essais de migration emploient des bêtas historiques épinglées. Ils
téléchargent les bêtas 70 et 71 dans leurs releases GitHub et vérifient les
empreintes attendues, même après leur sortie du pool Stable.

Les archives sont des instantanés complets. La reprise courante exige le
dernier instantané Stable et sa concordance exacte avec le `InRelease`
public. Une archive historique permet une restauration isolée. Sa remise
en production exige une signature et un plan de restauration de la
publication et des données, avec une date de validité nouvelle au besoin.
Plusieurs des cinq dernières archives peuvent contenir la même version
suite aux renouvellements. Conserver hors de GitHub une copie vérifiée
de tout instantané supplémentaire dont la restauration reste nécessaire.

Depuis la racine du dépôt, lancer manuellement
`python3 packaging/ci/prune-stable-archives.py`. Le script inventorie tous
les assets, vérifie l'archive que lira la prochaine publication et affiche
les cinq archives Stable retenues, les dates, les volumes et les retraits
proposés. Préparer l'archive de restauration hors ligne, terminer la
publication ou le renouvellement en cours, puis refaire l'inventaire.
L'option `--delete` exige la phrase affichée, saisie dans un vrai terminal.
Le script vérifie de nouveau le dépôt public et la liste des assets avant
chaque retrait. Le ménage est une opération manuelle.

La release GitHub accepte au maximum 1 000 assets et chaque snapshot est limité
à 1 900 Mio sur Stable et à 1 Gio sur Test, pour l’archive et le contenu
extrait. Le workflow bloque
à 950 assets. Avant ce seuil, créer une nouvelle release publique nommée
`apt-snapshots-<identifiant>`. Copier le dernier asset Stable **exact** et,
si Test a été publié, son dernier asset `test-snapshot-*` **exact**. Vérifier
leurs SHA-256 et leur correspondance avec les deux `InRelease` publics, puis
modifier `packaging/ci/snapshot-release-tag.txt` par PR revue. Conserver les
anciennes releases. En cas d’échec après archivage, vérifier l’état réel du
Worker avant de modifier les snapshots.

L'amorçage requiert une réponse HTTPS 404 explicite du domaine, une release de
snapshots vide et l'option manuelle `bootstrap` ; DNS, TLS, HTTP 503 et panne
réseau ne valent pas autorisation d'écraser un dépôt. L'intégralité des objets
du snapshot est couverte par une empreinte intégrée à `Release` et sa signature.

Le domaine `packages.pxetools.com` est attaché séparément dans Cloudflare. La CI
charge une version identifiée par le run puis déploie cette version à 100 %
avec `wrangler versions upload` et `wrangler versions deploy` ; elle ne lance
pas `wrangler triggers deploy` et ne gère pas les routes ou domaines. Vérifier
la liaison du domaine séparément. Un échec après déploiement peut laisser une
version effective malgré un run rouge : inspecter la version active et le
snapshot public avant toute nouvelle publication.

## Dépôt DNF

`rpm-channel.yml` publie le RPM Enterprise Linux 10 sous `/rpm/`, dans le même Worker et
la même file que les publications APT. Il est inactif tant que la variable `RPM_CHANNEL`
est absente. Chaque publication APT recopie les canaux DNF déjà publics, sinon son
déploiement les effacerait. Fonctionnement et activation :
[plan du serveur RPM](../../docs/plan-serveur-rpm.md#activer-la-publication-dnf).

## Publication Docker

Le workflow `docker-release.yml` construit et teste les images amd64 et arm64
sur des runners natifs. Il vérifie le démarrage et la génération des chargeurs
PXE, puis rapproche les versions installées des index de sources Debian
authentifiés. Pour publier les images qualifiées sur la PR, déclencher sur
`main` avec le tag et les deux paramètres `candidate_pr` et `candidate_run`.
Le workflow vérifie le run et la fusion, récupère les deux images déjà
testées et compare leur identité aux offres de sources jointes à la release.
Si un candidat doit être reconstruit, déclencher le workflow avec le seul
tag approuvé pour construire et tester avant publication. Les archives de
sources et de reliage des outils statiques font l’objet du même contrôle
que pour APT.

Le workflow publie les mêmes images amd64 et arm64 sous
`ghcr.io/twtcloud/twt-deploy` et `ghcr.io/twtcloud/pxe-tools`, que la bêta 71
consulte encore. Il vérifie que les deux noms servent le même index sous le
tag de la version. Rendez le paquet TWT Deploy public après sa création, puis
vérifiez le téléchargement anonyme sous les deux noms avant l’annonce.

Le test de mise à niveau Docker prend comme départ l’image publique épinglée dans
`docker-upgrade-from.json`, indépendante de la version approuvée pour APT.
