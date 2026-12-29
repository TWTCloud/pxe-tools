# Qualification de TWT Status

Les images GHCR officielles de 1.4.0 et 1.5.0 couvrent Linux AMD64 et ARM64. La
version 1.4.0 est sous MIT ou Apache-2.0. La version 1.5.0 est sous AGPL-3.0-only
avec attribution dans la console. L’image officielle fournit l’interface et ses
mentions d’origine. [Images](https://github.com/orgs/TWTCloud/packages/container/package/twt-status) · [Licence 1.4.0](https://github.com/TWTCloud/twt-status/blob/v1.4.0/Cargo.toml) · [Licence 1.5.0](https://github.com/TWTCloud/twt-status/blob/v1.5.0/LICENSE) · [Attribution](https://github.com/TWTCloud/twt-status/blob/v1.5.0/LICENSE_ADDITIONAL_TERMS)

Le fichier de réglages active le mode auto-hébergé derrière la façade. La commande
amont `create-admin` crée le compte hors ligne et reçoit le mot de passe par un
fichier temporaire privé. La sauvegarde du dossier arrêté couvre SQLite, la clé
d’instance et le reste des données. La restauration doit vérifier la connexion et
retrouver les données après une écriture et un retour arrière. [Installation et sauvegarde](https://github.com/TWTCloud/twt-status/blob/v1.5.0/README.md)

Le formulaire de récupération de la version 1.5.0 dépend de la messagerie. La
commande embarquée ne permet pas à TWT Deploy de réinitialiser un compte sans
sa boîte mail. L’adaptateur reste en qualification jusqu’à ce qu’une version
amont fournisse ce parcours et qu’il soit essayé. [Commandes de la version 1.5.0](https://github.com/TWTCloud/twt-status/blob/v1.5.0/src/main.rs)
