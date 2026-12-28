# Module Ansible natif

Le socle TWT Deploy ne dépend pas d’Ansible. Le paquet additionnel
`twt-deploy-ansible` utilise `ansible-core` fourni par la distribution : aucun
conteneur supplémentaire n’est nécessaire. Le worker existant lance les
playbooks sous le compte système non privilégié `pxe-tools-ansible`. Son
répertoire personnel et son espace de travail sont sous
`/var/lib/pxe-tools-ansible` et restent présents après purge du module.

Le dépôt Git de l’espace de travail appartient à ce compte. S’il a été cloné par root
avec une version précédente, il lui est remis à la première utilisation ; les fichiers
que root garde privés ne changent pas. Un dépôt HTTPS privé demande des identifiants
lisibles par ce compte. Pour y lancer Git à la main, utilisez ce compte :

```sh
sudo -u pxe-tools-ansible git -C /var/lib/pxe-tools-ansible/workspace status
```

Après avoir configuré le dépôt APT selon le [README](../../README.fr.md#apt-sur-debian-13), installez le paquet facultatif :

```sh
sudo apt update
sudo apt install twt-deploy-ansible
sudo systemctl restart pxe-tools-worker.service
```

L’installation ne démarre ni ne redémarre le worker et n’active pas les
playbooks. Dans l’interface, ouvrez les paramètres Ansible, préparez les
playbooks et leurs accès, puis activez explicitement le module. Le worker
observe périodiquement le runtime ; il le vérifie à nouveau avant l’exécution.
Pour mettre à niveau ou retirer le module, arrêtez d’abord le worker :

```sh
sudo systemctl stop pxe-tools-worker.service
sudo apt remove twt-deploy-ansible pxe-tools-ansible
sudo systemctl start pxe-tools-worker.service
```

L’installation du module peut installer `ansible-core` depuis les dépôts de
la distribution configurés et authentifiés séparément. Sa suppression conserve
l’espace de travail et ne demande pas la suppression automatique d’Ansible Core.
Pour compiler localement un candidat sans le publier :

```sh
python3 packaging/native/build-local-ansible-package.py /chemin/absolu/nouveau.deb --release --version 0.1.0~beta2
```

La vérification du runtime refuse un exécutable Ansible non attribué au paquet
attendu et une base SQLite ou une clé principale accessible au compte
Ansible. Les permissions d’une base existante ne sont pas modifiées
implicitement. **Ces contrôles ne constituent pas un bac à sable** : un
playbook est du code de confiance, qui peut agir avec les droits et accès du
compte. Les journaux peuvent contenir des secrets ; utilisez `no_log` pour les
tâches sensibles. Préparez séparément les clés SSH et les identités d’hôtes
vérifiées. Le déverrouillage Vault dans l’interface est à usage unique et est
requis pour chaque exécution dans le parcours actuel.

Une configuration ou un redéploiement ne réussit que si au moins une tâche a
réussi sur la machine elle-même, nommée dans l’inventaire par son nom d’hôte.
Un `ansible-playbook` terminé sans erreur échoue donc quand sa ligne `hosts:`
ne vise pas la machine, ou quand celle-ci n’a exécuté que des tâches ignorées,
déléguées à un autre hôte, de collecte de faits (`setup`) ou locales (`debug`,
`assert`, `set_fact`, `ping`…). Le journal en donne la cause. Le worker ajoute
pour cela son greffon `pxe_provision_receipt` devant les chemins de greffons
que donne `ansible-config` : ceux de l’`ansible.cfg` du dépôt restent chargés.

Au bout de 30 minutes, TWT Deploy arrête les processus du playbook sur son
serveur et marque l’exécution en échec, après une installation comme à la
relance. Une commande déjà lancée sur la cible peut continuer sous Debian,
Enterprise Linux ou Windows Server. Consultez le journal Ansible, puis
vérifiez sur la cible que la tâche est terminée avant de relancer. Si le
playbook a délégué la tâche, vérifiez l’hôte où elle a été lancée. Laissez
toute mise à jour en cours se terminer.

Le nom d’hôte d’un appareil doit être celui d’une machine de l’inventaire :
le playbook n’agit que sur elle. Il ne contient que des lettres, chiffres, `.`,
`_` et `-`, et n’est ni `all`, ni `ungrouped`, ni `localhost`, ni `127.0.0.1`.
Un groupe peut porter le même nom qu’une machine, pas en tenir lieu. Le worker
le vérifie avec `ansible-inventory` avant chaque lancement et refuse sinon de
lancer le playbook. La console refuse ces noms à la saisie, ainsi que ceux des
groupes sans machine homonyme, tels que lus au dernier lancement.

Un redéploiement reçoit les mêmes variables que l’installation. Quand
l’approbation des sources est activée, il n’exécute que les fichiers approuvés
pour le rôle. Il est refusé tant que le dépôt a avancé depuis l’approbation, y
compris après un envoi reçu par le webhook : approuvez les fichiers, puis
relancez.

Le service web ne lit pas le clone des playbooks, privé au compte Ansible. Un
envoi limité à `host_vars/<machine>` relance cette machine. Un envoi de portée
globale, ou dont l’inventaire ou le playbook est illisible, relance tous les
appareils dont le redéploiement automatique est activé. Quand la portée n’a pas
pu être lue, le journal du service, la tâche et l’historique de chaque appareil
l’indiquent.

Avec l’approbation activée, installation et redéploiement exigent un inventaire
désigné par `ANSIBLE_INVENTORY`, placé **hors du dépôt cloné** : Ansible charge
les `group_vars` et `host_vars` voisins d’un inventaire et exécute un inventaire
exécutable, sans qu’aucun de ces fichiers soit approuvé.

Les variables supplémentaires s’approuvent aussi, dans les réglages Ansible :
la page liste celles des modèles et des appareils, et un Admin approuve leur
texte exact, rôle par rôle. Seul un objet JSON s’approuve, sans clé
`__ansible…` ; Ansible le reçoit réécrit en ASCII. Installation et
redéploiement sont refusés tant que leurs variables ne le sont pas. Des
variables saisies à la programmation d’une installation doivent d’abord figurer
dans un modèle. L’approbation porte sur le rôle et le texte, pas sur
l’appareil, et reste acquise ; retirer des variables n’en demande pas.

Le paquet refuse un compte préexistant dont le groupe principal n’est pas le
groupe dédié ou qui possède des groupes supplémentaires ; il ne modifie pas
ce compte. Cette vérification ne détecte pas tous les droits accordés par des
ACL, règles sudoers, polices d’accès ou services déjà présents :
l’administrateur doit vérifier ces accès sur une machine existante.

Les collections, les installations sur des cibles SSH réelles et les autres
versions de distribution nécessitent leurs propres validations. Le module et
le socle doivent être compatibles : ce paquet demande la branche 0.1 du socle.

Un serveur que TWT Deploy n’a pas installé se configure avec
[`twt-deploy remote`](REMOTE.md).
