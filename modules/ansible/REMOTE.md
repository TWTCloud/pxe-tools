# Configurer un serveur que TWT Deploy n’a pas installé

Un VPS ou une machine déjà en service peut recevoir un playbook sans passer par
le démarrage réseau. TWT Deploy s’y connecte en SSH : la console n’a pas à être
joignable depuis Internet. Il faut le module Ansible activé et, sur le serveur,
`openssh-server`, `sudo` et Python 3.

Tout se commande sur le serveur TWT Deploy, sans la console :

```sh
sudo twt-deploy remote add vps-1 --address 192.0.2.10 --playbook web --group edge
sudo twt-deploy remote prepare vps-1
sudo twt-deploy remote show vps-1
sudo twt-deploy remote run vps-1
sudo twt-deploy remote log vps-1
```

`sudo twt-deploy remote` seul affiche toutes les commandes.

1. `add` enregistre l’adresse (IPv4, IPv6 ou nom DNS), le port, le compte, le
   playbook et le groupe. Le compte `root` est refusé. Les variables sont un
   objet JSON lu sur l’entrée standard : `--variables-stdin < variables.json`.
2. `prepare` affiche une commande à coller sur le serveur. Elle crée le compte,
   dépose la clé publique, autorise `sudo` sans mot de passe et affiche
   l’empreinte. Elle peut être relancée. `--from` limite la clé aux adresses
   d’où TWT Deploy se connecte : conseillé pour un serveur exposé.
3. La vérification contrôle la connexion, `sudo`, Python, le système et
   l’architecture. Elle part seule quand le serveur a pu déclarer son empreinte ;
   sinon, demandez-la avec `verify`.
4. `run` lance le playbook. Chaque relance est une nouvelle tâche ; `jobs`
   donne l’historique. Le mot de passe Vault se saisit dans la console ou avec
   `sudo twt-deploy remote vault < fichier`.

## Identité du serveur

TWT Deploy n’ouvre aucune connexion avant de connaître l’empreinte du serveur.
Dans l’ordre de préférence :

- **déclarée** : le serveur joint la console en HTTPS et transmet son empreinte,
  protégée par le code de la commande. Ce code dure une heure et sert une fois ;
- **recollée** : sinon, la commande affiche une ligne `pxe-identity …` à donner à
  `trust vps-1 --line '…'` ;
- **fournie** : `trust vps-1 --fingerprint SHA256:…`, avec l’empreinte
  qu’affiche l’hébergeur ;
- **première empreinte acceptée** : `trust vps-1 --accept-first-contact`. Rien ne
  prouve alors que le bon serveur répond. Ce choix se fait serveur par serveur et
  reste dans le journal d’accès avec son auteur.

Une empreinte différente bloque le serveur : plus aucune connexion ni exécution.
Vérifiez-la auprès du serveur ou de l’hébergeur, puis validez-la avec `trust`.
Aucune option ne désactive ce contrôle.

## Inventaire et approbation

Le serveur est ajouté à l’inventaire configuré, pour cette exécution seulement,
sous son nom et dans son groupe : il reçoit donc les `group_vars` et `host_vars`
du dépôt. Le playbook doit viser ce nom ou ce groupe dans `hosts:`. L’adresse, le
port, le compte et la clé viennent de la fiche ; si le dépôt les redéfinit pour ce
serveur, l’exécution est refusée.

L’approbation des sources et des variables, la limite de durée et le contrôle du
nom s’appliquent comme pour un redéploiement. L’approbation se donne dans la
console. Quand elle est exigée, un inventaire explicite hors du dépôt l’est aussi.

Une exécution garde une seule connexion SSH, rouverte si le serveur redémarre.
Les transferts de fichiers l’empruntent aussi et utilisent `dd` sur le serveur.
Ansible garde chaque fichier transféré en mémoire : pour un gros fichier, préférer
un téléchargement depuis le serveur (`get_url`). Le module `synchronize` n’est pas
pris en charge.
Déléguer une tâche à une autre machine par SSH n’est pas pris en charge : seule
la clé d’hôte du serveur visé est acceptée.

## Clé et retrait

La clé SSH des serveurs distants est distincte de celle des machines installées.
Elle est créée au premier ajout et chiffrée dans la base ; une
[sauvegarde](../../docs/backup-restore.md) complète la contient donc. Lors d’une
vérification ou d’une exécution, le worker la déchiffre en mémoire pour le
compte système dédié aux connexions SSH des serveurs distants. La mise à jour
conserve la clé déjà enregistrée.

`remove` retire la fiche et affiche la commande à lancer sur le serveur pour
retirer la clé et le droit `sudo`. Sans elle, le serveur accepte toujours la clé.
La réinitialisation de TWT Deploy efface la clé, sans toucher aux serveurs.

Pour remplacer la clé :

```sh
sudo twt-deploy remote renew-key
```

La commande crée une nouvelle clé et donne la liste des serveurs à préparer de
nouveau. Pour chacun, lancez `sudo twt-deploy remote prepare NOM` avec les mêmes
options `--from`, `--console` ou `--no-console` que la première fois, puis collez le
résultat sur le serveur : il pose la nouvelle clé et retire les anciennes. Jusque-là,
le serveur accepte encore l’ancienne clé et ne reçoit plus aucun playbook.
La commande est refusée tant qu’une tâche de serveur distant est en attente ou en cours.

Les sauvegardes faites avant le remplacement contiennent l’ancienne clé. En restaurer
une la remet en service : remplacez la clé de nouveau ensuite.

Pour corriger une fiche, retirez-la puis ajoutez-la de nouveau.
