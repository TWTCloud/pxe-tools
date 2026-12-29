<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Références visuelles de la console

La [CI visuelle](../../.github/workflows/console-visual-ci.yml) compile le point de départ commun (`git merge-base`, y compris pour une PR empilée) et la tête exacte d’une PR dans deux répertoires Cargo distincts et capture les deux avec le même banc. `seed.py` crée des bases SQLite jetables, d’abord sans données métier, puis avec la fixture peuplée (appareils, opérations et médias fictifs). Le schéma SQLite et le catalogue des étapes proviennent du SHA capturé. Les parcours qui programment des opérations écrivent dans cette base locale. La console écoute sur la boucle locale et le conteneur de capture est isolé du réseau.

## Matrice

Le banc produit **502 images par SHA** avec le catalogue RHEL 9, ou **498** avec une base antérieure à ce parcours. Chaque état est capturé à **1440 × 900** et à **390 × 844**, en **clair** et **sombre**, avec une densité de 1 et une locale `fr-FR`. Les états de navigation mobile sont propres à 390 px. Pour les dialogues et menus ouverts, l’image montre la fenêtre visible. L’index `index-captures.json` donne l’identifiant stable, la route, le titre et les dimensions mesurées pour chaque image. Les plages ci-dessous reprennent les préfixes des fichiers générés par [`capture.py`](capture.py).

| Captures | Pages et états |
| --- | --- |
| `01`–`07` | Assistant. Accueil, code, code refusé, compte, rôle réseau, options et vérification. |
| `08`–`10` | Connexion normale et refusée, réinitialisation en cours et en échec. |
| `11`–`17` | Vue d’ensemble, inventaire et activité vides. Premier démarrage des tâches, bibliothèque d’images, transferts et modèles vides. |
| `20`–`25`, `33`, `76` | Vue d’ensemble et inventaire peuplés. Ajout d’appareil. Fiche nommée, sans nom, sans relevé ou introuvable. Correction de l’état ouverte sur la fiche. |
| `26`–`32` | Choix de système, Debian guidé bloqué, Debian avancé et sa revue, Ubuntu, Windows sans relevé et mode automatisé. Formulaires d’effacement et de diagnostic. |
| `34`–`35` | Déploiement groupé et sa revue, confirmation de suppression groupée. |
| `36`–`46` | Activité globale et par appareil, installations. Suivi en attente, en cours, terminé, en échec, d’effacement et de diagnostic. Tâches du serveur et détails réussi ou échoué. |
| `47`–`55` | Bibliothèque, transferts, catalogue et stockage des ISO. Imports de médias, de Windows ISO, de WinPE et de RHEL. Le parcours RHEL 9 sélectionne un DVD au clavier et capture le formulaire de téléchargement puis le panneau d’import du DVD ouvert. Une base antérieure affiche le formulaire historique. |
| `56`–`63`, `94` | Liste des modèles, nouveau modèle, réglages Debian et Windows, import, détail, duplication et options. |
| `64`–`75` | Paramètres généraux, réseau, iPXE, Ansible, console, certificats, WinPE. Comptes, jetons, profil et route introuvable. |
| `77`–`79`, `avant-*` | Premier écran et opérations de la fiche, matériel et partitions ouverts, confirmations d’alimentation. Six cadrages de la fiche et de ses sections. |
| `80`–`83`, `95`–`98` | Confirmations de réinitialisation, notifications, recherche rapide, navigation mobile et apparence du compte. Ajout de compte et de droits OIDC fictifs, création de jeton et écran Linux des mises à jour APT. |
| `84`–`89` | Ajout refusé, nouvel appareil et premier relevé simulé. Saisie et refus d’installation ou d’effacement, programmation et suivi simulés. |
| `90`–`93` | Fiche avec installation en cours et historique détaillé des opérations d’installation, d’effacement et de diagnostic. |
| `99` | Onglets RHEL 9, Windows et Proxmox VE du catalogue. Le formulaire de langue Windows Server suit la sélection de 2025 et 2022 au clavier. Une base antérieure affiche le formulaire d’évaluation historique. Proxmox VE est capturé avant sa première actualisation, avec la source indisponible sans cache, avec un catalogue actualisé et avec le dernier catalogue vérifié lorsque la source est indisponible. Les médias et les préparations Proxmox VE sont simulés à la fin de chaque série. |

## Environnement de référence

