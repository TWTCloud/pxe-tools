# Reprise des fonctions perdues au passage de PHP à Rust

Revérification du 24 décembre 2026 sur `main` (`51b6ee8`), par lecture du code : rien n'a été exécuté. Référence PHP : bêta 12 (`1e425e7`), dossier `app/`. Ce document remplace le tableau de [l'audit du 29 novembre](audit-parite-rust.md). Priorité : ces reprises passent avant toute nouveauté.

## État

Rétabli depuis l'audit : vue d'ensemble, navigation et recherche, essentiel de la fiche d'inventaire, diagnostic des disques, playbooks Ansible, réglages réseau et Debian des modèles.

| Domaine | État | Ce qui manque | Repère (`server/src/`) |
| --- | --- | --- | --- |
| Installation programmée | Perdu | L'appareil n'est plus redémarré ni réveillé (sauf après un diagnostic, ou par case à cocher en lot) | `web/devices.rs`, `web/devices/bulk.rs` |
| Mot de passe root | Perdu | Aucun code n'écrit `root_password_hash` : les modèles qui l'exigent ne servent qu'avec une valeur héritée de PHP | `preseed.rs`, `install.rs` |
| Nom d'hôte du modèle | Perdu | `hostname_pattern` est enregistré mais jamais appliqué ; le nom aléatoire n'a plus de champ | `web/presets/debian_fields.rs` |
| Déploiement Debian | Partiel | Par installation, le réseau reste à une interface : plusieurs cartes, VLAN et agrégats se règlent dans le modèle | `web/devices.rs`, `web/devices/advanced.rs` |

## Lots, dans cet ordre (un lot, une PR)

- [x] 1. Programmation d'une installation : « démarrer maintenant » coché par défaut (guidé et avancé), nom d'hôte prérempli depuis le modèle.
- [x] 2. Mot de passe root : saisie à l'installation, haché, jamais réaffiché ; guidé et avancé alignés.
- [x] 3. Surcharges par installation : domaine, compte administrateur, clés SSH, connexion root, réglages fins Debian (guidé et avancé) ; un champ vide garde la valeur du modèle.
- [x] 4. Reprendre la dernière configuration de l'appareil : proposée en premier, préremplie (image et disque), sans le mot de passe root ; « nouvelle configuration » en choisissant un modèle. La fiche doit garder son modèle.
- [x] 5. Disques cibles par appareil pour les recettes RAID et LVM : en avancé, un disque de l’appareil par disque de la recette, préselectionné au même chemin.
- [x] 6. Éditeur de stockage : capacités, espace libre, plan LVM automatique (capacités tirées de l’inventaire de référence du modèle).
- [x] 7. Fiche : accès prévu (compte, root, clés publiques, sans secret) et indices de démarrage local sous le choix correspondant.
- [x] 8. Images : signaler un transfert sans progression depuis 5 minutes et permettre la relance.
- [x] 9. Finitions : `/api/health` (sans l’heure de la réponse), bouton « Réparer… » sur un disque noté D.

- [ ] 10. Réseau par installation : plusieurs cartes, VLAN et agrégats.
- [x] 11. Partitionnement à l'installation : « Partitionner à la main » sur la fiche, avec les disques découverts, à partir
  d'un modèle ou de zéro ; pré-effacement choisi disque par disque ; récapitulatif détaillé.
- [x] 12. « Enregistrer comme modèle » sur la fiche, pour réinstaller à l'identique. Le modèle ne contient ni mot de passe,
  ni empreinte, ni identité de disque, ni effacement, ni variables Ansible propres à l'installation. Sans clé SSH, le mot
  de passe du compte est demandé à chaque installation (le modèle n'est pas proposé en réinstallation groupée).

Ordre pour la suite : 11 et 12 avant 10. Le lot 11 commence par comparer champ par champ l'assistant de la bêta 12
(`app/src/Views/_install/`) avec la fiche actuelle, et complète ce plan.

Chaque lot ajoute un test qui échoue sans le correctif. Les lots 1 à 5 sont essayés sur la VM de recette avant publication en Stable.

## Comparaison avec l'assistant de la bêta 12

Relevé champ par champ du 24 décembre 2026 (`app/src/Views/_install/`, `machines/install.php` contre la fiche),
par lecture du code. Ne figurent ici que les manques.

| Fonction de l'assistant | Sur la fiche aujourd'hui | Reprise |
| --- | --- | --- |
| Partir de zéro (« Nouvelle configuration ») | Un modèle est obligatoire | Lot 11, partitionnement manuel |
| Éditeur de partitionnement, plan LVM automatique | Absent : seul le plan du modèle s'applique | Lot 11 |
| Pré-effacement choisi disque par disque, disques non partitionnés compris | Seul celui du modèle s'applique | Lot 11 |
| Disques découverts avec capacité et état de l'identité | Liste réduite au chemin et au numéro de série | Lot 11 |
| Récapitulatif : partitions, RAID, LVM, disques conservés, disque d'amorçage | Disques cibles et disques effacés seulement | Lot 11 |
| Enregistrer la configuration d'une installation | Absent | Lot 12 |
| Une carte réseau par interface, VLAN, agrégats | Une seule interface (avancé : réseau du modèle) | Lot 10 |
| Nom d'hôte facultatif (nom donné par DHCP ou l'installateur) | Nom obligatoire | À trancher |
| Nom d'hôte aléatoire proposé (`hostname_random`) | Aucun champ | À trancher |
| Saisie du partitionnement : options de montage en cases, points de montage suggérés, unité Mo/Mio, membres RAID et LVM en cases | Éditeur partagé avec les modèles, saisie en texte | À trancher |
| Version Debian pas encore téléchargée (dernière version du catalogue) | Images téléchargées seulement | À trancher |
| Réglages fins, accès et provisionnement depuis une page unique | Répartis entre formulaire guidé et avancé ; « puis vérifier le matériel » absent de l'avancé | À trancher |

## Nouvelle console React

Ne pas basculer tant que la [liste de parité](maquettes/console-react/PARITE.md) n'est pas reprise. Le partitionnement à la main à l'installation (lot 11) et « enregistrer comme modèle » (lot 12) y sont codés, à rejouer dans un navigateur et sur une VM. Le réseau par installation (lot 10) viendra ensuite.

## Tranché le 24 décembre 2026

- Ancien mot de passe d'un appareil : non réaffiché ; il se redéfinit à la réinstallation.
- Le modèle reste facultatif à terme : partitionner à la main à l'installation doit redevenir possible (lot 11).

## À trancher

- Où corriger : recommandé, la console actuelle d'abord (gain immédiat), puis chaque écran React reprend la fonction.
