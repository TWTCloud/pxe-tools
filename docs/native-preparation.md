# Installation native et exploitation

Le paquet natif prend en charge Debian 13 amd64 et arm64 avec systemd. Il
installe l'application et ses dépendances sans Docker ni Ansible. Les essais
APT couvrent les deux architectures. Un banc ARM64 isolé a installé Debian 13
jusqu'à la première invite de connexion d'un client BIOS amd64. Secure Boot x86 a
également été testé sur un banc Hyper-V isolé.

### Construire le candidat ARM64 pour Debian 13

Le paquet natif peut être construit avec `--architecture arm64` depuis les
mêmes sources. Sur une machine de construction Debian arm64 avec Rust, préparez
le paquet expérimental.

```sh
cargo build --locked --release --manifest-path server/Cargo.toml
python3 packaging/native/build-local-package.py "$PWD/pxe-tools-arm64.deb" \
  --architecture arm64 --rust-binary server/target/release/pxe-tools-server
```

Le script `packaging/native/build-local-apt-repository.py` peut indexer ce
paquet ARM64 seul, ou avec le paquet AMD64 de même version (en passant le paquet
ARM64 via `--arm64-package`). Le module Ansible facultatif conserve
`Architecture: all` et figure dans les deux index lorsqu'il est fourni.
Utilisez une clé de test dédiée pour signer le dépôt expérimental.

Pour Docker, le même Dockerfile construit une image native à partir de
Debian 13. Sur un hôte Linux ARM64, lancez la construction depuis la racine du
dépôt.

```sh
docker build --platform linux/arm64 -f docker/pxe-tools/Dockerfile -t pxe-tools:arm64 .
```

Sur un serveur ARM64, la préparation de GRUB télécharge les modules x86, shim
et MokManager depuis l'archive Debian authentifiée. Elle construit le chargeur
x86 signé par le MOK de l'instance à l'aide de `grub-mkimage` natif. Le
chargeur UEFI ARM64 fourni par le serveur exige Secure Boot désactivé côté
client. Les outils statiques de découverte et de diagnostic restent prévus
pour les clients x86-64.

## Premier démarrage et réseau

Sur une machine neuve, la console écoute en HTTPS sur le port 443 par défaut.
`sudo twt-deploy setup` affiche le lien et le code de configuration. Confirmez
l’interface et le sous-réseau dans l’assistant avant de démarrer le service PXE
et son proxy DHCP. Le serveur HTTP PXE utilise le port TCP 80.

### Mise à niveau des anciennes installations

Le serveur Rust gère la console et le trafic HTTP PXE. Le paquet retire les
anciennes unités web propres à TWT Deploy à la mise à niveau. Si un autre
service occupe déjà le port HTTP demandé, résolvez le conflit sur l’hôte
avant d’activer le démarrage réseau.

Le binaire s’appelle désormais `pxe-tools-server`. Le paquet APT conserve
temporairement le lien `/usr/lib/pxe-tools/pxe-tools-rust` pour les appels
existants. Ce lien disparaîtra dans une version ultérieure. Le suivi local
utilise `pxe-tools-monitor.service` et le socket
`/run/pxe-tools-monitor/http.sock`.

Le désinstallateur sait lire les reçus de propriété émis par les anciens
paquets. Il vérifie notamment le journal
`/var/lib/pxe-tools-nginx-ownership/state.json` avant de pouvoir le supprimer.
Ce contrôle observe l’état du service tiers et ses fichiers de configuration.


## Mise à niveau et conservation des données

Si la bêta 4 refuse de démarrer après une visite avant l'assistant et signale
`presets.static_cidr absente`, consultez le [diagnostic de configuration initiale interrompue](reprise-configuration-initiale.md).

Le comportement dépend du paquet entrant. Avec la bêta 6, la mise à niveau est
refusée si les services TWT Deploy sont encore actifs : cette ancienne version
demande leur arrêt manuel dans une fenêtre de maintenance avant son installation.
Conservez le paquet précédent, les chemins et la configuration existants pour
préparer un éventuel retour arrière, ainsi qu'une sauvegarde chiffrée vérifiée.

Pour installer la bêta 6, l'ancien parcours reste :