Le navigateur est **Chromium 145.0.7632.0** (révision Playwright 1208), piloté par **Playwright 1.58.0**. Le [Dockerfile](Dockerfile) épingle par digest l’image Ubuntu Noble utilisée pour Chromium et les polices système, dont Liberation, FreeFont et Noto Color Emoji. La fonte principale, Mona Sans variable latin, est fournie par le [fichier versionné](../../app/public/fonts/mona-sans-latin-wght-normal.woff2) intégré au binaire Rust du SHA capturé. Le cycle de rendu attend les polices et désactive les animations pour la prise d’image. Le navigateur demande une réduction des mouvements et utilise le fuseau **UTC**. L’horloge de référence du navigateur et de la console isolée est le **19 décembre 2026 à 12 h UTC**.

## Rejouer la comparaison

Depuis la racine du dépôt sous Ubuntu 24.04, avec Docker, Rust 1.96.0 et un compilateur C, capturer deux fois le même binaire. Les fichiers restent dans le dossier temporaire annoncé par le comparateur.

```sh
audit_dir=$(mktemp -d)
mkdir "$audit_dir/bin" "$audit_dir/captures"
cargo +1.96.0 build --locked --manifest-path server/Cargo.toml --target-dir "$audit_dir/target"
cp "$audit_dir/target/debug/pxe-tools-server" "$audit_dir/bin/"
cc -O2 -Wall -Wextra -Werror -fPIC -shared tools/ui-audit/fixed-clock.c \
  -o "$audit_dir/bin/ui-audit-clock.so" -ldl
docker build --tag pxe-ui-audit:local tools/ui-audit
for side in before after; do
  docker run --rm --init --network none --cap-drop ALL --security-opt no-new-privileges \
    --shm-size=1g --user "$(id -u):$(id -g)" \
    --mount "type=bind,src=$PWD,dst=/source,readonly" \
    --mount "type=bind,src=$audit_dir/bin,dst=/binaries,readonly" \
    --mount "type=bind,src=$audit_dir/captures,dst=/captures" \
    --workdir /source pxe-ui-audit:local \
    python tools/ui-audit/capture.py --binary /binaries/pxe-tools-server \
      --clock-library /binaries/ui-audit-clock.so --include-linux-apt --output "/captures/$side"
done
sha=$(git rev-parse HEAD)
python3 tools/ui-audit/compare.py "$audit_dir/captures" --base-sha "$sha" --head-sha "$sha"
```

Les [tests navigateur de l’Inventaire](test_inventory.py) tournent sur le binaire de tête dans le même job. Pour les rejouer, garder les montages `/source` et `/binaries` et lancer dans le même conteneur `python tools/ui-audit/test_inventory.py --binary /binaries/pxe-tools-server --fixture-repo /source --clock-library /binaries/ui-audit-clock.so`.

Le [test du mot de confirmation](test_copy_word.py) sélectionne et copie les mots sous Chromium, Firefox et WebKit, avec et sans `navigator.clipboard`. Pour le rejouer dans le même conteneur, ajouter `--env HOME=/tmp` et lancer `python tools/ui-audit/test_copy_word.py --binary /binaries/pxe-tools-server --fixture-repo /source`.

## Déclarer les routes modifiées

Ajouter dans le corps de la PR une ligne par route dont le rendu change. Utiliser le chemin exact de l’index, sans les paramètres de recherche ni l’ancre. Le chemin `/admin/inventaire` couvre aussi les menus et dialogues photographiés sur ce fond. Une fiche ou un formulaire à une autre route se déclare séparément.

```text
UI-Scope: /admin/inventaire
```

Sans ligne `UI-Scope:`, toute différence échoue. Une route déclarée doit figurer dans au moins un index. Toute capture ajoutée, retirée ou modifiée sur une route hors périmètre fait échouer le contrôle. Une modification du corps de la PR relance le contrôle. Dans la description de la PR, donner la raison des écarts attendus pour chaque route déclarée.

La migration du formulaire de téléchargement RHEL 9 de `/settings/images/rhel` vers `/settings/images/add` déclare les deux routes pour la capture `55-telechargement-rhel`.

La migration du formulaire de langue Windows Server de `/settings/images/media` vers `/settings/images/add` déclare les deux routes pour la capture `99-windows-server-langue`.

Le rapport `report.md` regroupe les écarts par route et relie chaque état modifié à ses PNG avant et après. L’artefact de la CI porte le SHA de la tête et le rapport identifie aussi le SHA de la base. Les références et les résultats restent dans l’artefact de l’exécution.
