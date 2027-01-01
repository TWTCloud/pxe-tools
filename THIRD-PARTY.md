# Inventaire des composants tiers

TWT Deploy est distribué sous GNU AGPL version 3 ; les composants tiers
conservent leurs propres licences et conditions. Les notices et textes
correspondants sont inclus sous `third_party/licenses/`. Pour les outils
statiques, la distribution des binaires doit toujours être accompagnée de la
mise à disposition des sources et des matériaux de reliage décrits ci-dessous.

| Élément présent dans la préparation | Constat | Reste à vérifier |
| --- | --- | --- |
| `app/public/htmx.min.js` | Identique octet pour octet à `dist/htmx.min.js` de htmx v1.9.12. Licence amont Zero-Clause BSD, reproduite dans `third_party/licenses/htmx-0BSD.txt`. | Vérifier les éventuelles mises à jour et conserver la notice dans les artefacts. |
| `app/public/style.tailwind.css` | La feuille générée porte l’en-tête Tailwind CSS v4.3.3, MIT. La licence amont correspondante est dans `third_party/licenses/tailwindcss-MIT.txt`. Depuis le 17 novembre 2026, elle est régénérée depuis la racine du dépôt avec `@tailwindcss/cli` 4.3.3 (sources détectées automatiquement). | Épingler et vérifier l’outil utilisé par les scripts de développement ; qualifier séparément les ressources provenant d’autres projets. |
| `app/public/fonts/*.woff2` | Sous-ensembles latin et latin étendu de Mona Sans (The Mona Sans Project Authors) et de JetBrains Mono (The JetBrains Mono Project Authors), repris tels quels des paquets npm `@fontsource-variable/mona-sans` et `@fontsource-variable/jetbrains-mono` 5.3.0. Licence SIL Open Font License 1.1, textes dans `third_party/licenses/mona-sans-OFL-1.1.txt` et `third_party/licenses/jetbrains-mono-OFL-1.1.txt`. | Conserver les notices avec les fichiers ; ne pas renommer les polices modifiées sous un nom réservé (« Mona »). |
| `app/public/img/distros/*.svg` | Les tracés correspondent à une révision identifiée de Simple Icons ; le titulaire du projet confirme les droits d'utilisation des fichiers actuels. Les références, attributions et textes identifiés figurent dans `third_party/licenses/distribution-logos.md` et les textes CC BY-SA associés. | Conserver ces notices et vérifier séparément tout nouveau logo ou toute nouvelle version avant redistribution. |
| `docker/pxe-tools/keyrings/pxe-oracle-ol9.gpg` | Copie binaire de la clé publique de signature publiée par Oracle pour vérifier les empreintes des ISO. Sa provenance et son empreinte figurent dans la [notice des trousseaux](docker/pxe-tools/keyrings/README.md). | Vérifier les nouvelles clés auprès d’Oracle en cas de rotation. |
| `console/` : nouvelle console (JavaScript et CSS construits dans `console/dist`) | Paquets npm épinglés par `console/package-lock.json` et livrés dans le code construit : `@cloudflare/kumo` 2.22.0 (`third_party/licenses/kumo-MIT.txt`), qui recopie dans ses fichiers `@base-ui/react` 1.9.0 et `@base-ui/utils` 0.5.0 (`base-ui-MIT.txt`), `@floating-ui/core` et `dom` 1.8.0, `react-dom` 2.1.9 et `utils` 0.2.12 (`floating-ui-MIT.txt`) et `cn` 0.4.0 (`cn-MIT.txt`) ; `@phosphor-icons/react` 2.1.10 (`phosphor-icons-MIT.txt`) ; `react` et `react-dom` 19.3.1, `scheduler` 0.28.0 et `use-sync-external-store` 1.7.0 (`react-MIT.txt`) ; feuille de style produite par Tailwind CSS 4.3.5 (`tailwindcss-MIT.txt`). Les polices de `console/src/assets/fonts/` sont les sous-ensembles latin et latin étendu de Hanken Grotesk (The Hanken Grotesk Project Authors, paquet npm `@fontsource-variable/hanken-grotesk` 5.2.8, `third_party/licenses/hanken-grotesk-OFL-1.1.txt`) et la police JetBrains Mono ci-dessus ; les logos de `console/src/assets/` sont des copies de ceux de l’ancienne console. | Refaire cette liste à chaque montée de version, à partir des modules réellement présents dans la construction. |
| `docker/pxe-tools/static-bin/{smartctl,badblocks,dmidecode,chvt}` | Les quatre exécutables proviennent des sources ou paquets Debian identifiés dans leur README. Les notices correspondantes sont sous `third_party/licenses/static-helpers/`. | Les sources et les moyens de reliage doivent être mis à disposition à l'emplacement indiqué dans `third_party/licenses/static-helpers/SOURCE-PREPARATION.md` et conservés avec les versions correspondantes. Les essais SMART et de diagnostic sur matériel réel restent à compléter. |
| `s6-overlay` dans l’image Docker | Version 3.2.0.0, notice ISC amont dans `third_party/licenses/s6-overlay-ISC.txt` ; notices ISC de dix composants aux versions épinglées dans `third_party/licenses/s6-bundled/`. | Refaire la vérification ci-dessous à chaque changement de version. |
| Dépendances installées par APT | Le paquet expérimental déclare notamment nginx, dnsmasq, PHP, GRUB, shim, Syslinux et plusieurs bibliothèques via les paquets de distribution. | Vérifier séparément leurs notices et obligations pour chaque artefact ou image distribués ; ne pas attribuer ces composants à la licence du socle. |
| Code et éléments repris | La base est issue de l’application existante et de travaux de préparation. Le titulaire a confirmé les droits sur le contenu applicatif identifié pendant la revue des contributions. | Vérifier séparément les composants tiers, les éléments graphiques, la provenance de la feuille de style et les autres contributions éventuelles. Aucun commit privé ne doit être repris dans l’historique public. |