```sh
sudo systemctl stop pxe-tools.target pxe-tools-admin.target pxe-tools-worker.service pxe-tools-dnsmasq-tail.service pxe-tools-nginx.service pxe-tools-pxe-http.service pxe-tools-php.service pxe-tools-dnsmasq.service pxe-tools-init.service
sudo apt install --only-upgrade pxe-tools
```

Le paquet entrant bêta 7 gère lui-même la fenêtre de maintenance lorsque
l'instance est au repos, y compris lors d'une mise à niveau depuis la bêta 6.
Il ne demande ni préarrêt manuel des services ni phrase de passe pour son
snapshot local privé. Utilisez le parcours APT normal :

```sh
sudo apt update
sudo apt upgrade
```

Cette transaction propose les mises à niveau des paquets éligibles de l'hôte,
dont `pxe-tools` et `pxe-tools-ansible` si le module facultatif est déjà installé.
Vérifiez ensuite les versions installées et les éventuels paquets conservés par
APT. Le paquet préserve les données, la clé effective,
la configuration et les médias, puis reprend uniquement les rôles auparavant
actifs et leurs politiques de démarrage. Il n'active pas un réseau PXE arrêté.
Une véritable opération en cours ou une configuration non prise en charge
entraîne un refus précis ; ne contournez pas ce refus en modifiant les statuts
des travaux. Consultez le [cycle de mise à niveau APT](apt-upgrade-lifecycle.md)
pour le snapshot, ses limites et les consignes de reprise après échec. Ce
snapshot reste local et ne recopie pas les médias volumineux : conservez vos
propres sauvegardes vérifiées de l'ensemble nécessaire à une restauration.
La remise en service et le retour arrière doivent être vérifiés pour votre
instance.

Une installation neuve reçoit les chemins protégés décrits ci-dessous lors de
la configuration du paquet. Pour une instance existante, la mise à niveau ne
crée ni ne migre automatiquement ces chemins. Si elle utilise encore des
répertoires ou des parents modifiables par le service web, l'initialisation
refuse de démarrer. Ne relancez pas les services avant d'avoir examiné les
chemins et la configuration et préparé une reprise adaptée. La migration en
place n'est pas encore validée ; conservez les données et chemins d'origine et
ne les écrasez pas pour tenter de forcer le démarrage.

Après une reprise préparée et vérifiée pour votre instance, contrôlez
individuellement les services utilisés, notamment `pxe-tools-init.service`,
`pxe-tools-pxe-http.service` et `pxe-tools-worker.service`, avec `systemctl status` et leurs journaux. L'état
actif de `pxe-tools-admin.target` ne suffit pas à confirmer leur démarrage.
Vérifiez aussi `pxe-tools-pxe-http.service` et `pxe-tools-dnsmasq.service` si
le réseau PXE doit être réactivé. Ne réactivez ce réseau qu'après contrôle et
confirmation explicite.

Pour retirer les paquets avec `apt`, attendez la fin des tâches en cours, puis
arrêtez le worker. Le retrait du module Ansible est refusé tant qu'il tourne :

```bash
sudo systemctl stop pxe-tools-worker.service
sudo apt purge twt-deploy-ansible pxe-tools-ansible pxe-tools twt-deploy
```

Si vous retirez seulement le module, purgez `twt-deploy-ansible` et son paquet
de transition `pxe-tools-ansible`, puis relancez le worker avec `sudo systemctl start pxe-tools-worker.service`.

La suppression et la purge préservent les données sous `/var/lib/pxe-tools`, la
configuration et les clés sous `/etc/pxe-tools`, ainsi que les journaux. Une
sauvegarde cohérente doit couvrir ensemble la base, la clé de chiffrement, les
fichiers persistants et, si elle doit être réutilisée, la clé MOK. Une procédure
[de sauvegarde chiffrée et de restauration en veille](backup-restore.md) est
disponible pour SQLite ; la migration guidée reste à développer.

SQLite est la seule base prise en charge. Une configuration MySQL/MariaDB
existante est refusée avant connexion ; elle et ses données sont conservées,
sans migration automatique vers SQLite.
Le fichier SQLite doit être un fichier ordinaire directement sous
`/var/lib/pxe-tools`, sans lien symbolique. L'initialisation refuse un chemin
extérieur et exécute la création et les migrations avec le compte `www-data`.
Une instance utilisant un autre emplacement doit être déplacée explicitement
avec sa configuration et sa clé avant de démarrer cette version.

### Chemins natifs protégés et instances existantes

