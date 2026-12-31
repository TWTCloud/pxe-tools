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
locale et le pilotage d’un écran requièrent un essai dédié.
[Exploitation du contrôleur](https://github.com/TWTCloud/twt-cast/blob/v0.9.0-beta1/docs/exploitation.md#sauvegarde-et-restauration)

TWT Cast publie désormais un candidat Test Linux ARM64 par commit. L’image
`ghcr.io/twtcloud/twt-cast@sha256:55713eef189245e9be3d401f3847ed5e4be90905d00cc4adbf0e68a62325aa27`
du commit `d53de9c6` a été essayée sur deux VM Debian 13 distinctes du Mac
mini ARM64. Le premier compte et la réinitialisation du mot de passe ont
été vérifiés avant une sauvegarde à froid. Sur la seconde VM, la recette a
vérifié l’empreinte de l’archive, récupéré le certificat et le fichier témoin
et confirmé la connexion après redémarrage. Un second essai a remplacé cette
image par celle du commit `f1b36abf` au digest
`sha256:9315654b35dc67751186d4c5c3835c6245f7fd07d339f98a3facb1a4f8fa7eff`
en conservant le volume. Le certificat, le fichier témoin et le compte ont
survécu à la mise à jour puis à une restauration sur une seconde VM. La
recette du candidat utilise `application.arm64.json` pour ces deux builds
Test. `application.json` garde les deux versions historiques AMD64. Le
playbook contrôle la version annoncée au démarrage sur chaque architecture.
Sur ARM64, la recette a vérifié la réinitialisation de l’accès, le retour
arrière après mise à jour forcée en échec, les témoins SQLite et fichier et
la restauration sur une seconde VM après redémarrage de Docker.
[Premier build Test ARM64](https://github.com/TWTCloud/twt-cast/actions/runs/52981105070) · [Second build Test ARM64](https://github.com/TWTCloud/twt-cast/actions/runs/52985945078)
