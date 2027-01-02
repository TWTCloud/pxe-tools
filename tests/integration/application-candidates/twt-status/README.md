# Qualification de TWT Status

Les images GHCR officielles couvrent Linux AMD64 et ARM64. Depuis la version
1.5.0, TWT Status est sous AGPL-3.0-only avec attribution dans la console.
L’image fournit l’interface et ses mentions d’origine.
[Images](https://github.com/orgs/TWTCloud/packages/container/package/twt-status) · [Licence 1.5.0](https://github.com/TWTCloud/twt-status/blob/v1.5.0/LICENSE) · [Attribution](https://github.com/TWTCloud/twt-status/blob/v1.5.0/LICENSE_ADDITIONAL_TERMS)

Le fichier de réglages active le mode auto-hébergé derrière la façade. La commande
amont `create-admin` crée le compte hors ligne et reçoit le mot de passe par un
fichier temporaire privé. La sauvegarde du dossier arrêté couvre SQLite, la clé
d’instance et le reste des données. La restauration doit vérifier la connexion et
retrouver les données après une écriture et un retour arrière. [Installation et sauvegarde](https://github.com/TWTCloud/twt-status/blob/v1.5.0/README.md)

Le catalogue propose la version stable 1.5.0 et sa version précédente 1.4.0.
Les deux utilisent le formulaire de récupération par messagerie. La recette
vérifie que TWT Deploy refuse la réinitialisation locale et que le mot de passe
en place ouvre toujours la session.

La recette précédente a couvert la mise à jour vers `1.6.0-test.723`, où TWT
Deploy utilise `reset-admin-password` avec un fichier 0600 temporaire pour un
administrateur local actif. Cette commande conserve le second facteur et ferme
les sessions existantes. L’adaptateur la garde pour la prochaine version
stable. À son entrée au catalogue, la recette devra de nouveau contrôler le
refus de l’ancien mot de passe et la révocation de la session ouverte.
[Réinitialisation locale](https://github.com/TWTCloud/twt-status/pull/246) · [Publication Test](https://github.com/TWTCloud/twt-status/actions/runs/52984307298)
