# Windows Server : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** importer une ISO Windows Server, l'installer sans écran depuis la console, puis la provisionner par Ansible en SSH.

**Architecture:** trois PR indépendantes sur le pipeline WinPE existant (wimboot, `start.cmd`, DISM, fichier de réponse servi en HTTPS épinglé). PR A : installation Server sans écran. PR B : import par lien Evaluation Center. PR C : provisionnement Ansible par SSH et documentation.

**Tech Stack:** Rust (`server/src/web/`), Python du worker (`docker/worker/scripts/`, `app/worker.py`), scripts Windows (`tools/windows-pxe/`), JavaScript de la console (`server/src/web/ui/navigation.js`).

**Spec:** `docs/superpowers/specs/2026-12-18-windows-server-design.md`

## Global Constraints

- Données fictives uniquement : MAC `02:00:00:…`, IP `192.0.2.x`, domaines `.invalid`.
- Aucun label `ci:pxe-*`, aucun workflow QEMU ; preuves : `cargo test` et CI applicative.
- Cargo : `CARGO_BUILD_BUILD_DIR="$PWD/target/build-isole" cargo test --locked` dans `server/`.
- Une PR par étape, en français : Problème / Correction / Vérifications / Non vérifié, essai réel décrit.
- Ne pas fusionner soi-même ; jamais de push forcé ; fusion de `main` (pas de rebase) quand une PR voisine est fusionnée.
- Ordre : A (#342, fusionnée le 18/12) ; B (#343) partie de `main` ; C après #342, #336 et #338 (toutes fusionnées).

## Review Focus

- Clé produit saisie en minuscules ou avec espaces : normalisée en majuscules, espaces refusés (pas d'échec d'installation silencieux).
- Mot de passe Administrator trop faible pour la stratégie de complexité de Windows Server : refusé dans la console, pas à l'OOBE.
- Affectation existante enregistrée avant la PR (JSON `unattended` sans champ `server`) : relue comme une configuration de poste, sans erreur.
- Modèle Server choisi puis modèle Windows 11 dans la même page : seul le jeu de champs du modèle courant est envoyé.
- Mot de passe et clé jamais présents en clair dans la base ni dans `pxe-start.cmd`, oubliés au signal `installed`.

---

## PR A — Installation Windows Server sans écran

Branche : `feat/windows-server-installation`.

### Task A1 : reconnaître les éditions Server

**Files:**
- Modify: `server/src/web/winpe.rs` (struct `Edition`, `Editions::load`, nouvelle méthode)
- Modify: `server/src/web/winpe/stock.rs` (champ `Image::id` lisible par `winpe`)
- Test: `server/src/web/winpe.rs` (`mod tests`)

**Interfaces:**
- Produces: `Editions::server(&self, id: &str) -> bool` : vrai si l'édition vient d'une ISO et que son `EDITIONID` (`Image::id`) commence par `Server`.

- [ ] Écrire `server_editions_are_recognised_from_the_iso_edition_id` : un dossier temporaire `media/windows/<sha>/` avec `media.json` (index 1 `ServerStandard`, index 2 `Professional`) et des fichiers non vides ; `Editions::load(root)` ; `server("iso:<sha>:1")` vrai, `server("iso:<sha>:2")` faux, `server("windows11-professional")` faux.
- [ ] Vérifier l'échec, implémenter (`Edition { server: bool, .. }`, rempli dans `Editions::load`), vérifier le succès, commit.

### Task A2 : fichier de réponse Server

**Files:**
- Modify: `server/src/web/winpe/answer.rs`
- Modify: `server/src/web/testing.rs` (déplacer `master_key()` depuis `ansible_webhook.rs` pour une seule clé de test par processus)
- Modify: `server/src/web/ansible_webhook.rs` (utiliser `testing::master_key`)
- Modify: `server/src/web/devices/windows.rs` (appel `forget_secrets`)

**Interfaces:**
- Produces: `Unattended::server(computer_name: &str, locale: &str, password: &str, product_key: &str) -> Result<Option<Unattended>, ErrorBox>` ; `product_key` vide = aucune clé ; clé acceptée `[A-Za-z0-9]{5}(-[A-Za-z0-9]{5}){4}`, stockée en majuscules et scellée.
- Produces: `Unattended::forget_secrets(&mut self)` (remplace `forget_password`) : oublie mot de passe et clé.
- Sérialisation : `username` avec `#[serde(default)]`, `server: bool` avec `#[serde(default)]`, `sealed_product_key: Option<String>` ; une affectation ancienne se relit.
- Mot de passe Server : 8 à 127 unités UTF-16, au moins trois catégories parmi majuscule, minuscule, chiffre, autre ; ne contient pas `administrator` (casse ignorée).
- XML Server : `specialize` → `ComputerName`, `ProductKey` si présente ; `oobeSystem` → `International-Core` (4 champs), `UserAccounts/AdministratorPassword` (`PlainText` true), `OOBE` : `HideEULAPage`, `HideLocalAccountScreen`, `HideOEMRegistrationScreen`, `HideOnlineAccountScreens`, `HideWirelessSetupInOOBE` à `true`, `ProtectYourPC` à `3`. Ni `LocalAccount`, ni `SkipMachineOOBE`, ni `AutoLogon`.

- [ ] Tests : `server_answer_sets_the_administrator_password_without_local_account` (valeur échappée `<&"'`, `HideLocalAccountScreen`, pas de `LocalAccount`, pas de `ProductKey`) ; `server_answer_adds_a_normalised_product_key` (clé minuscule → majuscule dans `<ProductKey>`) ; `server_settings_refuse_weak_passwords_and_malformed_keys` (`password1` sans 3 catégories, `Administrator1!x`, clé de 4 groupes, clé avec espace) ; `forgetting_secrets_drops_password_and_key` ; `bindings_saved_before_server_support_still_load` (JSON `{"username":"pxe","computer_name":"PC","locale":"fr-FR"}`).
- [ ] Vérifier l'échec, implémenter, vérifier, commit.

### Task A3 : formulaire et affectation

**Files:**
- Modify: `server/src/web/devices/windows.rs` (`serve`)
- Modify: `server/src/web/ui/navigation.js` (bloc `[data-winpe-preset]`)
- Test: `server/src/web/devices/windows_tests.rs` (nouveau, déclaré `#[cfg(test)] #[path]` comme `install_tests.rs`)

**Interfaces:**
- Consumes: `Editions::server`, `Unattended::server`.
- HTML : option de modèle Server avec `data-winpe-stock data-winpe-server` ; nouveau `<fieldset hidden disabled data-winpe-server-account>` (Nom du poste, Mot de passe du compte Administrator, Langue du média, Clé de produit facultative `name="product_key"`) à côté de `data-winpe-account`.
- Champ `product_key` accepté seulement pour un modèle Server en mode automatique ; `username` refusé pour un modèle Server ; 422 sinon.
- JS : `automatic` active `data-winpe-server-account` si l'option porte `data-winpe-server`, sinon `data-winpe-account` ; l'autre reste `hidden`/`disabled`, ses mots de passe vidés.

- [ ] Tests (`DatabaseFile` avec réseau PXE `192.0.2.0/24`, machine UEFI amd64 avec disque à numéro de série, modèles `iso:<sha>:1` Server et `:2` client) : `server_model_offers_the_administrator_fieldset` ; `server_assignment_seals_the_password_and_key` (303, JSON `server: true`, aucun secret en clair) ; `server_assignment_refuses_a_username_and_client_refuses_a_key` (422 ×2).
- [ ] Vérifier l'échec, implémenter, vérifier, commit.

### Task A4 : vérification et PR

- [ ] `cargo test --locked` complet (build isolé), `cargo clippy` si la CI le lance.
- [ ] Essai local de la console (banc fictif des notes partagées, Playwright) : bascule des deux jeux de champs, envoi d'une affectation Server.
- [ ] PR « Installer Windows Server sans écran » avec l'essai réel : ISO d'évaluation 2025 importée par fichier, Datacenter Core et Standard Desktop, aucun écran, Administrator utilisable ; clé produit avec une ISO en volume si disponible.

## PR B — Import et catalogue Evaluation Center (#343)

Branche : `feat/windows-server-evaluation-import`. Le catalogue a été ajouté le 18/12 à la demande de William : les liens d'évaluation sont publics, la console les propose sans lien à copier.

- [x] Liens Evaluation Center validés par couple hôte et chemin à chaque saut, côté Rust (`media.rs` : `evaluation_center`, `fwlink_query`, `evaluation_link`) et worker (`windows-netboot.py` : `microsoft_iso_url`, `evaluation_center_link`) ; `download()` prend `validate_url=` et `final_hosts=` (le corps final vient d'un hôte de fichiers Microsoft).
- [x] Empreinte facultative pour ces seuls liens : `Import::valid()` et `prepare()` (mode `computed`) ; le média est rangé sous l'empreinte calculée, affichée en fin de tâche.
- [x] Suffixe « · Server Core » depuis `INSTALLATIONTYPE`.
- [x] Catalogue `SERVER_EVALUATIONS` (2025 et 2022 × 8 langues, vérifié le 18/12/2026 par requêtes `HEAD`) et source `WindowsSource::Evaluation` : listes version et langue, mention de licence, tâche affichée « Windows Server (évaluation) ».
- [x] Tests : Rust (catalogue, formulaire, correspondance formulaire → lien, liens refusés, source de la tâche), `tests/unit/test_windows_netboot.py` (validation par saut, hôte étranger, corps servi par un redirecteur, empreinte calculée, ISO déjà prête, XML Server), `test_server_fresh_distribution.sh` (nouvelle source).
- [x] Revue indépendante : libellé « Lien direct » rétabli, hôte de fichiers exigé pour le corps final. Mineurs reportés : étape « Vérification de l'empreinte » affichée pendant le calcul ; `aka.ms` dans `PXE_MEDIA_DOWNLOAD_HOSTS` refusé tard ; image Core sans nom.

## PR C — Provisionnement Ansible par SSH

- [x] Modèle Windows Server porteur d'un playbook et de ses variables (formulaire, import, refus pour une édition client ou un compte sans droit Ansible) ; surcharge à l'affectation.
- [x] Affectation : playbook exigé en configuration automatique d'une édition Server, avec clé publique et compte technique (20 caractères au plus) ; `installed` ouvre l'action `install_only`, l'installation (`ansible_status='pending'`), le nom d'hôte et le jalon `os_first_boot_expected`.
- [x] `pxe-tools-ssh.ps1` servi en HTTPS épinglé (`/pxe/windows/start/<clé>/pxe-tools-ssh.ps1`) et déposé par `start.cmd` avec `SetupComplete.cmd` ; compte, clé, OpenSSH, shell PowerShell, pare-feu limité au serveur, puis `pxe-winpe.exe ready`.
- [x] Signal `POST …/<clé premier démarrage>/ready` en HTTPS seulement : `ready` + clé Ed25519 pose `os_first_boot` (clé et adresse dans le jalon) ; `failed` + étape connue met l'installation et la machine en échec.
- [x] Worker : clé d'hôte écrite dans `known_hosts` sous le compte Ansible (nom en minuscules et adresse), refus sans clé valide, pas de rendu `postboot.sh`.
- [x] Revue indépendante : affectation verrouillée pendant le provisionnement, reçu des sources approuvées lié à l'affectation, disque gardé comme cible de démarrage jusqu'à la fin de l'action, réessai refusé sans premier démarrage confirmé, clé de registre OpenSSH conservée.
- [x] `docs/windows-server.md`.

Décisions prises en cours de route :

- Signal distinct `ready` plutôt qu'un `first-boot` enrichi — `first-boot` passe en HTTP clair et la clé d'hôte doit venir du canal épinglé — coût si faux : une route de plus à maintenir.
- `known_hosts` écrit par le worker et non par la console — seul le worker prend l'identité du compte Ansible, propriétaire de ce fichier — coût si faux : une clé reçue n'est inscrite qu'au lancement du playbook.
- Aucune attente allongée côté worker — le répartiteur ne livre le travail qu'après `os_first_boot`, sans délai maximal, comme pour Linux — coût si faux : une cible qui ne répond jamais laisse l'action en cours jusqu'à son annulation.
- `ansible_shell_type: powershell` déclaré par l'inventaire, pas en `-e` comme le prévoyait la spec — une variable supplémentaire s'applique à tous les hôtes, `localhost` compris, et manquerait au redéploiement — coût si faux : un inventaire sans cette variable fait échouer le playbook, avec l'indication dans son journal.
- `ready` reste accepté sur la seule foi de l'adresse source et des clés du plan — un attaquant actif sur le segment PXE peut déjà remplacer `pxe-start.cmd`, servi en HTTP — coût si faux : une clé d'hôte usurpée sur un réseau de démarrage hostile.
- `first-boot` retiré du fichier de réponse en mode provisionné — seul `ready` confirme le premier démarrage — coût si faux : aucun jalon si `SetupComplete.cmd` ne s'exécute pas.
