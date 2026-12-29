# RAID en UEFI

Plan du 25 décembre 2026, à partir de `main` (`ec8835b`, lot 11 et #430 inclus). Debian seulement : les autres familles n’installent que sur un disque.

## But

RAID 1 et RAID 1 + LVM en UEFI, Secure Boot compris : une partition EFI sur chaque disque, entretenue après les mises à jour, et un démarrage avec n’importe quel disque en moins.

## Ce que Debian fait, lu dans les sources

| Fait | Source |
| --- | --- |
| La recette experte s’applique à chaque disque de `partman-auto/disk` : chacun reçoit sa partition EFI | `partman-auto` : `display.d/initial_auto`, `autopartition` |
| Toute partition `method{ efi } format{ }` est formatée en FAT32 ; seule la première est montée sur `/boot/efi` | `partman-efi` : `commit.d/format_efi`, `fstab.d/efi` |
| Deux partitions au même point de montage arrêtent l’installateur : les partitions EFI d’une grappe n’en déclarent aucun | `partman-target` : `check.d/proper_mountpoints` |
| `grub-efi` et `shim-signed` ne réinstallent que sur la partition montée : rien n’entretient les autres (ni `grub-multi-install`, ni `grub-efi/install_devices`) | `grub2` et `shim-signed` : scripts `postinst` |
| L’image GRUB signée contient `mdraid1x` et `lvm` | `grub2` : `debian/build-efi-images` |

## Choix

1. **Recette.** En grappe, chaque disque commence par son amorçage : BIOS (`biosgrub`) comme aujourd’hui, ou EFI (`efi`, `/boot/efi`, taille fixe). Jamais les deux. Puis les membres RAID. Disques identiques.
2. **Réponse d’installation.** Aucun `mountpoint{}` sur les partitions EFI d’une grappe. `grub-installer/bootdev` vaut `default` dans la réponse ; `disk-guard.sh` le remplace par le premier disque de la grappe. En UEFI, `grub-install` ignore ce disque, mais `grub-installer` en lit ensuite la table de partitions (`ensure-active`) et échoue si elle manque : `default` désigne le premier disque de la machine, même étranger à la grappe.
3. **Entretien** (`pxe-tools-esp-sync`, posé sur la machine installée) : pour chaque disque de la grappe qui porte `/boot`, `grub-install --force-extra-removable --no-nvram` sur sa partition EFI. La source est toujours les paquets installés, jamais une autre partition : un disque revenu en retard ne peut pas écraser une version récente. Un témoin par partition évite de réécrire sans changement de paquet.
4. **Déclencheurs** : `DPkg::Post-Invoke` (après toute opération APT) et un service au démarrage.
5. **Disque absent** : `/boot/efi` passe en `nofail` ; le script monte à sa place la première partition EFI présente, pour que les mises à jour suivantes fonctionnent.
6. **Secure Boot** : rien de propre à TWT Deploy, `grub-install` pose la chaîne signée de Debian (`shim`, GRUB).
7. **Sans entrées NVRAM en plus** : le chargeur de repli `EFI/BOOT/BOOTX64.EFI` de chaque disque suffit par la norme UEFI.

8. **Disques renommés entre l’inventaire et l’installateur** : `disk-guard.sh` retrouve chaque membre par son identifiant unique (WWID, sinon numéro de série) et réécrit `partman-auto/disk`, `partman-auto-raid/recipe` et `grub-installer/bootdev`, ou refuse tout. Après un refus, `partman-auto/disk` nomme un disque inexistant et la recette de la grappe est vide : l’installateur continue une fois l’erreur validée. `auto-raidcfg` relit la recette dans debconf après `partman/early_command` : la réécriture est prise en compte.

## Fichiers

- `server/assets/pxe/esp-sync.sh` (nouveau) et `tests/unit/test_esp_sync.py`.
- `server/src/preseed/partition.rs` : grappes avec EFI. `server/src/preseed.rs` : pose du script.
- `server/src/preset_import/validation/partition.rs` : `/boot/efi` une fois par disque d’une grappe, messages.
- `server/src/web/devices/manual.rs` : disque d’amorçage annoncé sur la vérification.
- `docs/operations.md` : remplacer un disque.

## Essais sur machine (Hyper-V, génération 2, Secure Boot actif)

RAID 1 puis RAID 1 + LVM, deux disques. Faits le 25 décembre 2026, Debian 13.8 :

- [x] installation sans question, une partition EFI (type `c12a7328-…`) par disque ;
- [x] les deux partitions contiennent `EFI/debian` et `EFI/BOOT`, mêmes `shim` et GRUB ;
- [x] démarrage avec les deux disques, sans le premier, sans le second ;
- [x] réinstallation de `grub-efi-amd64-signed` : les deux témoins suivent (RAID 1) ;
- [x] disque revenu en retard : écarté de la grappe, puis rajouté (RAID 1) ;
- [x] remplacement par un disque vierge selon `docs/operations.md`, puis démarrage sur lui seul (RAID 1).

Sans le premier disque, le micrologiciel passe par `EFI/BOOT/BOOTX64.EFI` de l’autre : le choix 7 tient sur Hyper-V.

Les premiers essais ont utilisé l’ISO sans miroir avec une réponse reprenant les directives du générateur et le vrai script. Le parcours complet a ensuite été validé depuis un serveur TWT Deploy sur Hyper-V AMD64, en RAID 1 et en RAID 1 + LVM avec Secure Boot. Il a couvert Discovery, la confirmation dans la console, la réponse preseed servie par le serveur, le miroir Debian signé et le premier démarrage avec contrôle de l’empreinte SSH. [Recette #435](https://github.com/TWTCloud/twt-deploy/pull/435#issuecomment-8067222581)

- [x] Mise à jour de GRUB en RAID 1 + LVM avec le second membre absent, de `2.12-9+deb13u2` à `2.12-9+deb13u4`. Une fois le disque revenu, son ESP portait encore u2. Après réintégration par WWID et synchronisation, les deux ESP portaient u4. Le disque revenu a démarré seul avec Secure Boot. [Recette #435](https://github.com/TWTCloud/twt-deploy/pull/435#issuecomment-8067222581)

## Limites

- Un micrologiciel qui ignore le chargeur de repli d’un disque fixe n’est pas couvert.
- Les autres niveaux de grappe suivent la même règle, sans essai prévu.
- En UEFI ARM64, GRUB a démarré depuis un disque sur le Mac mini, sans Secure Boot. La découverte depuis le micrologiciel PXE, l’installation RAID et le démarrage dégradé restent à vérifier sur matériel physique. [Essai ARM64 #435](https://github.com/TWTCloud/twt-deploy/pull/435#issuecomment-8067394143)

## État

- [x] Lecture des sources Debian et plan.
- [x] Code et tests.
- [x] Essais sur machine (Hyper-V).
- [x] Parcours complet depuis un serveur TWT Deploy en RAID 1 et RAID 1 + LVM. [Recette #435](https://github.com/TWTCloud/twt-deploy/pull/435#issuecomment-8067222581)
- [x] Trois disques dont un témoin, avec renommage en UEFI et en BIOS sur Hyper-V. La garde a retrouvé les membres par WWID, GRUB a démarré sur chacun seul et le témoin a gardé son empreinte. Quand un WWID manquait, l’installateur a refusé la grappe et les deux disques présents sont restés intacts. [Recette #468](https://github.com/TWTCloud/twt-deploy/pull/468#issuecomment-8092940058)
- [ ] Même essai par numéro de série : essai réel à faire sur machine physique.
