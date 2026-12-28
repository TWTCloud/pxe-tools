# Donner à TWT Deploy accès à un dépôt GitHub privé

L’accès se règle dans le dépôt GitHub par une **clé de déploiement**. C’est une
autorisation de lecture pour le serveur TWT Deploy, limitée à ce dépôt. Il faut
avoir accès aux paramètres du dépôt et au terminal du serveur TWT Deploy.

## 1. Récupérer la clé publique du serveur

Si TWT Deploy dispose déjà d’une clé SSH pour ce dépôt, récupérez sa partie
publique (le fichier qui se termine par `.pub`). Pour une nouvelle installation
APT, exécutez ces commandes dans le terminal du **serveur TWT Deploy**.

```bash
sudo install -d -m 0700 /etc/pxe-tools/git
if ! sudo test -e /etc/pxe-tools/git/github_ed25519; then
    sudo ssh-keygen -q -t ed25519 -N '' -C pxe-tools-git -f /etc/pxe-tools/git/github_ed25519
fi
sudo cat /etc/pxe-tools/git/github_ed25519.pub
```

Copiez la ligne qui commence par `ssh-ed25519`. Le fichier sans `.pub` est la clé
privée. Gardez-le sur le serveur, dans son dossier protégé.

## 2. Autoriser la lecture sur GitHub

Dans votre dépôt, ouvrez **Settings → Deploy keys → Add deploy key**. Donnez-lui
un titre comme `TWT Deploy`, collez la ligne copiée et laissez **Allow write access**
décoché. Validez avec **Add key**. Une clé de déploiement est réservée à un seul
dépôt GitHub. [Documentation GitHub sur les clés de déploiement](https://docs.github.com/fr/authentication/connecting-to-github-with-ssh/managing-deploy-keys#deploy-keys)

## 3. Indiquer au serveur quelle clé utiliser

Sur une installation APT, vérifiez une première fois l’identité de `github.com`
depuis le serveur, avec la clé que vous venez d’autoriser.

```bash
sudo -H ssh -T -o StrictHostKeyChecking=ask -o HostKeyAlgorithms=ssh-ed25519 \
  -o IdentitiesOnly=yes -i /etc/pxe-tools/git/github_ed25519 git@github.com
```

Si SSH vous demande d’accepter le serveur, comparez l’empreinte affichée à
l’empreinte **Ed25519** publiée par GitHub et acceptez uniquement si elles sont
identiques. Une connexion réussie affiche un message d’authentification suivie
d’une mention indiquant que GitHub n’ouvre pas de terminal.
[Empreintes SSH officielles de GitHub](https://docs.github.com/fr/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints)

Pour une nouvelle clé sur une installation APT, lancez
`sudo systemctl edit pxe-tools-worker.service` et enregistrez ces lignes.

```ini
[Service]
Environment=PXE_GIT_SSH_KEY=/etc/pxe-tools/git/github_ed25519
```

Puis lancez `sudo systemctl restart pxe-tools-worker.service` quand aucune
installation PXE n’est en cours. Si votre installation définit déjà
`PXE_GIT_SSH_KEY`, utilisez le réglage existant. Avec Docker, la variable doit
indiquer le chemin de la clé dans le conteneur. Le service doit aussi disposer du
fichier `known_hosts` contenant l’identité vérifiée de GitHub.

## 4. Revenir dans l’assistant

Dans la page du dépôt GitHub, ouvrez **Code → SSH** et copiez l’adresse proposée.
Elle ressemble à `git@github.com:organisation/depot.git`. Collez-la dans
TWT Deploy ou utilisez le bouton **Utiliser l’adresse SSH de ce dépôt** si vous
avez déjà saisi son adresse GitHub. Cliquez ensuite sur **Vérifier le dépôt**.
TWT Deploy recherche la branche par défaut et les profils PXE qu’elle contient.