Sur une nouvelle installation, le TFTP se trouve dans
`/var/lib/pxe-tools-tftp`, les fichiers HTTP dans `/var/lib/pxe-tools-http`,
les rendus dans `/var/lib/pxe-tools-native/rendered` et la MOK dans
`/var/lib/pxe-tools-native/mok`.
La configuration dnsmasq générée reste dans ce répertoire root, hors de
`/etc/pxe-tools` qui est accessible en écriture à l'assistant web.
Un ancien `/etc/pxe-tools/dnsmasq.conf` est conservé lors d'une mise à niveau,
mais le service natif ne le lit plus.
La clé TLS native est conservée dans `/var/lib/pxe-tools-native/tls`, répertoire
root privé. Sur une instance antérieure avec `/var/lib/pxe-tools/tls`, le service
refuse de générer une nouvelle paire tant que l'ancienne n'a pas été copiée
explicitement. Arrêtez les services, vérifiez la sauvegarde de la paire puis
copiez `cert.pem` et `key.pem` vers le nouveau chemin avec les permissions
respectives `0644` et `0600`, toutes deux détenues par root. Conservez l'ancien
répertoire pour retour arrière et vérifiez le certificat présenté avant de
réactiver l'administration. Aucun certificat n'est déplacé automatiquement.

Sur l'ancienne instance native arrêtée, après une sauvegarde vérifiée, exécuter
en root seulement si la destination est absente :

```sh
set -eu
test ! -e /var/lib/pxe-tools-native/tls && test ! -L /var/lib/pxe-tools-native/tls
install -d -o root -g root -m 0700 /var/lib/pxe-tools-native/tls
install -o root -g root -m 0644 /var/lib/pxe-tools/tls/cert.pem /var/lib/pxe-tools-native/tls/cert.pem
install -o root -g root -m 0600 /var/lib/pxe-tools/tls/key.pem /var/lib/pxe-tools-native/tls/key.pem
cmp -s /var/lib/pxe-tools/tls/cert.pem /var/lib/pxe-tools-native/tls/cert.pem
cmp -s /var/lib/pxe-tools/tls/key.pem /var/lib/pxe-tools-native/tls/key.pem
python3 /opt/pxe-tools/scripts/validate-native-runtime.py tls /var/lib/pxe-tools-native/tls
```

Le fichier root `/var/lib/pxe-tools-native/runtime.env` transmet ces chemins
aux unités systemd. Le programme de préparation refuse tout chemin existant :
aucune donnée n'est remplacée, déplacée ou supprimée automatiquement.

Le répertoire `pxelinux.cfg` reste accessible en écriture au groupe du service
web pour supprimer immédiatement le menu d'une machine effacée ou fusionnée.
Le rendu du worker et ces suppressions sont coordonnés par un verrou protégé ;
les fichiers générés sont remplacés sans suivre de lien de destination. Un
compte web compromis peut néanmoins modifier les menus BIOS présents dans ce
répertoire : limitez l'accès à l'interface et protégez le réseau PXE. Les
chargeurs et les autres répertoires de la racine TFTP restent protégés.
Le fichier de verrou `.pxe-menu.lock`, placé à la racine TFTP et détenu par
root, coordonne les opérations concurrentes. Ne le supprimez pas pendant le
fonctionnement : son remplacement créerait un verrou différent de celui déjà
utilisé par les traitements en cours. En cas d'erreur de verrouillage,
contrôlez son propriétaire et les journaux des services avant toute intervention.

Une instance héritée sans ce marqueur conserve ses anciens chemins. Si ses
répertoires TFTP, HTTP, de rendus ou MOK, ou leurs parents, sont modifiables par
le service web, l'initialisation et les tâches natives refusent les écritures
privilégiées jusqu'à leur migration explicite.
Une migration demande une fenêtre d'arrêt et une sauvegarde chiffrée vérifiée
selon [la procédure de restauration](backup-restore.md), qui décrit une cible
neuve et ne constitue pas une procédure de migration en place validée.
Préparez une copie dans des emplacements protégés, sans écraser les anciens ; confirmez
la correspondance clé privée/certificat et l'empreinte de la MOK avec une
référence administrateur indépendante ou les clients déjà enrôlés. L'ancien
parent étant modifiable par le service web, sa seule présence n'établit pas
l'authenticité de sa MOK. Vérifiez les données restaurées et gardez les chemins
d'origine pour le retour arrière ; ne réactivez le PXE qu'après confirmation
explicite. Ne régénérez pas la MOK pour cette migration : les clients devraient
alors être réenrôlés.