La comparaison du fichier htmx a été faite avec le fichier amont du tag v1.9.12.
Le texte Tailwind a été obtenu depuis le tag v4.3.3. Le texte CC0 provient du
projet Simple Icons ; il ne couvre pas automatiquement les marques ou chaque
icône, qui peuvent avoir des conditions propres.

Le module d’applications télécharge les images officielles de [Nextcloud](https://github.com/nextcloud/docker),
[Dolibarr](https://github.com/Dolibarr/dolibarr-docker), [DocuSeal](https://github.com/docusealco/docuseal),
[PostgreSQL](https://github.com/docker-library/postgres), [MariaDB](https://github.com/MariaDB/mariadb-docker),
[Valkey](https://github.com/valkey-io/valkey-container) et [Caddy](https://github.com/caddyserver/caddy-docker).
Chaque image est référencée par version et empreinte dans le catalogue. Le module
utilise les images amont et conserve la mention d’origine de DocuSeal, conformément
aux [conditions additionnelles du projet](https://github.com/docusealco/docuseal/blob/master/LICENSE_ADDITIONAL_TERMS).
Aucune des recherches automatiques ne remplace la revue des contenus et des
licences des fichiers effectivement publiés.

Le `chvt` dont la source n'était pas retrouvée a été remplacé par l'applet du
paquet Debian `busybox-static` identifié. Les sources correspondantes, la
configuration, les objets et les résultats de reliage sont détaillés dans la
notice des outils statiques. Les tests n'établissent pas l'équivalence de
tous les usages sur du matériel physique.

Revue supplémentaire du 12 novembre 2026 : les sept tracés SVG des
distributions correspondent aux tracés Simple Icons à la révision
`cd796c98565fc466923fc1128b962e133fa3c612`. Le manifeste amont indique
notamment des conditions spécifiques pour Debian, Fedora et Rocky Linux ; une
licence non renseignée pour une icône ne vaut pas autorisation. Le titulaire du
projet confirme disposer des droits nécessaires pour les logos actuels ; les
notices d'attribution ont été préparées séparément.

L’image de préparation construite sur Debian 13 contenait 219 paquets de la
distribution, chacun avec un fichier `copyright`. Cette observation est liée à
cette construction précise et ne garantit pas les versions d’une future image.

### Composants de `s6-overlay`

Vérification du 28 décembre 2026, pour la version 3.2.0.0 et les deux architectures :

- **Archives** : celles publiées par le projet amont correspondent aux empreintes épinglées dans
  `docker/pxe-tools/Dockerfile`.
- **Chaîne de construction** : la recette amont (`conf/defaults.mk`, `mk/toolchain.mk`) impose les archives
  Skarnet GCC 14.1.0, `x86_64-linux-musl_pc` et `aarch64-linux-musl_pi4`. Elles indiquent la même révision de
  musl, `007997299248b8682dcbb73595c53dfe86071c83`. Les exécutables publiés ne portent plus de marque du
  compilateur : cette origine repose donc sur la recette, pas sur une comparaison des binaires.
- **BearSSL et musl** : licence MIT, notices jointes dans `third_party/licenses/s6-bundled/`.
- **Composants GCC** : un exécutable compilé par GCC peut contenir des parties de `libgcc`, sous GNU GPL
  version 3 avec la GCC Runtime Library Exception 3.1. Cette exception permet de distribuer l'exécutable sous
  la licence de son propre code, ici ISC. Les deux textes sont joints
  (`GPL-3.0.txt` et `GCC-RUNTIME-EXCEPTION-3.1.txt`) et l'offre de sources de l'image donne l'adresse des
  sources de GCC 14.1.0.

Les références des composants s6 et des versions Debian sont relevées par architecture dans les offres de
sources jointes aux images.

Les textes complets LGPL 2 et LGPL 2.1 associés aux notices des outils statiques
sont inclus. Les preuves de construction et de reliage, leur portée et leurs
limites sont précisées dans [la notice des utilitaires statiques](third_party/licenses/static-helpers/SOURCE-PREPARATION.md). Les archives sont disponibles à l’adresse indiquée dans cette notice et doivent
rester accessibles tant que les exécutables correspondants sont distribués.

Les distributions Rust de la bêta 13 joignent les notices des crates utilisées,
les notices de la bibliothèque standard et l’inventaire de sources dans
`/usr/share/doc/pxe-tools/rust/`. L’inventaire indique l’URL de chaque archive
de crate et l’empreinte issue de `server/Cargo.lock`, ou la révision pour une
dépendance Git. Il figure aussi dans les
offres de sources Docker publiées pour les deux architectures.

La connexion OpenID Connect ajoute la bibliothèque `one-auth` 0.2.0 (MIT ou
Apache-2.0) et sa pile (`openidconnect`, `oauth2`, `rsa`, `chrono`…) : 107
crates de plus sous Linux, chacune avec son fichier de licence (MIT, Apache-2.0,
BSD, ISC, Zlib, Unicode-3.0), recueilli par `packaging/ci/collect-rust-notices.py`.
`openidconnect` vient d’une révision Git de son dépôt, qui passe à `rsa` 0.10 et
écarte RUSTSEC-2023-0071 (attaque Marvin) avant qu’une version publiée ne le
fasse. L’inventaire donne pour elle la révision et l’archive GitHub au lieu
d’une archive de crate et de son empreinte. RUSTSEC-2026-0543 signale que
`chrono` n’est plus maintenu ; `openidconnect` et `oauth2` l’exposent dans leur
API.

## Sources des versions distribuées

La [version 0.1.0 bêta 42](https://github.com/TWTCloud/twt-deploy/releases/tag/v0.1.0-beta42)
fournit pour chaque image Docker un inventaire `docker-sources-<architecture>.json`
avec la révision de TWT Deploy, l’empreinte de configuration de l’image, les
sources identifiées de Debian, des crates Rust et de s6-overlay, ainsi qu’un
lien vers les utilitaires statiques. Les deux inventaires correspondent aux
empreintes amd64 et arm64 de l’index GHCR de cette version.

Les [sources et matériaux de reliage des utilitaires statiques](https://github.com/TWTCloud/twt-deploy/releases/tag/sources-2026-11-12)
sont publiés avec leurs empreintes. Les paquets APT et les images Docker
contiennent les textes et notices de licence sous `/usr/share/doc/pxe-tools/`.
