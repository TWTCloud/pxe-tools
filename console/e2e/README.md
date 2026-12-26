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
  écrit crée son appareil avec `declarer` ou `preparer` (`outils/appareils.ts`), son système avec `ajouterSysteme`
  (`outils/systemes.ts`), son modèle avec `dupliquerModele` (`outils/modeles.ts`), au lieu de changer ceux des données d’essai.
- `jouer` et `modifierReponse` (`outils/reponses.ts`) répondent à la place du serveur, seulement quand la vraie réponse
  changerait la machine ou demanderait un service absent. L’essai vérifie alors ce que la console envoie.
- Un mot de passe se saisit avec `saisirSecret` (`outils/controles.ts`) : Kumo recouvre le champ d’un masque du même nom.
- Le résultat d’une écriture se vérifie dans la base : `serveur.base((b) => b.prepare("SELECT …").get(id))`.
- Cherchez les éléments par leur rôle et leur nom, comme un lecteur d’écran. Pas de pause fixe, pas de reprise automatique.
- Un écran modifié par une PR change ses essais dans la même PR.

### Un défaut connu

`test.fail(true, "Défaut de main : …")` garde un essai juste alors que le produit ne l’est pas encore : l’essai
s’exécute, son échec est attendu, et il devient **rouge dès que le défaut est corrigé**. La PR qui corrige retire la
ligne. Aujourd’hui :

| Essai | Défaut | Correction |
| --- | --- | --- |
| `reglages` : rien n’est demandé avant de connaître les droits | Ouverte directement, la page lit toutes les sections, même celles que le compte ne voit pas | PR 414 |
| `reglages` : un lien direct arrive sur sa section | La page défile avant l’arrivée des données, qui repoussent la section hors de l’écran | PR 414 |
| `reglages` : la liste et le sommaire mènent à la section choisie | Deux défilements s’annulent, la page ne bouge pas | PR 414 |
| `ansible` : un long dossier de playbooks à 320 px | Le chemin ne va pas à la ligne | PR 416 |
| `comptes` : changer son mot de passe ne renvoie pas à la connexion | Un rappel d’activité parti pendant le changement porte l’ancienne session, et son refus ramène à la connexion | PR 417 |
| `partitionner` : le choix du disque et les réglages de l’installation à 320 px | Deux boutons ne vont pas à la ligne | PR 423 |

## Copier en HTTP

`localhost` et `127.0.0.1` sont des contextes sécurisés, même en HTTP : un essai fait là ne prouve rien. `copie.e2e.ts`
ouvre donc la console à `http://console-pxe.test`, un nom réservé aux essais, à travers le relais de `outils/relais.ts`,
et vérifie d’abord que `window.isSecureContext` vaut `false`. Le relais est nécessaire parce que le serveur renvoie
toujours HTTP vers HTTPS. La copie est jugée en collant dans un champ, comme le ferait une personne.

## Ce que cette suite ne couvre pas

- La suppression réussie d’un appareil : le serveur exige un dossier TFTP appartenant à root. L’essai vérifie son vrai
  refus, puis joue la réponse d’un serveur installé.
- L’effet réel des demandes jouées : démarrage par le réseau, port de la console, mises à jour, redémarrage, inventaire
  effacé, réinitialisation, approbation des sources Ansible, réservation de Windows, dossiers de stockage.
- Un certificat importé avec succès ou obtenu d’une autorité, un fournisseur d’identité et les droits par groupes.
- Le téléchargement chez Red Hat ou Microsoft : l’essai s’arrête au choix, sans jeton.
- Tout ce que fait le service de traitement après une demande.
- Safari lui-même : WebKit sous Linux partage son moteur, pas son presse-papiers ni ses réglages de clavier.
