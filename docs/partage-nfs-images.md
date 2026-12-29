# Partager les ISO conservées avec un hyperviseur (NFS)

TWT Deploy peut exposer ses ISO par NFS, en lecture seule, pour qu'un hyperviseur Proxmox VE s'en serve comme
stockage. Chaque ISO n'est stockée qu'une fois.

> **Pas encore essayé sur un vrai Proxmox VE.** Le partage est désactivé par défaut. Les points à confirmer
> sont en fin de page.

## Conditions

- TWT Deploy installé par paquet (Debian, Ubuntu, Red Hat et dérivés), pas dans Docker.
- Le serveur NFS du système : `nfs-kernel-server` sur Debian et Ubuntu, `nfs-utils` sur Red Hat. Le paquet de
  TWT Deploy le suggère sans l'installer. Sur Debian et Ubuntu, son installation démarre aussi le serveur NFS du
  système, sans rien exporter.
- Au moins une ISO Debian ou Ubuntu téléchargée et conservée, ou une image ajoutée par URL.
  L’image PXE préparée pour l’installation automatique de Proxmox VE reste réservée à cet usage.

## Régler le partage

Dans la console, ouvrez **Réglages → Partage des ISO**. Les mêmes réglages sont disponibles sur
`/settings/iso-share`. La rubrique et ses routes sont réservées aux administrateurs.

`GET` renvoie l'état :

```json
{
  "enabled": true,
  "clients": ["192.0.2.0/24"],
  "unavailable": null,
  "export": "/var/lib/pxe-tools-share",
  "mount_options": "vers=4.2",
  "keep_debian_iso": true,
  "job": { "id": "12", "status": "success", "error": null }
}
```

`POST` reçoit un formulaire avec `enabled` (`on` ou `off`) et `clients`, répété pour chaque adresse ou sous-réseau.
Le champ facultatif `keep_debian_iso` (`on` ou `off`) demande de conserver les images du catalogue Debian
téléchargées sous forme d’ISO. Le téléchargement netboot de la version courante utilise les fichiers de démarrage
du miroir Debian et continue ainsi. Pour partager son ISO complète, ajoutez-la par URL.

| Réponse | Sens |
|---|---|
| 202 | Réglage enregistré, tâche d'application lancée |
| 200 | Réglage enregistré, rien à appliquer (partage déjà arrêté) |
| 409 | Ce serveur ne peut pas partager : la raison est dans `message` |
| 422 | Valeur refusée : le champ est dans `field` |

Règles de la liste : IPv4 seulement, 32 entrées au plus, sous-réseau écrit par son adresse de réseau
(`192.0.2.0/24`, pas `192.0.2.7/24`), jamais plus large que `/8`. Une liste vide ne partage rien et empêche
l'activation.

## Ajouter une ISO par URL

Dans **ISO ajoutées par URL**, indiquez l’adresse HTTPS de téléchargement et l’empreinte SHA-256 publiée par
son éditeur. Un nom de fichier peut être indiqué à la place du nom extrait de l’adresse.
L’ajout utilise les routes d’administration suivantes, avec la même session que le réglage du partage.

| Route | Paramètres et résultat |
|---|---|
| `GET /settings/iso-share/images` | `share` donne les réglages, `images` donne les imports et leur progression. `published` donne les noms disponibles dans `template/iso`. |
| `POST /settings/iso-share/images` | Formulaire `url`, `sha256` et `name` facultatif. Réponse 202 avec l’`id` de la tâche. |
| `POST /settings/iso-share/images/remove` | Formulaire `id`, identifiant de l’import à retirer. Réponse 202 avec l’`id` de la tâche de retrait. |

La source et ses redirections utilisent HTTPS sur le port 443 et pointent vers des adresses publiques. Le serveur
distant doit annoncer la taille de l’image, limitée à 64 Gio. TWT Deploy vérifie l’espace libre avant le transfert,
puis l’empreinte complète. Une ISO vérifiée est disponible sous `iso-<id>-<nom>.iso` dès la mise à jour du partage.
L’import utilise le disque local des images PXE. On peut préparer l’ISO lorsque le partage est désactivé.

## Déclarer le stockage dans Proxmox VE

```bash
pvesm add nfs pxe-tools --server ADRESSE_DE_PXE_TOOLS --export /var/lib/pxe-tools-share --content iso --options vers=4.2
```

Garder `iso` comme seul contenu : le partage est en lecture seule. Garder `vers=4.2` : sans cette option,
Proxmox VE cherche le partage par des services que TWT Deploy n'ouvre pas.

## Ce qui est posé sur le serveur

- L'unité `pxe-tools-nfs.service`, et l'export dans `/etc/exports.d/pxe-tools.exports`.
- `/var/lib/pxe-tools-share/template/iso/` : un lien par image. `sources/` : le répertoire de chaque image, monté
  en lecture seule.
- Avec `firewalld` ou `ufw`, une règle par adresse autorisée vers le port 2049/tcp. Sans pare-feu local, c'est la
  liste de l'export NFS qui filtre.

L'arrêt du partage, la remise à zéro et le retrait du paquet enlèvent l'export, les montages et les règles. Les
images ne sont jamais modifiées. Si l'application échoue, le partage est retiré plutôt que laissé à moitié posé.

## Limites

- Une image conservée sur un volume réseau n'est pas partagée : raccorder l'hyperviseur à ce volume.
- Arrêter le partage avant de démonter un disque qui contient des images.
- NFS n'authentifie pas les machines et ne chiffre rien : réserver le partage à un réseau de confiance.
- Avec `firewalld`, les règles vont dans la zone par défaut. Si `firewalld` est arrêté au moment du retrait, ses
  règles permanentes restent, sans export derrière.

## À confirmer sur un vrai Proxmox VE (lot 8)

Chaque point tient dans une constante : en tête de `docker/worker/scripts/iso-share.py`, ou dans
`server/src/web/settings/iso_share.rs` pour les options de montage.

1. Les liens de `template/iso` et les répertoires montés sous `sources` sont suivis, dans la liste des ISO comme
   au démarrage d'une machine virtuelle (`ISO_DIRECTORY`, `SOURCES`).
2. Un stockage en lecture seule est accepté quand `template/iso` existe déjà et que son seul contenu est `iso`.
3. `vers=4.2` et le seul port 2049/tcp suffisent (`MOUNT_OPTIONS`, `PORT`).
4. La lecture passe avec `all_squash` et `subtree_check` (`EXPORT_OPTIONS`).
5. Les ISO Debian et Ubuntu conservées démarrent telles quelles (`ORIGINAL_ISOS`).
6. L'hyperviseur reste utilisable quand le partage est absent, puis le retrouve ; le retrait du stockage démonte
   aussi les sous-montages.
