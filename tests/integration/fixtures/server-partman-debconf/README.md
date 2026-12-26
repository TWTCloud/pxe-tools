# Recette Hyper-V du garde-disque Debian amd64

Le candidat applicatif est la tête de la PR #246 retenue pour l’essai. Sur le banc Hyper-V, le serveur PXE de recette et la VM cliente utilisent le VLAN 10 existant. Réutiliser la VM cliente de recette, le switch existant et les deux disques dédiés. Effectuer les cas en série.

## Obtenir le binaire de recette

Le workflow manuel `Partman Hyper-V fixture binary` (`.github/workflows/partman-hyperv-fixture-binary.yml`) compile nativement en amd64 le binaire `pxe-tools-server` à partir de `server/Cargo.toml`. Vérifier sur `main` que `PXE_SOURCE` correspond au SHA complet du candidat avant de lancer le workflow depuis `main`. L’artefact `pxe-hyperv-rust-amd64`, conservé un jour, contient le binaire, `SHA256SUMS`, `source-commit.txt` et `PROVENANCE.txt`. Renseigner `EXPECTED_SOURCE_COMMIT` avec le SHA du candidat et utiliser un dossier privé hors dépôt.

```bash
gh workflow run partman-hyperv-fixture-binary.yml --repo TWTCloud/pxe-tools --ref main
gh run download "$RUN_ID" --repo TWTCloud/pxe-tools --name pxe-hyperv-rust-amd64 --dir "$PRIVATE_BINARY_DIR"
(cd "$PRIVATE_BINARY_DIR" &&
  sha256sum --check SHA256SUMS &&
  printf '%s\n' "$EXPECTED_SOURCE_COMMIT" | cmp - source-commit.txt)
```

## Rendre le banc admissible

- Relever dans un dossier privé les UUID Hyper-V du serveur de recette et du client, la génération et l’architecture du client, sa MAC et le raccordement des deux VM au VLAN 10. Relever les deux VHDX de recette avec leur chemin, leur identifiant, leur chaîne de différenciation et leur emplacement contrôleur. Vérifier depuis Discovery puis dans d-i les deux WWID NAA réellement lus et les attributs `MSFT / VIRTUAL DISK`. Le nom VHDX sert uniquement au repérage sur l’hôte.
- Conserver le fonctionnement habituel du DHCP, du menu PXE générique et de Discovery sur le VLAN 10 partagé. Vérifier que le client reçoit le chargeur et le média attendus du serveur de recette. Préparer un miroir Debian Trixie signé et accessible depuis d-i, avec les udebs nécessaires.
- Réserver l’ordre d’installation, le menu individuel et le preseed instrumenté de #246 à la MAC du client de recette. Vérifier l’absence de ce profil dans le menu générique et son refus depuis une autre identité avant toute confirmation. Les autres machines peuvent continuer à démarrer en PXE normalement. Le calque recontrôle la MAC et les deux WWID avant d’appeler le garde. Un écart laisse le hook bloqué sans rendre la main à Partman.
- Vérifier le point de contrôle propre et hors tension, son association à la VM et aux deux disques, et l’absence d’autre utilisateur du banc. Créer le point une fois seulement si le jeu réutilisable est attesté et l’opération autorisée. Une installation initiale propre est faite une fois si elle est nécessaire. Le point doit contenir l’état stable des deux disques et de la configuration de boot, avec l’ISO de lecture seule disponible séparément.

## Préparer le profil ciblé

1. Vérifier la version Debian 13 amd64, les signatures et les empreintes des médias. Sur le serveur de recette, identifier le binaire issu du SHA applicatif, obtenu comme décrit plus haut. Dans la console de ce serveur, créer l’action de recette pour la seule fiche du client, en partitionnement guidé sur le WWID cible, GRUB par défaut, sans pré-effacement. Capturer dans un dossier privé la réponse réelle du moteur Rust pour cette action depuis le chemin interne autorisé. Le helper compare le script embarqué à l’asset du commit et vérifie l’argument WWID. L’instrumentation utilise une réponse d-i de fixture avec partitionnement regular/atomic et incorpore uniquement le hook applicatif. Elle ne sert pas la réponse complète, ses secrets ou ses callbacks.
2. Préparer chacun des trois dossiers séparément. Exemple de forme, où toutes les valeurs d’identité et d’adresse proviennent du relevé du banc admis.

   ```bash
   python3 -B tests/integration/test_server_partman_debconf_refusal.py \
     --source-commit "$EXPECTED_SOURCE_COMMIT" \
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

Après un refus, le hook remplace les étapes `init.d` de Partman qui suivent `early_command`, dont le témoin `AFTER_EARLY`, par un échec : `partman-base` doit sortir avec le code 10. Vérifier aussi qu’une relance de Partman depuis le menu principal échoue de même.

Les refus ne sont validés qu’après **acquittement du dialogue natif**, observation du refus ou de la sortie sans configuration de `partman-base` dans le journal d-i, aucune trace `AFTER_EARLY` ni `BEFORE_COMMIT` et empreintes inchangées des deux disques. Conserver la capture de l’acquittement, `/run/pxe-partman-fixture.log` et le passage pertinent de `/var/log/syslog` avant extinction. Si Partman reprend, la validation échoue même si les empreintes restent identiques. Une absence de marqueur seule, un délai ou un noyau paniqué donnent un cas non qualifié. Ce risque est motivé par la lecture du paquet [preseed 1.125](https://packages.debian.org/source/trixie/preseed), dont le traitement de l’erreur peut rendre la main après acquittement.

Retirer le menu ciblé et l’action de recette en fin de fenêtre depuis les points d’entrée de l’application. Relever l’état propre restauré et le retrait des actifs temporaires. Ne pas déplacer ni créer de switch ou de disque tant qu’une ressource admise convient.
