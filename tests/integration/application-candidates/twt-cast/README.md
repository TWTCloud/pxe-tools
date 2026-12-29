# Qualification du contrôleur TWT Cast

Les images officielles 0.9.0-beta1 et 0.8.3-beta1 sont sous AGPL-3.0-only et
existent pour Linux AMD64. La version 0.8.3-beta1, dont la maintenance amont
est terminée, sert à reproduire la migration et son retour arrière sur un banc.
[Versions et licences](https://github.com/TWTCloud/twt-cast/releases/tag/v0.9.0-beta1) · [Provenance des images](https://github.com/TWTCloud/twt-cast/blob/v0.9.0-beta1/release/public-promotions.json)

Le contrôleur utilise son propre certificat HTTPS. Le proxy interne Caddy
vérifie ce certificat et le nom du contrôleur. Le contrôleur reste sur le
réseau privé de son application. Après la création du premier compte par la
commande amont, la façade bloque `/setup` et `/signup`. La commande de
réinitialisation conserve le second facteur.

La sauvegarde du dossier arrêté contient SQLite, le certificat et les clés.
La commande amont `restore-invalidate` ferme les accès issus d’une sauvegarde
avant le redémarrage du contrôleur restauré. L’agent d’affichage, la découverte
locale et le pilotage d’un écran requièrent un essai dédié. Une image officielle
ARM64 et une recette sur les deux architectures sont nécessaires avant l’entrée
au catalogue. [Exploitation du contrôleur](https://github.com/TWTCloud/twt-cast/blob/v0.9.0-beta1/docs/exploitation.md#sauvegarde-et-restauration)
