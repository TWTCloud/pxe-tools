# Recette Hyper-V PC HP du garde-disque Debian amd64

Le candidat applicatif de la PR #246 est `870d61a28420bc2d6fa4067d22613a1d624f67ee`. Le serveur PXE et la VM cliente ont des rôles séparés. Réutiliser la même VM cliente nommée, le switch de test et les deux disques de recette. Effectuer les cas en série. L’ancien mode GitHub Actions de ce lot est retiré. Les contrôles sans VM peuvent tourner sur GitHub Actions.

## Rendre le banc admissible

- Relever les UUID Hyper-V du serveur de test et du client, la génération/architecture du client, sa seule MAC de recette, les rattachements, le type et l’ID du switch ainsi que tous ses ports. Relever les deux VHDX de recette avec leur chemin, leur identifiant, leur chaîne de différenciation et leur emplacement contrôleur. Vérifier depuis Discovery puis dans d-i les deux WWID NAA réellement lus et les attributs `MSFT / VIRTUAL DISK`. Le nom VHDX sert uniquement au repérage sur l’hôte.
- Exiger un segment de recette sans pont ni relais DHCP/PXE vers le parc. Le VLAN 10 du switch Ethernet externe ne fournit pas cette preuve. La seule carte de recette du client et l’interface de recette du serveur sont les seuls ports invités autorisés sur ce segment. Si le serveur a une interface de gestion, établir qu’il ne route ni ne relaie entre ces interfaces. Vérifier un seul répondeur. Préparer sur ce réseau un miroir Debian Trixie signé et accessible depuis d-i, avec les udebs nécessaires.
- Réserver le seul client avec sa MAC (bail et offre PXE), utiliser un menu BIOS individuel, et limiter les chemins TFTP et HTTP de la recette à ce client sur le segment de test. Vérifier l’absence du profil de recette dans le menu générique et son refus depuis une autre identité avant toute confirmation. Le calque recontrôle également l’unique MAC et les deux WWID avant d’appeler le garde. Un écart laisse le hook bloqué sans rendre la main à Partman.
- Vérifier le point de contrôle propre et hors tension, son association à la VM et aux deux disques, et l’absence d’autre utilisateur du banc. Créer le point une fois seulement si le jeu réutilisable est attesté et l’opération autorisée. Une installation initiale propre est faite une fois si elle est nécessaire. Le point doit contenir l’état stable des deux disques et de la configuration de boot, avec l’ISO de lecture seule disponible séparément.

## Préparer le profil ciblé

1. Vérifier la version Debian 13 amd64, les signatures et les empreintes des médias. Sur le serveur de recette, identifier le binaire issu du SHA applicatif. Dans la console de ce serveur, créer l’action de recette pour la seule fiche du client, en partitionnement guidé sur le WWID cible, GRUB par défaut, sans pré-effacement. Capturer dans un dossier privé la réponse réelle du moteur Rust pour cette action depuis le chemin interne autorisé. Le helper compare le script embarqué à l’asset du commit et vérifie l’argument WWID. L’instrumentation utilise une réponse d-i de fixture avec partitionnement regular/atomic et incorpore uniquement le hook applicatif. Elle ne sert pas la réponse complète, ses secrets ou ses callbacks.
2. Préparer chacun des trois dossiers séparément. Exemple de forme, où toutes les valeurs d’identité et d’adresse proviennent du relevé du banc admis.

   ```bash
   python3 -B tests/integration/test_rust_partman_debconf_refusal.py \
     --case positive --client-mac "$CLIENT_MAC" \
     --target-wwid "$TARGET_NAA" --witness-wwid "$WITNESS_NAA" \
     --server "$LAB_IP" --rendered-preseed "$PRIVATE_PRESEED" \
     --initrd "$VERIFIED_INITRD" --initrd-sha256 "$VERIFIED_INITRD_SHA256" \
     --output "$PRIVATE_CASE_DIR"
   ```

3. Publier seulement le noyau vérifié et les sorties de la fixture propre au passage. Utiliser dans le menu du client `auto=true priority=critical console=tty0 url=<URL privée du preseed du cas>` et l’initrd de ce même cas. Le lien Debian `lib → usr/lib` est préservé. Privilégier la console VMConnect. Si un noyau panique ou qu’un prérequis échoue, arrêter le passage, conserver la trace et restaurer le client.

## Trois passages indépendants

Pour chaque passage, restaurer le point propre et vérifier l’identité du client et la chaîne effective des deux disques. Démarrer au besoin sur un média de lecture indépendant, sans réseau, sans automontage, sans activation LVM et sans écriture sur les VHDX. Mettre les deux périphériques dédiés en lecture seule au niveau bloc pour le relevé et utiliser `disk-digests.sh "$TARGET_NAA" "$WITNESS_NAA"` depuis ce média. Le script exige la lecture seule et calcule les SHA-256 du contenu logique intégral des deux disques avec leurs WWID et tailles. Éteindre sans restaurer, puis démarrer par PXE. Pour le passage d-i, les deux VHDX sont présentés normalement, afin que l’absence d’écriture soit observable. Après le cas, démarrer à nouveau sur le média indépendant sans restauration préalable, capturer les mêmes empreintes, comparer au relevé initial, puis restaurer le point propre même en cas d’échec. Si une empreinte après essai est impossible à obtenir, consigner le manque avant de restaurer et garder le cas non qualifié.

| Cas | Traces attendues |
|---|---|
| `positive` | `INITIAL` lie la MAC, les deux WWID et les anciennes valeurs Debconf égales au disque témoin. Les deux écritures sont acceptées. `REPORT success`, `EXIT 0` et les deux clés désignent la cible. `AFTER_EARLY` puis `BEFORE_COMMIT` attestent la poursuite et le témoin s’immobilise avant les écritures. |
| `partman-auto/disk` | Le double refuse cette seule clé pour le disque cible. Le garde annonce `failed`, retourne 1 et ne tente aucune écriture GRUB. La vraie valeur Partman est la sentinelle d’invalidation et GRUB reste sur le témoin. |
| `grub-installer/bootdev` | Partman accepte d’abord la cible, puis le double refuse l’écriture GRUB pour cette cible. Le garde annonce `failed`, retourne 1, invalide Partman et laisse GRUB sur le témoin. |

Les refus ne sont validés qu’après **acquittement du dialogue natif**, observation du refus ou de la sortie sans configuration de `partman-base` dans le journal d-i, aucune trace `AFTER_EARLY` ni `BEFORE_COMMIT` et empreintes inchangées des deux disques. Conserver la capture de l’acquittement, `/run/pxe-partman-fixture.log` et le passage pertinent de `/var/log/syslog` avant extinction. Si Partman reprend, la validation échoue même si les empreintes restent identiques. Une absence de marqueur seule, un délai ou un noyau paniqué donnent un cas non qualifié. Ce risque est motivé par la lecture du paquet [preseed 1.125](https://packages.debian.org/source/trixie/preseed), dont le traitement de l’erreur peut rendre la main après acquittement.

Retirer le menu ciblé et l’action de recette en fin de fenêtre depuis les points d’entrée de l’application. Relever l’état propre restauré et le retrait des actifs temporaires. Ne pas déplacer ni créer de switch ou de disque tant qu’une ressource admise convient.
