# Recette d-i du garde-disque Rust

La PR #246 est le candidat applicatif `870d61a28420bc2d6fa4067d22613a1d624f67ee`. Ce harnais démarre directement le noyau et l’initrd Debian Trixie amd64 vérifiés, avec la recette Partman, le miroir Debian authentifié et le transfert HTTP par socket Unix des fixtures existantes. Il vérifie l’étape Partman indépendamment du DHCP PXE, de Discovery, de la console et du post-OS. Le rendu vient du véritable serveur Rust sur une base SQLite jetable contenant un seul profil synthétique. Le harnais compare le script embarqué à l’asset du candidat et soumet le hook à d-i avec ses arguments inchangés.

## Critères

Chaque cas démarre avec deux fichiers disque bruts neufs et inscriptibles, aux contenus distincts, et mesure le SHA-256 de leur contenu intégral avant et après QEMU. Le hook relève dans sysfs les deux séries effectivement vues. La cible du garde est `/dev/vda`, série `PXE-TEST-ONE`. Le disque témoin `/dev/vdb`, série `PXE-TEST-TWO`, est la valeur initiale lue dans Debconf pour les deux clés.

| Cas | Observation nécessaire |
|---|---|
| `partman-auto/disk` | Le double refuse uniquement l’écriture de `/dev/vda` dans cette clé. Le garde annonce l’échec, renvoie 1 et ne tente aucune écriture GRUB. La vraie valeur Partman est la sentinelle d’invalidation et la vraie valeur GRUB reste `/dev/vdb`. |
| `grub-installer/bootdev` | Partman accepte d’abord la cible attendue. Le double refuse uniquement l’écriture de cette cible dans la clé GRUB. Le garde annonce l’échec, renvoie 1, invalide Partman et laisse GRUB sur `/dev/vdb`. |
| Témoin positif | Les deux écritures sont transmises à Debconf. Le garde annonce le succès, renvoie 0, les deux valeurs lues sont `/dev/vda`, et Partman atteint la barrière placée en tête de `commit.d`. |

Dans les deux cas négatifs, l’observateur acquitte le dialogue natif « Failed to run preseeded command » puis exige une trace native de refus de configuration de `partman-base` ou de retour au menu en laissant le composant non configuré. Le marqueur au début de la suite d’initialisation, placé après `01early_command` et avant `30parted`, fait échouer le test s’il est atteint. Le marqueur `commit.d`, un changement d’empreinte, une trace incomplète ou un délai expiré font également échouer la qualification. Seules les écritures sélectionnées et la remontée HTTP du garde sont simulées. Les autres écritures et les lectures passent par Debconf dans l’invité.

**Point ouvert sur le candidat.** Le [paquet preseed 1.125 de Debian 13](https://packages.debian.org/source/trixie/preseed) enregistre le code du hook puis appelle `db_input` et `db_go` en tolérant leurs échecs. Son script [partman-base 237](https://packages.debian.org/source/trixie/debian-installer/partman-base) poursuit l’initialisation si cet appel revient à zéro. L’acquittement peut donc laisser Partman reprendre malgré le statut du garde. Le test doit signaler toute reprise observée, même si les empreintes restent intactes. Les résultats shell antérieurs n’établissent pas l’arrêt dans d-i.

## Exécution à autoriser

Le mode statique vérifie l’ascendance et l’absence de modifications applicatives dans le commit ou la copie de travail. Parmi les workflows, seule la modification de la recette Debian est admise.

```sh
python3 -B tests/integration/test_rust_partman_debconf_refusal.py --check-source
```

Pour une exécution réelle, employer un job public GitHub Actions `ubuntu-24.04` amd64 jetable, sans secret, sans montage de périphérique de stockage hôte et sans accès à un réseau privé. Reprendre le checkout sur un SHA explicite et le toolchain verrouillé du [workflow Debian existant](../../../../.github/workflows/pxe-debian-first-boot.yml). Le checkout doit inclure son ancêtre applicatif. Dans ce job uniquement, avec QEMU x86, cpio, gpgv, Python 3.11+ et la chaîne Rust disponibles, construire et lancer en utilisateur non privilégié.

```bash
cargo +1.96.0 build --locked --release --manifest-path rust/Cargo.toml
PXE_RUST_PARTMAN_DEBCONF_TEST=1 python3 -B tests/integration/test_rust_partman_debconf_refusal.py \
  --rust rust/target/release/pxe-tools-rust --fetch-inputs
```

Le chemin normal demande KVM. `--accel tcg` est un choix explicite possible sur le runner autorisé. L’hôte récupère les index et paquets publics Debian via les helpers existants. L’invité accède uniquement au miroir de la fixture sur le réseau QEMU restreint. `--inputs` remplace le téléchargement initial, mais le miroir existant peut encore récupérer les paquets authentifiés depuis Debian. Le job doit conserver l’empreinte du binaire testé, les empreintes des médias, les marqueurs d-i et les empreintes des deux disques par cas.

Pour le déclenchement dédié du workflow Debian, sélectionner la branche de #246, activer `partman_debconf_refusals` et renseigner le SHA de recette dans `partman_candidate`. Le job vérifie ces références avant de construire le binaire du SHA applicatif dans un checkout séparé. Ce mode utilise TCG sur le runner amd64 standard et désactive la matrice de premier démarrage pour cette exécution.
