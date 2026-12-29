# Démarrer Windows par le réseau sous Secure Boot, à la manière de WDS

Plan du 26 décembre 2026, à partir de `main` (PR 448 incluse).

## But

Installer Windows avec Secure Boot actif du démarrage réseau au premier démarrage
depuis le disque, sur une machine qui n'accepte que l'autorité **Windows** de
Microsoft (Hyper-V, modèle `MicrosoftWindows`). Le micrologiciel ne charge donc ni
shim, ni iPXE, ni `wimboot`. Le parcours par iPXE reste, et reste le défaut.

## Faisable : ce qui a été lu

| Question | Réponse | Source |
| --- | --- | --- |
| Que reçoit le micrologiciel ? | `bootmgfw.efi` seulement. Ce programme lit ensuite lui-même le BCD, `boot.sdi` et `boot.wim` | [Microsoft, serveur PXE pour WinPE](https://learn.microsoft.com/en-us/windows/deployment/configure-a-pxe-server-to-load-windows-pe) |
| Où cherche-t-il le BCD ? | `\Boot\BCD` à la racine TFTP ; nom et dossier imposés | même page |
| Est-ce que dnsmasq suffit ? | Oui : montage identique décrit en octobre 2025, avec Secure Boot, sans WDS. **Une seule** ligne `pxe-service` doit s'appliquer à la machine : avec deux, le BCD n'est plus trouvé | [liste dnsmasq](https://lists.thekelleys.org.uk/pipermail/dnsmasq-discuss/2025q4/018334.html) |
| Chemins à la Windows ? | dnsmasq change `\` en `/`, mais garde la casse | dnsmasq, `src/tftp.c` |
| Où prendre ces fichiers ? | Tous dans `boot.wim` : `Windows\Boot\EFI\bootmgfw.efi`, `Windows\Boot\DVD\EFI\BCD` et `boot.sdi`. `wimboot` lit déjà les mêmes | [wimboot 2.9.0, `src/efifile.c`](https://github.com/ipxe/wimboot/blob/v2.9.0/src/efifile.c) |
| Peut-on modifier `boot.wim` sans casser une signature ? | Oui en principe : `wimboot` ajoute aujourd'hui des fichiers à l'image en mémoire, métadonnées non compressées comprises, et Windows l'accepte. Les fichiers signés de l'image ne changent pas | wimboot, `src/wimpatch.c` |
| Avec quel outil ? | `7z`, déjà requis par les deux paquets : 25.01 sur Debian 13, 26.06 dans EPEL 10. Il recopie les flux compressés, garde l'index de démarrage, les droits et les autres images | [7-Zip 25.01, `WimHandlerOut.cpp`](https://github.com/ip7z/7zip/blob/25.01/CPP/7zip/Archive/Wim/WimHandlerOut.cpp) |

`wimlib` n'est donc pas nécessaire, ni sur Debian ni sur EL10.

**TFTP, pas HTTP Boot.** La documentation de Microsoft ne décrit que TFTP pour ce
parcours, et HTTP Boot demanderait une autre réponse DHCP. `install.wim` reste
téléchargé en HTTP par WinPE.

## Choix

1. **BCD : celui de Microsoft, non généré.** Le BCD de `Windows\Boot\DVD\EFI` est
   celui des supports UEFI. Il doit désigner `\sources\boot.wim` et
   `\boot\boot.sdi`. TWT Deploy le vérifie et refuse de publier sinon. Écrire une
   ruche de registre nous-mêmes ajouterait du code sans rien apporter.
2. **`boot.wim` : deux petits fichiers génériques, plus `pxe-winpe.exe`.**
   `winpeshl.ini` est inchangé. `pxe-start.cmd` devient un amorceur : il démarre le
   réseau, télécharge le script de l'installation en HTTP, puis l'exécute. L'image
   ne contient **aucun secret ni clé d'installation** : TFTP la sert à tout le
   réseau. Elle ne contient que l'adresse du serveur et l'adresse MAC de la cible.
3. **Correction après `7z`.** Sous Linux, `7z` met les droits Unix dans les
   attributs Windows des fichiers ajoutés (l'un de ces bits signifie « fichier
   distant »). TWT Deploy remet l'attribut « archive » et recalcule l'empreinte
   SHA-1 des métadonnées.
4. **Script de l'installation** : `GET /pxe/windows/native/<mac>/pxe-install.cmd`.
   Mêmes contrôles que `boot.ipxe` : adresse IP et MAC de la cible, installation
   programmée, une seule remise. La réponse est le `start.cmd` actuel.
5. **Choix du chemin : un réglage, pas de repli.** `PXE_WINDOWS_LOADER=microsoft`
   sur le worker ; `ipxe` par défaut ; toute autre valeur est refusée. Le serveur
   DHCP ne voit pas l'état de Secure Boot, et l'inventaire ne le connaît pas
   d'avance : un repli automatique serait un pari.
6. **Après l'installation**, une cible qui démarre d'abord sur le réseau doit aller
   sur son disque. Sans iPXE, on ne peut pas l'y envoyer : TWT Deploy ne lui propose
   plus de chargeur, et le micrologiciel passe à l'entrée suivante.
   En proxy DHCP : `dhcp-ignore`. En serveur DHCP : bail normal, sans fichier de
   démarrage. TWT Deploy n'accuse réception de l'image appliquée qu'une fois ce
   changement fait : WinPE redémarre dès la réponse, et le worker ne relit la base
   que toutes les cinq secondes.

## Fichiers

- `docker/worker/scripts/windows-netboot.py` : extraction, contrôle du BCD,
  modification de `boot.wim`, publication TFTP.
- `docker/worker/scripts/boot-network-files.py` : trois étiquettes DHCP qui
  s'excluent (`pxe-windows`, `pxe-wds`, `pxe-disk`), publication et retrait.
- `server/src/worker/windows_boot.rs` : réglage et demande au script.
- `server/src/web/winpe.rs`, `web.rs` : amorceur et route du script.
- `tools/windows-pxe/` : `bootstrap.cmd`, commande `fetch` de `pxe-winpe.exe`,
  réseau et réponse interactive dans `start.cmd`.
- `docs/windows-server.md`, Compose.

Arborescence TFTP, sur le réseau de la cible seulement, retirée une fois l'image
appliquée :

```text
windows-x64/bootmgfw.efi
Boot/BCD      Boot/boot.sdi
boot/BCD      boot/boot.sdi
sources/boot.wim
```

Les deux casses existent parce que le chargeur et le BCD n'écrivent pas le dossier
de la même façon.

## Ce que la CI peut prouver

- les règles dnsmasq : une seule s'applique par étiquette, celles d'iPXE inchangées ;
- avec le vrai `7z` et `wimlib` de Debian 13 : image toujours valide, index de
  démarrage et autres fichiers intacts, attributs et empreintes corrects ;
- le refus d'un BCD, d'un chargeur ou d'une image inattendus, sans rien publier ;
- le choix du chemin, la route et ses contrôles ;
- la compilation de `pxe-winpe.exe`.

La CI ne démarre pas Windows et ne contrôle aucune signature.

## Reste incertain, à lever par l'essai réel

- Les chemins écrits dans le BCD de chaque version de Windows. Le contrôle refuse
  proprement si l'un diffère.
- L'acceptation par Windows d'un `boot.wim` réécrit par `7z`. `wimboot` fait la même
  chose en mémoire, mais avec son propre code.
- Les droits NTFS des fichiers de l'image : `7z` les recopie d'après son code
  source ; la CI n'a pas d'image Windows pour le vérifier.
- La durée de TFTP pour un `boot.wim` de plusieurs centaines de Mo.
- La signature de 2011. TWT Deploy sert `bootmgfw.efi`, pas la variante
  `bootmgfw_EX.efi` signée par l'autorité de 2023. Une machine qui a révoqué celle
  de 2011 le refusera.
- Le passage au disque quand aucun chargeur n'est proposé : il dépend du
  micrologiciel.
- L'inventaire initial démarre un shim Linux : sur Hyper-V, il faut le faire avec
  Secure Boot désactivé, ou avec le modèle de l'autorité tierce, avant d'activer
  `MicrosoftWindows`.

## Avancement

- [x] Recherche et plan
- [x] Code et tests
- [x] Essai réel sur Hyper-V (Codex), le 27 décembre 2026 : Windows Server 2025, avec le DHCP de TWT Deploy et en
  proxy DHCP. Aucun ACK du micrologiciel observé après l'installation, faute de `DHCPREQUEST` de sa part.