## Proxy inverse

Le contrôle d'origine des formulaires accepte `X-Forwarded-Host` uniquement
lorsque le pair réseau qui se connecte à PHP figure dans la liste explicite
`AUTHENTIK_TRUSTED_PROXY_CIDRS`. Cette règle s'applique aussi à l'authentification
locale. La liste accepte des adresses ou CIDR IPv4/IPv6 séparés par des virgules ;
elle ne doit pas désigner les clients. Une liste vide, invalide ou attrape-tout
n'autorise aucun proxy.

Pour la configuration native, créez un override avec
`sudo systemctl edit pxe-tools-php.service`, en adaptant par exemple :

```ini
[Service]
Environment="AUTHENTIK_TRUSTED_PROXY_CIDRS=192.0.2.7/32"
```

Le proxy autorisé doit supprimer ou remplacer les en-têtes `X-Forwarded-Host`,
`X-Forwarded-Proto` et `X-Forwarded-User` fournis par ses clients. Limitez aussi
l'accès direct aux ports d'administration. Les essais couvrent les proxys
simulés ; ils ne constituent pas une validation d'un fournisseur SSO réel.

La connexion par un fournisseur OpenID Connect, sans authentification déléguée
au proxy, est décrite dans le [guide de connexion OpenID Connect](connexion-oidc.md).


## Métadonnées SBAT du GRUB signé

La construction de GRUB reprend la classification de base utilisée par le
bootstrap natif. Sur Zorin OS 18, `ID_LIKE` doit contenir le mot `ubuntu` et
`UBUNTU_CODENAME` doit désigner une base Ubuntu prise en charge ; le composant
SBAT attendu est alors `grub.ubuntu`. L'identifiant `zorin` ne désigne pas un
composant SBAT distinct dans les paquets Ubuntu utilisés par cet hôte.

