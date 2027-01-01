# Plan : provisionner une machine que TWT Deploy n'a pas installée

État du code lu le 25 décembre 2026 : `main` au commit `fd586bc`, console React à la tête de pile
`feat/console-disques-sans-serie` (#447). Audit par lecture : rien n'a été compilé ni essayé.

> **Depuis cet audit** : le lot 0 (#454, #459, #462) et le moteur des lots 1 et 2 (#473,
> [`REMOTE.md`](../modules/ansible/REMOTE.md)) sont dans `main`. Le tableau de l'existant et les défauts
> ci-dessous décrivent l'état d'avant. Pour l'accès à un serveur existant et la vérification de son identité,
> la section [« Ajouter un serveur existant »](plan-images-et-sans-pxe.md#ajouter-un-serveur-existant--parcours-sans-friction),
> décidée le 26 décembre 2026, prévaut sur ce plan (mot de passe saisi une fois, première empreinte acceptée
> sur demande explicite).

## Recettes de la limite Ansible

La limite actuelle arrête le playbook et ses processus sur le serveur TWT Deploy au bout de 30 minutes.
Une commande déjà lancée sur la cible peut se poursuivre. Le suivi de son arrêt est dans [#475](https://github.com/TWTCloud/twt-deploy/issues/475).

- Sur Debian 13.7 ARM64, avec les paquets Test de `ed81e2b9`, la coupure de la seule connexion SSH de la
  première cible fait terminer son playbook avec `UNREACHABLE` (code 4). Le même worker prend ensuite la
  cible suivante et termine son playbook avec succès. Les états de fin d’installation ont été préparés
  pour cette recette, avec des sondes SSH courtes pour borner le délai.
- Sur AlmaLinux 10.3 ARM64 avec SELinux `Enforcing`, un playbook lancé par SSH a démarré une unité systemd
  transitoire limitée à huit secondes. L’expiration arrête son processus et son enfant dans une autre
  session qui appartient au même cgroup. Un témoin et une unité DNF dans leurs propres cgroups restent
  actifs. DNF installe ensuite un paquet signé avec succès.
- Sur AlmaLinux 10.3 et Debian 13.8 ARM64, les scripts d’installation de paquets locaux de recette
  sont restés actifs pendant l’expiration d’une unité systemd distincte. DNF et APT ont terminé avec
  le code 0, puis `rpm -V` et `dpkg --verify` ont réussi. Les mesures couvrent une transaction en cours
  et un témoin dans leurs propres unités systemd.
- Sur Windows Server 2025 AMD64 avec OpenSSH et PowerShell, deux essais Ansible depuis macOS, sans
  pseudo-terminal ni multiplexage, ont arrêté respectivement le client SSH et les processus locaux
  du playbook. La commande PowerShell distante est restée active et a atteint sa fin normale environ
  71 secondes après chaque coupure. Un descendant a continué à écrire pendant l’exécution du parent
  et un témoin indépendant sous SYSTEM a continué au-delà.
- Sur Debian 13.8 ARM64, le worker du paquet Test de `ed81e2b9` a arrêté un playbook à la limite
  produit de trente minutes. Les jalons du job sont espacés de 1 800 secondes. Le même worker a pris
  la tâche suivante une seconde après et l’a terminée avec succès. Une sonde SSH a constaté que
  la commande distante du premier playbook ne tournait plus à la fin de cet essai. La fréquence
  de prise de file du banc était d’une seconde et le délai produit était intact.

L’activation d’une limite distante et le périmètre des rôles concernés restent à décider.

## Le besoin

Aujourd'hui, TWT Deploy installe une machine puis lui applique un playbook Ansible. On veut aussi appliquer un
playbook à un serveur déjà installé (VPS livré par un hébergeur, serveur existant), en s'y connectant en SSH.

## Recommandation

**Un ajout minimal dans TWT Deploy** : déclarer un serveur par son adresse, le préparer avec une commande à
coller, lui appliquer un playbook, relire le journal et relancer. L'exécution existe déjà ; il manque surtout la
déclaration du serveur et la vérification de son identité.

Trois limites sont proposées au périmètre demandé :

- **On choisit un playbook, pas un modèle.** Un modèle décrit surtout l'installation : disques, réseau, comptes,
  paquets. Sur un serveur existant, seuls son playbook et ses variables ont un effet. Proposer « appliquer le
  modèle » laisserait croire que le reste l'est aussi. On pourra préremplir le playbook depuis un modèle.
- **Pas de mot de passe dans TWT Deploy.** La commande de préparation se colle dans la session SSH ou la console
  web de l'hébergeur. TWT Deploy ne voit jamais le mot de passe `root`.
- **Pas de copie de Semaphore** : ni projets, ni planification, ni Terraform. Rien dans le besoin ne les demande.

Un correctif doit passer avant : le redéploiement actuel ignore les variables et l'approbation des
sources (voir [Défauts constatés](#défauts-constatés-dans-lexistant)).

## 1. Ce qui fonctionne aujourd'hui

| Étape | Comportement | Fichiers |
|---|---|---|
| Module | Paquet facultatif `twt-deploy-ansible`, qui utilise l'`ansible-core` de la distribution. Avec Docker, un volume préparé à part. | [`NATIVE.md`](../modules/ansible/NATIVE.md), [`README.md`](../modules/ansible/README.md), `packaging/native/build-local-ansible-package.py` |
| Déclenchement | Trois voies : fin d'installation PXE, bouton « Redéployer » ou « Réessayer », webhook GitHub pour les machines qui l'ont activé. | `server/src/worker/ansible.rs`, `server/src/web/device_ansible.rs`, `server/src/web/ansible_webhook.rs` |
| File d'attente | Le worker Rust choisit la tâche puis appelle Python pour lancer le playbook. **Une seule tâche à la fois.** | `server/src/worker/service.rs`, `app/worker.py` (`rust_worker_step`) |
| Playbooks | Dossier local, ou dépôt Git mis à jour avant chaque exécution. Le nom choisi désigne `playbooks/<nom>.yml`, ou une entrée du profil du dépôt. | `app/worker.py` (`git_pull_workdir`, `_repository_playbook`) |
| Approbation | En option, un administrateur approuve l'empreinte exacte des fichiers. Le contenu approuvé est lié à l'installation. | `app/ansible_approved_sources.py`, `server/src/web/devices/approved_sources.rs` |
| Inventaire | **TWT Deploy n'en crée pas.** Il vient du dépôt, de son `ansible.cfg` ou d'`ANSIBLE_INVENTORY`. La machine doit y figurer sous son nom d'hôte, passé à `--limit`. | `app/worker.py` (`run_playbook`, `run_ansible_redeploy_job`) |
| Clé SSH | Une clé privée commune, `~/.ssh/ansible_automation`, préparée par l'administrateur. L'installation dépose la clé publique et crée un compte avec `sudo` sans mot de passe. | `server/src/web/ansible_settings.rs`, `server/src/preseed.rs` |
| Clé d'hôte | Un serveur inconnu est refusé. Windows transmet sa clé, qui est enregistrée automatiquement. Debian ne transmet que son empreinte, notée dans le journal : `known_hosts` reste à préparer. | `app/worker.py` (`trust_windows_host_key`), `server/src/install.rs` |
| Exécution | Sous un compte sans privilèges, qui ne doit pouvoir lire ni la base ni la clé maîtresse. | `app/worker.py` (`resolve_ansible_runtime`) |
| Résultat | Un playbook terminé sans erreur mais sans action sur la machine est déclaré en échec. | `app/callback_plugins/pxe_provision_receipt.py` |
| Journaux | `installations.ansible_log` après une installation, `init_jobs.log` pour un redéploiement. | `app/db/schema.sqlite.sql` |
| Secrets | Le mot de passe Vault est demandé **à chaque exécution**, même sans secret, et transmis en mémoire. Jeton GitHub et secret du webhook sont chiffrés en base. | `app/ansible_vault.py`, `server/src/instance_secrets.rs` |

Dans la console React, les réglages Ansible et les commandes de la fiche sont écrits
(`server/src/web/console_api/ansible.rs`, `console/src/reglages/ansible.tsx`, `console/src/pages/fiche.tsx`,
arrivés avec #416), mais non fusionnés. Ils reprennent les mêmes règles.

### Défauts constatés dans l'existant

Ces trois points viennent de la lecture de `run_ansible_redeploy_job` et de `run_playbook`. Ils sont à confirmer
par un test avant correction.

1. **Le redéploiement oublie les variables.** L'installation passe `ansible_extra_vars` au playbook, pas le
   redéploiement. Le même playbook peut donc donner un résultat différent.
2. **Le redéploiement contourne l'approbation des sources.** Il exécute le contenu courant du dépôt, même quand
   l'approbation est exigée. Avec le webhook, un envoi sur la branche suffit.
3. **Après une installation, le playbook n'a pas de durée maximale.** Bloqué, il retient toute la file. Le
   redéploiement s'arrête à 30 minutes.

## 2. Réutiliser, adapter, ajouter

**Réutilisable tel quel** : le module et son compte isolé, la synchronisation Git, le choix du playbook, le contrôle
de l'action réelle, le journal en direct, le mot de passe Vault, le droit « Exécuter des opérations Ansible »
et la sauvegarde des clés SSH ([`backup-restore.md`](backup-restore.md)).

| Sujet | Aujourd'hui | À faire |
|---|---|---|
| Machine sans adresse MAC | `machines.mac` est obligatoire et unique ; démarrage, installation et effacement s'en servent. | **Ajouter** une table `remote_hosts`. Ne pas inventer de fausse adresse MAC. |
| Playbook sans installation | Le rôle n'est lu que dans `install_config_json`, écrit par une installation. | **Ajouter** playbook et variables au serveur distant. |
| Exécution | `run_ansible_redeploy_job` ne dépend déjà d'aucune installation. | **Adapter** : en extraire l'exécution commune aux deux sortes de machines. |
| Inventaire | À écrire à la main dans le dépôt. | **Ajouter** un inventaire temporaire avec nom, adresse, port, compte et groupe éventuel. |
| Première connexion | La clé est déposée par l'installation. | **Ajouter** la commande de préparation. |
| Clé d'hôte | Fichier préparé à la main pour Linux. | **Ajouter** la comparaison d'empreinte et un `known_hosts` propre aux serveurs distants. |
| VPS par Internet | La connexion part du serveur PXE. | **Adapter** : adresse IPv4, IPv6 ou nom, port libre, délai de connexion court. Rien à ouvrir vers TWT Deploy. |
| `sudo` | Sans mot de passe sur les machines installées. | **Ajouter** le compte par la commande de préparation et vérifier `sudo -n`. |
| Compte `root` | Refusé comme compte cible. | **Garder** ce refus. |
| Système | Connu par l'inventaire PXE. | **Ajouter** la lecture de `/etc/os-release`, de l'architecture et de la présence de Python. |
| Historique et relance | `init_jobs` garde chaque redéploiement ; « Réessayer » exige une installation. | **Adapter** : lister les tâches du serveur ; relancer crée une nouvelle tâche. |

**Pourquoi une table séparée.** `machines` alimente le démarrage réseau et l'effacement de disques. Un VPS absent de cette
table ne peut pas recevoir ces ordres par erreur. La rendre compatible demanderait de revoir chaque usage de
l'adresse MAC, sans bénéfice pour ce besoin. La console peut afficher les deux listes côte à côte.

**Inventaire.** Ansible accepte plusieurs inventaires, et la dernière définition l'emporte
([documentation](https://docs.ansible.com/ansible/latest/inventory_guide/intro_inventory.html)). Passer
l'inventaire temporaire avec `-i` remplace celui configuré par défaut : il faut donc transmettre les deux. Un
playbook qui vise `hosts: web` n'atteindra le serveur que s'il est dans le groupe `web`. D'où le champ
facultatif « groupe ». Le contrôle existant signale déjà une cible manquée.

### Parcours proposé

1. **Ajouter un serveur** : nom, adresse, port, playbook, variables et groupe facultatifs.
2. **Préparer** : la console affiche une commande à coller sur le serveur. Elle crée le compte technique, ajoute la
   clé publique, autorise `sudo` et affiche l'empreinte du serveur. Elle peut être relancée sans dommage.
3. **Vérifier** : TWT Deploy lit l'empreinte par le réseau et la montre. On la compare à celle affichée sur le
   serveur, puis on confirme. La connexion, `sudo`, Python et le système sont ensuite contrôlés.
4. **Provisionner** : même suivi que pour une machine PXE. Relancer reste possible.

Si l'empreinte change plus tard, l'exécution est refusée jusqu'à une nouvelle vérification.

**Mot de passe, plus tard si nécessaire.** Il servirait une seule fois à déposer la clé et ne serait jamais
enregistré. OpenSSH sait le recevoir d'un programme avec `SSH_ASKPASS_REQUIRE=force`
([manuel](https://man.openbsd.org/ssh.1)). L'empreinte devrait être vérifiée avant l'envoi, sinon le
mot de passe pourrait partir vers un autre serveur.

## 3. Risques nouveaux

Le serveur PXE est aujourd'hui un outil de réseau local. Il détiendrait des accès administrateur à des machines
exposées sur Internet. **S'il est compromis, elles le sont aussi.**

| Risque | Mesure proposée | Lot |
|---|---|---|
| Une clé unique ouvre le parc local et les serveurs distants | Une seconde clé, réservée aux serveurs distants | 1 |
| Vol de la clé : elle est lisible par le compte qui exécute les playbooks | Limiter la clé à l'adresse publique du serveur PXE (`from=`) si elle est fixe ; documenter le remplacement et la révocation | 2 |
| Un playbook malveillant ou modifié agit partout | Approbation des sources appliquée à **toutes** les exécutions | 0 |
| Un envoi Git modifie des serveurs exposés sans relecture | Pas de redéploiement automatique pour les serveurs distants | 1 |
| Un autre serveur se fait passer pour le VPS | Empreinte comparée à l'ajout, puis refus de tout changement | 2 |
| Un secret apparaît dans le journal ou dans les variables | Variables masquées dans la commande ; rappel de `no_log` et de Vault dans l'écran | 1, 3 |
| Une sauvegarde contient les clés | Déjà signalé dans la documentation ; à rappeler pour la seconde clé | 1 |
| Un serveur lent bloque les installations | Délai de connexion et durée maximale pour chaque exécution | 0, 1 |

Ajouter ou supprimer un serveur distant demande un administrateur. Lancer un playbook demande le droit Ansible
existant. Supprimer la fiche ne retire pas la clé du serveur : l'écran doit le dire et donner la commande.

Ces mesures réduisent le risque sans l'annuler : `sudo` sans mot de passe donne tous les droits à qui détient
la clé. La console TWT Deploy ne doit pas être exposée sur Internet.

## 4. Semaphore UI et les trois voies

Vérifié le 25 décembre 2026 :

- **Licence** : MIT ([fichier `LICENSE`](https://github.com/semaphoreui/semaphore/blob/develop/LICENSE)). Dernière
  version : 2.20.26, du 16 décembre 2026.
- **Édition sans frais** : Ansible, Terraform, OpenTofu et scripts, inventaires, modèles de tâches, planification,
  clés chiffrées, droits par projet, historique et API. La connexion OIDC ou LDAP et la double
  authentification sont dans l'offre payante, à partir de 20 $ par mois ([tarifs](https://semaphoreui.com/pricing)).
- **Raccordement possible** : l'API lance une tâche avec un modèle, un inventaire et une limite
  ([`api-docs.yml`](https://github.com/semaphoreui/semaphore/blob/v2.20.26/api-docs.yml)).
- **Point d'attention** : Semaphore lance Ansible avec `ANSIBLE_HOST_KEY_CHECKING=False` par défaut
  ([`AnsiblePlaybook.go`](https://github.com/semaphoreui/semaphore/blob/v2.20.26/db_lib/AnsiblePlaybook.go)).
  L'identité du serveur n'est donc pas vérifiée sans réglage. TWT Deploy fait l'inverse.
- **Sécurité** : cinq avis publiés entre juillet et novembre 2026, dont un critique
  ([avis](https://github.com/semaphoreui/semaphore/security/advisories)). C'est un service de plus à tenir à jour.

| | A. Ajout minimal | B. Équivalent complet | C. Raccordement à Semaphore |
|---|---|---|---|
| Répond au besoin | Oui | Oui, bien au-delà | Oui |
| Travail | Moyen | Très grand, puis entretien continu | Moyen, plus un service à exploiter |
| Pour l'utilisateur | Un seul outil | Un seul outil, plus complexe | Deux consoles, deux jeux de comptes et de clés |
| Clé d'hôte | Vérifiée | À construire | À régler dans Semaphore |
| Planification, projets, Terraform | Non | Oui | Oui |
| Risque principal | Le périmètre grossit peu à peu | Refaire un produit existant | Dépendre de l'API et des versions d'un autre produit |

**Voie A retenue.** Elle réutilise l'exécution, les journaux et les droits déjà écrits. La voie B refait un outil libre qui
existe. La voie C ajoute un service pour éviter une table et deux écrans.

**Quand changer d'avis.** Si la planification, plusieurs équipes ou Terraform deviennent nécessaires, installer Semaphore **à côté**
et lui donner le même dépôt de playbooks. Aucun raccordement n'est requis pour cela. Et pour un ou deux VPS par
an, lancer `ansible-playbook` depuis un poste suffit : ce développement ne se justifie que si l'usage est régulier.

## 5. Lots

Tailles relatives : S (petit), M (moyen).

| Lot | Contenu | Taille | Dépend de |
|---|---|---|---|
| **0. Corriger le redéploiement** | Variables transmises, approbation des sources respectée, durée maximale partout. Utile même sans la suite. | M | `main` |
| **1. Serveur distant dans le moteur** | Table `remote_hosts`, seconde clé, inventaire temporaire, tâche `remote:provision:<id>`, exécution commune, historique. | M | 0 |
| **2. Préparer et vérifier** | Commande de préparation, empreinte, `known_hosts` séparé, contrôle de `sudo`, de Python et du système. | M | 1 |
| **3. Écrans** | API de la console, ajout, vérification, fiche, lancement, relance et retrait. | M | 2 et pile de la console |
| **4. Essais réels et documentation** | Une machine AMD64, une ARM64, puis un VPS réel. Empreinte modifiée, `sudo` refusé, coupure pendant l'exécution. | S | 3 |

Hors de ce plan, à ouvrir seulement sur demande : mot de passe à usage unique, serveurs Windows distants,
redéploiement automatique, exécution de plusieurs playbooks à la fois.

### Dépendance envers la console

La pile compte 21 PR en brouillon, de #409 à #447. Elle modifie `device_ansible.rs` et ajoute
`console_api/ansible.rs`, mais ne touche ni `app/worker.py`, ni le schéma, ni `server/src/worker/`.

- **Lots 0 à 2** : ils partent de `main` sans attendre. Le lot 0 doit éviter `device_ansible.rs` autant que
  possible et corriger dans le worker.
- **Lot 3** : il attend la fusion de la pile, au moins #416 (Ansible) et #432 (appareils). L'empiler au-dessus de #447
  allongerait une pile déjà longue.
- **Pas d'écran dans l'ancienne console** : elle doit être retirée. Le lot 3 est donc le premier visible.

## Décisions attendues

1. **Accepter ou non que le serveur PXE détienne des accès à des machines exposées sur Internet.** C'est le vrai choix ;
   sans cet accord, s'arrêter au lot 0.
2. **Valider la voie A**, avec un playbook choisi directement et une commande à coller plutôt qu'un mot de passe saisi.
