# Reprise des fonctions perdues au passage de PHP à Rust

Revérification du 24 décembre 2026 sur `main` (`51b6ee8`), par lecture du code : rien n'a été exécuté. Référence PHP : bêta 12 (`1e425e7`), dossier `app/`. Ce document remplace le tableau de [l'audit du 29 novembre](audit-parite-rust.md). Priorité : ces reprises passent avant toute nouveauté.

## État

Rétabli depuis l'audit : vue d'ensemble, navigation et recherche, essentiel de la fiche d'inventaire, diagnostic des disques, playbooks Ansible, réglages réseau et Debian des modèles.

| Domaine | État | Ce qui manque | Repère (`server/src/`) |
| --- | --- | --- | --- |
| Installation programmée | Perdu | L'appareil n'est plus redémarré ni réveillé (sauf après un diagnostic, ou par case à cocher en lot) | `web/devices.rs`, `web/devices/bulk.rs` |
| Mot de passe root | Perdu | Aucun code n'écrit `root_password_hash` : les modèles qui l'exigent ne servent qu'avec une valeur héritée de PHP | `preseed.rs`, `install.rs` |
| Nom d'hôte du modèle | Perdu | `hostname_pattern` est enregistré mais jamais appliqué ; le nom aléatoire n'a plus de champ | `web/presets/debian_fields.rs` |
| Recettes multi-disques | Perdu | Le choix des disques de l'appareil : les chemins du modèle doivent correspondre exactement | `web/devices/advanced.rs` |
| Déploiement Debian | Partiel | Par installation, le réseau reste à une interface : plusieurs cartes, VLAN et agrégats se règlent dans le modèle | `web/devices.rs`, `web/devices/advanced.rs` |
| Éditeur de stockage | Partiel | Capacités des disques, capacité utile RAID, espace libre par VG, « Créer un plan LVM » | `web/ui/debian-configurator.js` |
| Fiche d'inventaire | Partiel | Bloc « Accès de la configuration prévue » ; indices de démarrage local (`boot_probe` collecté, jamais affiché) | `web/devices/inventory.rs`, `discovery.rs` |
| Images locales | Partiel | Un transfert bloqué n'est pas signalé et ne peut pas être relancé | `web/images.rs` |
| Santé | Perdu | `/api/health` répond 404, seul `/healthz` existe | `web.rs` |
| Divers | Perdu | Bouton « Réparer… » sur un disque en échec | `web/devices/diagnostics.rs` |

## Lots, dans cet ordre (un lot, une PR)

- [x] 1. Programmation d'une installation : « démarrer maintenant » coché par défaut (guidé et avancé), nom d'hôte prérempli depuis le modèle.
- [x] 2. Mot de passe root : saisie à l'installation, haché, jamais réaffiché ; guidé et avancé alignés.
- [x] 3. Surcharges par installation : domaine, compte administrateur, clés SSH, connexion root, réglages fins Debian (guidé et avancé) ; un champ vide garde la valeur du modèle.
- [x] 4. Reprendre la dernière configuration de l'appareil : proposée en premier, préremplie (image et disque), sans le mot de passe root ; « nouvelle configuration » en choisissant un modèle. La fiche doit garder son modèle.
- [ ] 5. Disques cibles par appareil pour les recettes RAID et LVM.
- [ ] 6. Éditeur de stockage : capacités, espace libre, plan LVM automatique.
- [ ] 7. Fiche : accès prévu et indices de démarrage local.
- [ ] 8. Images : signaler un transfert bloqué et permettre la relance.
- [ ] 9. Finitions : `/api/health`, bouton « Réparer… ».

Chaque lot ajoute un test qui échoue sans le correctif. Les lots 1 à 5 sont essayés sur la VM de recette avant publication en Stable.

## Nouvelle console React

Ne pas basculer : elle liste et ajoute des appareils, affiche la fiche et les notifications, sans action, installation, activité, image, modèle, réglage ni compte ([liste de parité](maquettes/console-react/PARITE.md)).

## À trancher

- Où corriger : recommandé, la console actuelle d'abord (gain immédiat), puis chaque écran React reprend la fonction.
- Ancien mot de passe d'un appareil : recommandé, ne pas rétablir l'affichage et le redéfinir à la réinstallation.
- Installation sans aucun modèle : recommandé, ne pas la rétablir (les lots 3 et 4 couvrent le besoin).