Le helper extrait la section `.sbat` du GRUB signé fourni par la distribution
et exige toujours la correspondance exacte entre la version de son composant
Debian ou Ubuntu et celle du paquet de modules `grub-efi-amd64-bin` installé.
La version du paquet `grub-efi-amd64-signed` n'est pas utilisée comme version
des modules. Une base inconnue, un autre composant ou une autre version reste
refusé avant la génération et la signature MOK du chargeur personnalisé.
Le [manuel GNU GRUB](https://www.gnu.org/software/grub/manual/grub/html_node/Secure-Boot-Advanced-Targeting.html)
décrit l'inclusion de ces métadonnées par `grub-mkimage --sbat`.

## Fraîcheur des métadonnées Debian netboot

Sur Ubuntu 24.04 et Zorin OS 18 avec le paquet `debian-archive-keyring` version
`2023.4ubuntu1`, le worker utilise une copie du trousseau Debian 2025.1 fournie
par TWT Deploy, car la version Ubuntu ne reconnaît pas toutes les signatures
actuelles de Debian 13. Le [détail de sa provenance et de sa maintenance](../packaging/native/keyrings/README.md)
est conservé avec le trousseau. Un trousseau configuré explicitement via
`DEBIAN_ARCHIVE_KEYRING` reste prioritaire ; le système utilise sinon son propre
trousseau pour les autres versions du paquet. Aucun échec de signature n'est
contourné. Zorin indique que sa version 18 repose sur [Ubuntu 24.04](https://help.zorin.com/docs/apps-games/install-apps/).
La prise en charge complète de ces systèmes reste à valider avant annonce.

Pour le démarrage de clients Debian depuis un hôte Ubuntu ou Zorin OS 18, le shim Ubuntu ne
fait pas confiance à la signature Debian du noyau. Le worker prépare donc un
couple shim et MokManager Debian, sans installer leurs paquets ni modifier les
sources APT du système : il utilise un état APT temporaire et un trousseau
Debian explicite, valide les métadonnées et paquets, exige que les deux paquets
aient été construits avec la même version de shim, puis compare le shim au
fichier netboot couvert par les sommes de l'installateur Debian. Une erreur de
signature, de fraîcheur, de contenu ou de correspondance interrompt la mise à
jour avant remplacement du couple précédent. Pendant le bref remplacement des
deux fichiers, un client pourrait subir un échec de démarrage ; il ne faut pas
désactiver Secure Boot pour contourner cet échec. Si les archives Debian ne
sont pas disponibles, le renouvellement du couple ne peut pas être vérifié.

Avant de servir les fichiers de démarrage Debian, TWT Deploy vérifie la
signature de `InRelease`, la fraîcheur des champs authentifiés, puis les
empreintes des fichiers. Si `Valid-Until` existe, une date expirée est
refusée. Si ce champ est absent, les métadonnées dont la date dépasse 180 jours
sont refusées. Une date située à plus de cinq minutes dans le futur, absente,
malformée ou dupliquée est également refusée.

Cette vérification exige une horloge système fiable. La limite de 180 jours
est une politique de TWT Deploy : Debian ne garantit pas qu'une suite stable
sera actualisée dans ce délai. Si Debian ne republie pas à temps les
métadonnées stables, la récupération de l'image échouera jusqu'à leur mise à
jour ou à une évolution réfléchie de cette politique. Ce contrôle réduit la
fenêtre de rejeu sans garantir qu'une métadonnée signée encore acceptée
correspond à la toute dernière version disponible.


Le service HTTP PXE natif écoute uniquement sur l’adresse IPv4 `pxe_ip`
configurée pour l’interface PXE, ainsi que sur `127.0.0.1` pour les rappels
locaux de l’installation. Avant le démarrage, il vérifie que cette
adresse est effectivement présente sur l’interface, avec une attente maximale
de 30 secondes ; sinon, le démarrage refuse d’exposer les fichiers et le service DHCP/TFTP reste arrêté. Après
tout changement de réseau, appliquer la configuration via l’interface pour
recréer l’écoute. Un autre service lié à toutes les adresses sur le port 80
peut empêcher le démarrage : inspecter le conflit et le résoudre explicitement.
La liaison à une adresse ne filtre pas l’interface d’arrivée : un client d’un
autre réseau peut joindre cette adresse si elle est routée. Si l’adresse est
déplacée après le démarrage, le service ne le détecte pas automatiquement.
Utilisez un pare-feu restrictif et réappliquez la configuration après tout
changement réseau pour maintenir l’isolation souhaitée.

Pour une configuration héritée sans clés `pxe_interface` ou `pxe_ip` dans
SQLite, les trois services natifs HTTP PXE, dnsmasq et worker lisent également
le fichier optionnel protégé `/var/lib/pxe-tools-native/network.env`. Il peut contenir par exemple
`PXE_INTERFACE=eth1` et `PXE_IP=192.0.2.1` ; l’ancien nom `ORCHESTRATOR_IP`
reste accepté pour l’adresse. Une clé présente dans SQLite, même vide, prime
sur cet environnement. Un ancien override systemd attaché à un seul service
n’est pas transmis automatiquement aux autres : reporter ses valeurs réseau
dans ce fichier commun. Sans valeurs cohérentes le service HTTP refuse de
démarrer.

L'ancien fichier `/etc/pxe-tools/network.env` n'est plus chargé par les unités :
son répertoire parent est modifiable par le service web et ne peut pas servir
de source fiable pour l'environnement d'un processus privilégié. Après arrêt,
l'administrateur doit examiner les anciennes valeurs et reporter explicitement
uniquement les réglages requis dans le nouveau fichier root. Ne recopiez pas
automatiquement un fichier dont l'origine ou le contenu sont incertains.

Les réglages ACME du service (`PXE_ACME`, `PXE_ACME_EMAIL`,
`PXE_ACME_DIRECTORY_URL`, `PXE_ACME_CA_FILE` et `PXE_PUBLIC_HOST`) se placent
dans `/var/lib/pxe-tools-native/acme.env`. Au premier démarrage après la mise à
jour, ceux de l'ancien fichier `/etc/pxe-tools/acme.env` y sont repris ; ses
autres lignes ne le sont pas. L'ancien fichier est conservé mais n'est plus lu.
S'il n'appartient pas à root ou si un autre compte peut le modifier, il n'est pas
repris et le journal de `pxe-tools-init.service` l'indique : après avoir relu son
contenu, recopiez les réglages voulus dans le nouveau fichier (root, mode 0600),
puis redémarrez les services.
Pour revenir aux réglages de la console, videz le nouveau fichier.
