# Essais de la console dans de vrais navigateurs

Cette suite ouvre la console servie par le **vrai serveur Rust** dans Chromium, Firefox et WebKit. Le serveur
travaille sur une base jetable, remplie par [`tools/ui-audit/seed.py`](../../tools/ui-audit/seed.py). Rien n’est
installé ni effacé : une opération demandée reste une ligne dans la base.

**La règle : tout point « À essayer » qui se fait dans un navigateur sans VM devient un essai ici.** Les essais
à la main ne gardent que ce qui exige une vraie machine : démarrage par le réseau, installation, provisionnement.

## Lancer la suite

Il faut Node.js (`.node-version`), Rust 1.96.0, Python 3 et OpenSSL. Depuis la racine du dépôt :

```bash
npm ci --prefix console
npm run build --prefix console
PXE_TOOLS_REQUIRE_CONSOLE=1 cargo +1.96.0 build --locked --manifest-path server/Cargo.toml
(cd console && npx playwright install chromium)
npm run e2e --prefix console -- --project=chromium
```

La console est compilée **dans** le serveur : après un changement dans `console/src`, relancez les deux constructions.

- un seul écran : `npm run e2e --prefix console -- --project=chromium fiche` ;
- avec le Chrome déjà installé, sans rien télécharger : `E2E_CANAL=chrome` devant la commande ;
- avec un serveur compilé ailleurs : `E2E_SERVEUR=/chemin/vers/pxe-tools-server` ;
- le rapport : `cd console && npx playwright show-report e2e/rapport`.

En CI, `.github/workflows/console-e2e.yml` lance les trois navigateurs sur toute PR qui touche la console, le
serveur ou les données d’essai, avec la seule boucle locale pour réseau. Le résumé du job donne le nombre d’essais
exécutés par navigateur. Un essai ignoré fait échouer la suite. En cas d’échec, l’artefact `console-e2e-report`
contient le rapport et les traces (`npx playwright show-trace trace.zip`).

## Ajouter le parcours d’un écran

Un fichier par écran, nommé comme sa page : `src/pages/fiche.tsx` → `fiche.e2e.ts`. Ce qui entoure tous les écrans
(menus, aide, recherche, thème) est dans `coquille.e2e.ts`, la copie d’une valeur dans `copie.e2e.ts`.

```ts
import { expect, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, verifierOuverture } from "./outils/controles.ts";

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/mon-ecran", "Titre de l’écran");
});

test("le menu se ferme avec Échap et rend le focus", async ({ page }) => {
  await ouvrir(page, "/mon-ecran", "Titre de l’écran");
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: "Actions" }), page.getByRole("menu"));
});
```

- `test` vient de `outils/essai.ts` : il fournit la session, le serveur, et fait échouer l’essai sur toute erreur
  dans la console du navigateur ou demande vers l’extérieur. `surveillance.tolerer(/…/)` accepte une erreur provoquée exprès.
- Chaque processus d’essai a son serveur et sa base, mais les essais d’un même processus les partagent. Un essai qui
  écrit crée son appareil avec `declarer` ou `preparer` (`outils/appareils.ts`) au lieu de changer ceux des données d’essai.
- Le résultat d’une écriture se vérifie dans la base : `serveur.base((b) => b.prepare("SELECT …").get(id))`.
- Cherchez les éléments par leur rôle et leur nom, comme un lecteur d’écran. Pas de pause fixe, pas de reprise automatique.
- Un écran modifié par une PR change ses essais dans la même PR.

### Un défaut connu

`test.fail(true, "Défaut de main : …")` garde un essai juste alors que le produit ne l’est pas encore : l’essai
s’exécute, son échec est attendu, et il devient **rouge dès que le défaut est corrigé**. La PR qui corrige retire la
ligne. Aujourd’hui :

| Essai | Défaut | Correction |
| --- | --- | --- |
| `copie` : au clic et au clavier, en HTTP | Pas de repli quand le navigateur retire `navigator.clipboard` | PR 449 |
| `coquille` : « Mon compte » se ferme quand on choisit une entrée | Le menu reste ouvert et masque la page | PR 417 |
| `fiche` : détail technique de chaque disque à 320 px | Le CID et le CSD d’une mémoire eMMC sont coupés | à faire |
| `coquille` : indicateur de chargement, sous Firefox seulement | La politique de sécurité (`style-src`) refuse l’animation SVG du trait, à chaque image | à faire |
| `installer` : long nom de modèle à 320 px | La liste « Modèle d’installation » sort de la carte | à faire |

## Copier en HTTP

`localhost` et `127.0.0.1` sont des contextes sécurisés, même en HTTP : un essai fait là ne prouve rien. `copie.e2e.ts`
ouvre donc la console à `http://console-pxe.test`, un nom réservé aux essais, à travers le relais de `outils/relais.ts`,
et vérifie d’abord que `window.isSecureContext` vaut `false`. Le relais est nécessaire parce que le serveur renvoie
toujours HTTP vers HTTPS. La copie est jugée en collant dans un champ, comme le ferait une personne.

## Avant la première session

`testNeuf` (`outils/essai.ts`) donne à chaque essai son propre serveur, jamais configuré, sans session : les écrans du
premier démarrage changent l’état du serveur et ne peuvent pas se le partager. `ouvrirEntree` ouvre leur adresse, qui est
celle du serveur et non une ancre de `/app/`.

## Ce que cette suite ne couvre pas

- La suppression réussie d’un appareil : le serveur exige un dossier TFTP appartenant à root. L’essai vérifie son vrai
  refus, puis joue la réponse d’un serveur installé.
- Le redémarrage du serveur, les mises à jour et tout ce que fait le service de traitement.
- Safari lui-même : WebKit sous Linux partage son moteur, pas son presse-papiers ni ses réglages de clavier.

## À ajouter par la PR qui apporte l’écran

| Parcours | PR |
| --- | --- |
| Systèmes et catalogue | 409 |
| Modèles d’installation : liste, édition, import | 410, 412 |
| Réglages du serveur | 414 |
| Ansible | 416 |
| Comptes, jetons et « Mon compte » | 417 |
| Partitionner à la main | 423 |
| Téléchargement resté bloqué : « bloqué », puis « Relancer le téléchargement » | 409 |
| Confirmation par saisie : le mot se copie au clic et au clavier, « Copié » s’affiche, le focus revient au champ, le mot reste sélectionnable | 442 |
| Le même parcours en HTTP hors contexte sécurisé | 449 |

`coquille.e2e.ts` vérifie qu’un écran pas encore porté renvoie à l’ancienne console : la PR qui porte le dernier le retire.
