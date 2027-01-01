# Recette Vaultwarden

La recette utilise Vaultwarden 1.38.0 et son client Web livré, avec deux comptes de test sur un banc isolé. Le premier compte crée ses clés pendant l'inscription sur invitation. Le deuxième compte accepte le rôle de contact de confiance. La recette vérifie la récupération d'une note personnelle et de sa pièce jointe sur une VM vierge.

## Préparer le banc

- Utiliser deux VM Debian 13 jetables de même architecture. Prévoir Docker et garder les ports de l'application et de Mailpit en boucle locale. Le client Web requiert HTTPS, y compris pour la connexion sur `localhost`.
- Configurer Vaultwarden avec `DOMAIN=https://localhost:8760`, `SIGNUPS_ALLOWED=false`, `INVITATION_ORG_NAME=Qualification` et `EMERGENCY_ACCESS_ALLOWED=true`. Pointer SMTP vers un Mailpit sans relais et publier son interface de test sur le port 8761. Prévoir un jeton de test pour la page d'administration sur la première VM.
- Fournir un certificat éphémère pour `localhost` et calculer l'empreinte SHA-256 de sa clé publique au format SPKI. Présenter cette empreinte au navigateur dans `VAULTWARDEN_TLS_SPKI`. Les deux ports doivent être accessibles depuis le poste qui lance Chromium, par des redirections SSH en boucle locale.
- Installer `playwright-core` 1.66.1 dans un environnement de test. Vérifier que Chromium est disponible. La recette accepte le chemin d'un navigateur existant dans `VAULTWARDEN_BROWSER`.

Les images de la recette sont épinglées à leurs index multiarchitecture.

| Image | Index OCI |
| --- | --- |
| `vaultwarden/server:1.38.0` | `sha256:56a42f2a8c00a9cdc4ba9e4bcbbe752799d2fa602544b380aa487ca1013ff950` |
| `axllent/mailpit:v1.35.1` | `sha256:1f1a10999bb1ff72519f4d2693b1e08d878dd90f3beeb6abb5ecf1889f960721` |

## Exécuter la recette

Définir `VAULTWARDEN_ORIGIN=https://localhost:8760`, `VAULTWARDEN_MAILPIT_ORIGIN=http://localhost:8761` et `VAULTWARDEN_FIXTURE_STATE` vers un fichier à créer dans le répertoire privé du banc. Définir `VAULTWARDEN_ADMIN_TOKEN_FILE` vers le fichier du jeton de test pour la phase initiale. Lorsque Playwright est installé hors de l'arborescence, donner le chemin absolu de son `package.json` dans `VAULTWARDEN_PLAYWRIGHT_PACKAGE`.

1. Sur la première VM, lancer `node qualification.mjs seed`. Les comptes utilisent des adresses réservées à la recette. Le propriétaire crée une note et envoie un fichier binaire aléatoire. Une nouvelle session vérifie l'ouverture de la note et les octets du téléchargement. Le contact demande l'accès et le propriétaire l'approuve pendant que son compte est encore accessible.
2. Arrêter Vaultwarden avant d'archiver la totalité de son volume `/data`. Conserver l'archive en mode 0600 et calculer son empreinte SHA-256. Sur la seconde VM, vérifier cette empreinte et restaurer l'archive dans un volume vide avec les permissions d'origine. Le chemin couvre SQLite, les clés du serveur et les pièces jointes. Rouvrir l'application avec le même `DOMAIN` et déplacer les redirections vers la deuxième VM.
3. Lancer `node qualification.mjs recover`. Depuis une nouvelle session, le contact récupère le coffre avec un nouveau mot de passe. Le test vérifie le refus de l'ancien mot de passe et compare le texte, le nom du fichier et chaque octet du téléchargement obtenu avec le nouveau.
4. Redémarrer Docker sur la VM de restauration et lancer `node qualification.mjs verify`. Retirer les VM et les fichiers privés du banc après la vérification.

Le fichier d'état du test est créé en mode 0600 et contient des mots de passe et des données jetables qui permettent les comparaisons entre phases. Le conserver uniquement le temps de l'essai. Le service TWT Deploy n'intervient dans aucune de ces étapes.

## Portée de la récupération

Le parcours utilise l'accès d'urgence de type **Takeover** avec un contact désigné et confirmé avant toute perte d'accès. Le contact acquiert la capacité de changer le mot de passe maître. Le protocole du client lui permet de conserver l'accès aux données du coffre personnel. Le propriétaire approuve manuellement la demande dans la recette. L'activation automatique au terme du délai de sept jours configuré par défaut reste à vérifier. La prise de contrôle désactive les méthodes de double authentification du propriétaire et peut retirer ses adhésions à des organisations qu'il ne possède pas. Le choix du contact et le traitement de ces effets relèvent de l'opérateur. [Accès d'urgence](https://bitwarden.com/help/emergency-access/) · [Comportement de Vaultwarden 1.38.0](https://github.com/dani-garcia/vaultwarden/blob/1.38.0/src/api/core/emergency_access.rs)

Une offre de catalogue doit définir l'invitation initiale et la configuration SMTP, ainsi que l'accord explicite du propriétaire sur son dispositif de récupération. Une organisation peut préférer la récupération de comptes par une politique d'organisation et des responsables habilités. Cette recette couvre la récupération par contact de confiance d'un coffre personnel. [Invitation Vaultwarden](https://github.com/dani-garcia/vaultwarden/wiki/Disable-registration-of-new-users) · [Sauvegarde Vaultwarden](https://github.com/dani-garcia/vaultwarden/wiki/Backing-up-your-vault) · [Récupération d'organisation](https://bitwarden.com/help/account-recovery/)
