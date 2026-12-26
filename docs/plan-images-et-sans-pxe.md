# Plan : images retirables, Alpine exigée pour PXE, usage sans PXE

Date : 26 décembre 2026. État : décidé, rien n'est codé. À lancer après la fusion des PR ouvertes
(pile de la console React, PR Ansible 454 à 462).

## Règles décidées

1. Toute image peut être retirée depuis la console, y compris Proxmox VE, Windows et Red Hat.
2. L'image Alpine de découverte est la seule exception : elle ne se retire que si le serveur PXE est désactivé.
3. Activer le serveur PXE exige qu'Alpine soit téléchargée et vérifiée. Tant qu'elle ne l'est pas, le serveur
   ne répond à aucune machine. Cela vaut pour l'assistant de premier démarrage comme pour les réglages.
4. PXE Tools peut servir sans PXE : seulement pour appliquer des playbooks à des machines déjà installées,
   y compris des serveurs distants (plan `docs/plan-provisionnement-sans-pxe.md`, PR 453, voie A retenue).

Pourquoi la règle 3 : un serveur PXE sans image de découverte laisse une machine inconnue sans rien à démarrer.

## Ce que le code fait déjà (lecture de `main` au commit `09b770f`, rien n'a été exécuté)

- Alpine est téléchargée par le worker, avec contrôle de l'empreinte SHA-256 et de la signature
  (`docker/worker/scripts/prepare-alpine-service.py`). Ensuite, seule la présence des fichiers est contrôlée
  (`server/src/alpine.rs`, `all_ready()`).
- L'assistant attend Alpine avant d'activer le réseau PXE (`server/src/web/onboarding.rs`).
- Les réglages activent PXE sans ce contrôle (`server/src/web/settings.rs`), et enregistrer depuis les réglages
  efface le plan en attente : on peut donc activer PXE après un échec de téléchargement.
- Sans Alpine, une machine inconnue reçoit un menu de repli Debian, qui échoue si aucune image Debian n'est
  présente.
- Les images Debian, Ubuntu, CentOS Stream, Fedora, AlmaLinux et Rocky se retirent déjà, avec leurs refus
  (transfert en cours, opération active, modèle qui en dépend).
- Proxmox VE, Windows, Red Hat et Alpine n'ont aucun retrait.
- En console seule, la carte Alpine est masquée : aucun bouton ne permet de la télécharger à l'avance.

## Lots

| Lot | Contenu | Dépend de |
|---|---|---|
| 1. Alpine exigée | Même contrôle dans les réglages, dans « Appliquer la configuration » et dans la tâche réseau que dans l'assistant. Refus clair, avec le bouton de téléchargement. | `main` |
| 2. Alpine vérifiée | À l'activation, recalculer l'empreinte des fichiers d'Alpine au lieu de tester leur seule présence. | 1 |
| 3. Télécharger Alpine à l'avance | Carte Alpine visible en console seule, avec téléchargement, progression et relance après un échec. | 1 |
| 4. Retirer Alpine | Retrait permis seulement si PXE est désactivé, sans activation en attente ni application en cours. Confirmation par saisie du nom. | 3 |
| 5. Retirer Proxmox VE, Windows et Red Hat | Tâche de retrait pour ces médias, avec les mêmes refus que les autres images (modèle qui en dépend, opération active). | `main` |
| 6. Écrans | Boutons « Retirer » et messages dans la console React. | 4, 5 et pile de la console |
| 7. Sans PXE | Dire dans l'assistant et les réglages que l'outil peut servir au seul provisionnement ; masquer ou refuser ce qui a besoin du réseau PXE (nouvel inventaire, secours). Suite : serveurs distants, PR 453. | 6 |

## Points à trancher en codant

- Mise à jour qui change la version d'Alpine alors que PXE est actif : garder l'ancienne image en service
  jusqu'à ce que la nouvelle soit vérifiée, plutôt que couper le serveur.
- Nettoyage des anciennes versions d'Alpine, absent aujourd'hui.
- Retrait d'un média Windows ou Red Hat utilisé par une installation en cours : refus, comme pour les autres.

## Essais réels à prévoir

- Activation depuis les réglages sans Alpine : refus, puis réussite après téléchargement.
- Téléchargement d'Alpine interrompu : le serveur PXE reste éteint.
- Retrait d'Alpine avec PXE actif : refus ; avec PXE désactivé : réussite, puis réactivation qui la retélécharge.
- Machine BIOS et machine UEFI démarrées pendant le téléchargement : aucune réponse du serveur.
