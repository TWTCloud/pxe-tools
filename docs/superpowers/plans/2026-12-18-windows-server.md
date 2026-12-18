# Windows Server : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** importer une ISO Windows Server, l'installer sans écran depuis la console, puis la provisionner par Ansible en SSH.

**Architecture:** trois PR indépendantes sur le pipeline WinPE existant (wimboot, `start.cmd`, DISM, fichier de réponse servi en HTTPS épinglé). PR A : installation Server sans écran. PR B : import par lien Evaluation Center. PR C : provisionnement Ansible par SSH et documentation.

**Tech Stack:** Rust (`rust/src/web/`), Python du worker (`docker/worker/scripts/`, `app/worker.py`), scripts Windows (`tools/windows-pxe/`), JavaScript de la console (`rust/src/web/ui/navigation.js`).

**Spec:** `docs/superpowers/specs/2026-12-18-windows-server-design.md`

## Global Constraints

- Données fictives uniquement : MAC `02:00:00:…`, IP `192.0.2.x`, domaines `.invalid`.
- Aucun label `ci:pxe-*`, aucun workflow QEMU ; preuves : `cargo test` et CI applicative.
- Cargo : `CARGO_BUILD_BUILD_DIR="$PWD/target/build-isole" cargo test --locked` dans `rust/`.
- Une PR par étape, en français : Problème / Correction / Vérifications / Non vérifié, essai réel décrit.
- Ne pas fusionner soi-même ; jamais de push forcé ; fusion de `main` (pas de rebase) quand une PR voisine est fusionnée.
- Ordre imposé par les PR ouvertes : A d'abord (aucun fichier partagé) ; B après #337 (`images.rs`) ; C après #336 et #338 (`presets/native.rs`).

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
- Modify: `rust/src/web/winpe.rs` (struct `Edition`, `Editions::load`, nouvelle méthode)
- Modify: `rust/src/web/winpe/stock.rs` (champ `Image::id` lisible par `winpe`)
- Test: `rust/src/web/winpe.rs` (`mod tests`)

**Interfaces:**
- Produces: `Editions::server(&self, id: &str) -> bool` : vrai si l'édition vient d'une ISO et que son `EDITIONID` (`Image::id`) commence par `Server`.

- [ ] Écrire `server_editions_are_recognised_from_the_iso_edition_id` : un dossier temporaire `media/windows/<sha>/` avec `media.json` (index 1 `ServerStandard`, index 2 `Professional`) et des fichiers non vides ; `Editions::load(root)` ; `server("iso:<sha>:1")` vrai, `server("iso:<sha>:2")` faux, `server("windows11-professional")` faux.
- [ ] Vérifier l'échec, implémenter (`Edition { server: bool, .. }`, rempli dans `Editions::load`), vérifier le succès, commit.

### Task A2 : fichier de réponse Server

**Files:**
- Modify: `rust/src/web/winpe/answer.rs`
- Modify: `rust/src/web/testing.rs` (déplacer `master_key()` depuis `ansible_webhook.rs` pour une seule clé de test par processus)
- Modify: `rust/src/web/ansible_webhook.rs` (utiliser `testing::master_key`)
- Modify: `rust/src/web/devices/windows.rs` (appel `forget_secrets`)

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
- Modify: `rust/src/web/devices/windows.rs` (`serve`)
- Modify: `rust/src/web/ui/navigation.js` (bloc `[data-winpe-preset]`)
- Test: `rust/src/web/devices/windows_tests.rs` (nouveau, déclaré `#[cfg(test)] #[path]` comme `install_tests.rs`)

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

## PR B — Import Evaluation Center (après #337)

À détailler au démarrage, sur `main` à jour. Contenu figé par la spec, section 1 :
`media.rs::allowed_url` et `windows-netboot.py::microsoft_iso_path` validés par couple hôte et chemin à chaque saut (`go.microsoft.com/fwlink[/p]/?linkid=<chiffres>`, `aka.ms`, `software-static…/dbazure/<id>/<fichier>.iso`, `…/sg/download/<id>/<fichier>.iso`) ; SHA-256 facultative pour ces seuls liens, empreinte calculée affichée ; suffixe « · Server Core » depuis `INSTALLATIONTYPE` ; aide avec les pages Evaluation Center et les limites de l'évaluation. Tests : Rust (liens acceptés et refusés), `tests/unit/test_windows_netboot.py` (XML Server), test du worker (redirection hors liste refusée).

## PR C — Provisionnement Ansible par SSH (après #336 et #338)

À détailler au démarrage. Contenu figé par la spec, section 3 : rôle Ansible sur un modèle Windows Server ; script `SetupComplete` servi par le canal HTTPS épinglé ; `installed` crée l'installation et le nom d'hôte ; `first-boot` porte la clé d'hôte SSH, pose `os_first_boot` et alimente `known_hosts` ; attente Windows allongée ; `-e ansible_shell_type=powershell` ; `docs/windows-server.md`.
