# Contributing to TWT Deploy

Reports and ideas are welcome, in English or French: open an issue for a
reproducible bug or a substantial change.

**Code from outside is not merged yet**: the contribution agreement is being
prepared. Please open an issue before you spend time on a change.

The rest of this page applies to every change. In a pull request, describe the
behavior, the affected installation methods, and the tests you ran. Update
both README versions if the user-facing setup, limitations, or release links
change.

For application changes, the [Debian 13 CI workflow](.github/workflows/application-ci.yml)
defines the test environment and commands. Build it with
`docker build --tag pxe-tools-application-test:local tests/ci` from the
repository root. The same workflow runs the Rust unit tests on every pull
request; run them locally with `cargo test --locked` in `server/`. It also signs
in through a disposable Keycloak: after `cargo build --locked` in `server/`, run
`python3 tests/integration/test_oidc_keycloak.py` (Docker required). Use a
dedicated host or isolated network for tests that exercise DHCP, PXE boot,
disk operations, or Ansible. See the
[architecture and packaging guide](docs/native-preparation.md).

Keep the existing license and attribution for any third-party material you
include. Document its origin and applicable notices in the
[third-party inventory](THIRD-PARTY.md). Follow the [security policy](SECURITY.md)
for private vulnerability reports.

## Contribuer à TWT Deploy

Les signalements et les idées sont bienvenus, en français ou en anglais : ouvrez
une issue pour un bug reproductible ou un changement substantiel.

**Aucun code extérieur n’est fusionné pour l’instant** : l’accord de contribution
est en préparation. Ouvrez une issue avant de passer du temps sur un changement.

Le reste de cette page vaut pour tout changement. Dans la pull request,
décrivez le comportement, les modes d’installation concernés et les tests
exécutés. Modifiez les deux README si les instructions, les limites ou
les liens vers les versions changent.

Pour les changements applicatifs, le [workflow CI Debian 13](.github/workflows/application-ci.yml)
définit l’environnement et les commandes de test. Depuis la racine du dépôt,
construisez-le avec `docker build --tag pxe-tools-application-test:local tests/ci`.
Ce workflow exécute aussi les tests unitaires Rust sur chaque pull request ;
lancez-les en local avec `cargo test --locked` dans `server/`. Il essaie aussi la
connexion par un Keycloak jetable : après `cargo build --locked` dans `server/`,
lancez `python3 tests/integration/test_oidc_keycloak.py` (Docker requis). Utilisez un hôte
dédié ou un réseau isolé pour les essais DHCP, de démarrage PXE, d’opérations
disque ou d’Ansible. Consultez le
[guide de préparation et de distribution](docs/native-preparation.md).

Conservez les licences et attributions des éléments tiers ajoutés. Renseignez
leur provenance et les notices applicables dans l’[inventaire](THIRD-PARTY.md).
Pour une vulnérabilité, suivez la [politique de sécurité](SECURITY.md).
