# Applications fournies par TWT Deploy

Vous pouvez exécuter ce module depuis les sources avec Ansible Core. Ciblez
une seule machine amd64 ou arm64 et utilisez un compte qui peut devenir root.
Le module installe Docker et Compose depuis les dépôts de Debian 13, Ubuntu
24.04 et 26.04, ou Fedora 43 à 45. Il utilise `docker-compose` sur Debian
et `docker compose` sur Ubuntu et Fedora. Les montages portent l’option
`z` pour partager leur étiquette SELinux.

Sur Fedora, retirez `podman-docker` avant de lancer le playbook. Ce paquet
entre en conflit avec `docker-cli`. Podman peut rester installé.
Sur AlmaLinux, Rocky Linux, CentOS Stream et RHEL, les dépôts officiels ne
fournissent pas Compose. Vous pouvez y programmer un playbook personnel.

## Demander une action

Enregistrez la demande JSON sur le contrôleur avec les droits 0600. Par
exemple, pour une installation Nextcloud sur le réseau local de la cible :

~~~json
{
  "action": "install",
  "application": "nextcloud",
  "facade": {"mode": "lan", "bind": "192.168.10.20"},
  "settings": {
    "hostname": "fichiers.example.test",
    "admin_login": "gestionnaire",
    "admin_name": "Compte de gestion",
    "admin_email": "gestionnaire@example.test"
  }
}
~~~

~~~sh
ansible-playbook -i inventaire --limit cible modules/applications/applications.yml \
  -e applications_request=/chemin/prive/demande.json \
  -e applications_result=/chemin/prive/nouveau-resultat.json
~~~

| Action | Champs à fournir en plus de `action` et `application` |
| --- | --- |
| `install` | `settings`, `facade`. Vous pouvez choisir une `version` présente dans le catalogue. |
| `update` | La `version` est facultative. Sans elle, la version courante du catalogue est choisie. |
| `backup` | `backup`, chemin absolu d’un nouveau fichier sur la cible, hors des dossiers des applications. |
| `restore` | `backup`, chemin absolu sur la cible. Vous pouvez donner une `facade` adaptée à la nouvelle machine. Conservez le nom d’hôte de l’application et repointez son DNS. |
| `reset-access` | Aucun. |
| `remove` | `purge: true` si vous demandez d’effacer les données de l’instance. Les archives restent disponibles. |

Le résultat contient `address`, `version` et `changed` et, après la première
installation ou une réinitialisation, `access` avec l’identifiant et le
mot de passe. Récupérez cet accès depuis le fichier privé, supprimez le
fichier après lecture et changez le mot de passe à la première connexion.
Le moteur de TWT Deploy appliquera le stockage chiffré, l’expiration et
la remise unique lors de son raccordement au module.

Pendant l’exécution, le chemin du journal JSONL est indiqué sur la cible.
Chaque ligne a une clé `etape` (`machine`, `base`, `application`,
`certificat`, `controle`) et une clé `etat`. Ansible restitue les étapes
à la fin et retire le dossier temporaire de la cible. La fiche de l’application
affiche le chemin du journal technique si l’opération échoue.

## Paquet facultatif

Sur Debian 13, construisez le paquet de la même version que TWT Deploy avec
`python3 packaging/native/build-local-applications-package.py /chemin/pxe-tools-applications.deb --version VERSION`.
Il dépend de `pxe-tools-ansible` et fournit le catalogue et les playbooks sous
`/usr/share/pxe-tools/applications`. Le serveur vérifie leur empreinte avant
de transmettre une copie au worker. Si vous modifiez le module dans les sources,
actualisez `files.sha256` et reconstruisez le serveur avec le paquet.

## Choisir la façade

Gardez le même réglage de façade pour les applications de la machine. Donnez
à chacune son propre nom d’hôte.

- `{"mode":"public"}` utilise les ports 80 et 443 de la cible. Faites pointer
  le DNS vers la machine et laissez Caddy obtenir le certificat.
- `{"mode":"behind"}` écoute sur `127.0.0.1:8080`. Sur le serveur web qui
  termine HTTPS, transmettez les requêtes à cette adresse avec l’en-tête
  `Host` d’origine. Pour un serveur web distant, indiquez une adresse
  IPv4 privée de la cible dans `bind` et limitez l’accès au port 8080 à ce
  serveur.
- `{"mode":"lan","bind":"192.168.10.20"}` écoute sur l’adresse locale
  indiquée. Ajoutez la racine de Caddy à la liste des autorités de confiance
  de vos clients. Elle se trouve sur la cible dans
  `/var/lib/pxe-tools-applications/caddy/data/caddy/pki/authorities/local/root.crt`.

Caddy ouvre la route après le contrôle privé de l’application. Les images
applicatives et leurs bases n’ont aucun port publié.

## Données et catalogue

Les données sont dans `/var/lib/pxe-tools-applications/apps`. La sauvegarde
arrête les services le temps de copier ensemble les données, la base et la
configuration. Protégez ces archives comme les données de l’application.
Pour restaurer, transférez une archive de confiance en mode 0600 et donnez-en
la propriété à root sur la cible. Une mise à jour ou une restauration qui
remplace une instance garde une archive de retour arrière dans
`/var/lib/pxe-tools-applications/backups`. Après un retrait sans purge,
une installation réactive les données et le compte conservés.

Le contrat de formulaire est défini dans `application.schema.json`. Chaque
dossier sous `catalogue/` contient un `application.json` et l’adaptateur
de l’image. Le manifeste fournit une courte description et les titres des
volets dans `field_groups`. Un champ avec `group: null` s’affiche directement.
Pour le ranger dans un volet, indiquez une clé de `field_groups` dans `group`.
Vous pouvez ajouter un dossier sans modifier le module commun.
Les justificatifs de version et l’essai sur les deux architectures accompagnent
chaque mise à jour du catalogue.

Nextcloud emploie PostgreSQL 17, conformément à l’exemple PostgreSQL de son
image et à son emplacement de données. Dolibarr emploie MariaDB, moteur de
son installation et de ses migrations automatiques. DocuSeal emploie
PostgreSQL 18, comme son Compose officiel, et Valkey sur son réseau privé pour
les tâches asynchrones. Le script Rails de DocuSeal crée le compte, l’adresse,
le certificat de signature et le réglage de recherche utilisés par
`SetupController#create`, en une transaction avant le démarrage du service
web. L’image officielle fournit l’interface et ses mentions d’origine.

Nextcloud crée le premier compte avec `occ maintenance:install`, qui inclut
l’administrateur dans l’installation de la base. Pour les trois applications,
l’accès initial passe par un compte local. Le raccordement OpenID Connect
reste à qualifier pour Nextcloud et Dolibarr.
