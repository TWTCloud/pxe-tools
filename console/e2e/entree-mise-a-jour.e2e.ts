// SPDX-License-Identifier: AGPL-3.0-only
/**
 * La mise à jour proposée avant de configurer. Le serveur d’essai n’en propose jamais : ses réponses sont remplacées,
 * sauf dans le premier essai. L’installation elle-même demande un vrai paquet.
 */
import { CODE, expect, testNeuf, type Page } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { donnerCode } from "./outils/premier-demarrage.ts";

const PROPOSEE = { state: "available", installed: "0.1.0~beta.49-1", candidate: "0.1.0~beta.50-1", image: null };
const DISPONIBLE = "TWT Deploy 0.1.0~beta.50-1 est disponible";

const test = testNeuf.extend<{ accepte: Page }>({
  accepte: async ({ page }, use) => {
    await donnerCode(page);
    await use(page);
  },
});

/** Ce que répond le serveur à partir de maintenant ; rend les demandes reçues. */
async function repondre(page: Page, ...etats: object[]) {
  const demandes: unknown[] = [];
  await page.unroute("**/init/api/update");
  await page.route("**/init/api/update", (r) => {
    if (r.request().method() === "POST") {
      demandes.push(r.request().postDataJSON());
      if (etats.length > 1) etats.shift();
    }
    return r.fulfill({ json: etats[0] });
  });
  return demandes;
}

const titre = (page: Page) => page.getByRole("heading", { level: 2 });

test("sans mise à jour, l’étape s’efface", async ({ accepte }) => {
  await accepte.goto("/init/update");
  await expect(accepte).toHaveURL(/\/init\/admin$/);
});

test("s’ouvre sur téléphone, en clair et en sombre", async ({ accepte }) => {
  await repondre(accepte, PROPOSEE);
  await verifierOuverture(accepte, "/init/update", DISPONIBLE, ouvrirEntree);
});

test("la mise à jour se suit jusqu’au nouveau code", async ({ accepte, surveillance }) => {
  surveillance.tolerer(/Failed to load resource|ERR_FAILED|NetworkError|due to access control checks|status of 403/);
  const demandes = await repondre(accepte, PROPOSEE, { ...PROPOSEE, state: "installing", step: "download", progress: 42 });
  await ouvrirEntree(accepte, "/init/update", DISPONIBLE);
  await accepte.getByRole("button", { name: "Mettre à jour" }).click();
  await expect(titre(accepte)).toHaveText("Installation de TWT Deploy 0.1.0~beta.50-1");
  expect(demandes).toEqual([{ install: "0.1.0~beta.50-1" }]);
  await expect(accepte.getByText("42 %")).toBeVisible();

  await accepte.unroute("**/init/api/update");
  await accepte.route("**/init/api/update", (r) => r.abort());
  await expect(accepte.getByText("Cette page se reconnecte seule.")).toBeVisible();

  // Le serveur est revenu, et a oublié le code.
  await accepte.context().clearCookies();
  await accepte.route("**/init/api/access", (r) => r.fulfill({ json: { container: false, granted: false, updated_to: "0.1.0~beta.50-1" } }));
  await accepte.unroute("**/init/api/update");
  await expect(accepte).toHaveURL(/\/init\/code$/);
  await expect(accepte.getByText("TWT Deploy 0.1.0~beta.50-1 est installé")).toBeVisible();
  await expect(accepte.getByText("Redonnez le code pour continuer")).toBeHidden();
  await accepte.getByRole("textbox", { name: "Code de configuration" }).fill(CODE);
  await accepte.getByRole("button", { name: "Continuer" }).click();
  await expect(accepte).toHaveURL(/\/init\/admin$/);
});

test("la recherche se suit, échoue puis se relance", async ({ accepte }) => {
  await repondre(accepte, { state: "checking" });
  await ouvrirEntree(accepte, "/init/update", "Recherche d’une version plus récente");
  const demandes = await repondre(accepte, { state: "unavailable" }, PROPOSEE);
  await expect(titre(accepte)).toHaveText("Impossible de chercher une mise à jour");
  await accepte.getByRole("button", { name: "Réessayer" }).click();
  await expect(titre(accepte)).toHaveText(DISPONIBLE);
  expect(demandes).toEqual([{}]);
  await accepte.getByRole("link", { name: "Plus tard" }).click();
  await expect(accepte).toHaveURL(/\/init\/admin$/);
});

test("chaque arrêt dit quoi faire et laisse continuer", async ({ accepte }) => {
  for (const [state, texte] of [["failed", "La mise à jour n’a pas abouti"], ["busy", "Le serveur est occupé"], ["changed", "La version proposée a changé"]] as const) {
    await repondre(accepte, { ...PROPOSEE, state });
    await ouvrirEntree(accepte, "/init/update", texte);
    await expect(accepte.getByRole("link", { name: "Garder la version 0.1.0~beta.49-1" })).toHaveAttribute("href", "/init/admin");
  }
});

test("une version remplacée entre-temps n’est pas installée", async ({ accepte, surveillance }) => {
  surveillance.tolerer(/status of 409/);
  await accepte.route("**/init/api/update", (r) => (r.request().method() === "POST" ? r.continue() : r.fulfill({ json: PROPOSEE })));
  await ouvrirEntree(accepte, "/init/update", DISPONIBLE);
  // Le vrai serveur refuse : il n’a jamais trouvé cette version.
  await accepte.getByRole("button", { name: "Mettre à jour" }).click();
  await expect(titre(accepte)).toHaveText("La version proposée a changé");
});

test("avec Docker, la page donne l’image et la commande", async ({ accepte }) => {
  await repondre(accepte, { ...PROPOSEE, installed: "0.1.0-beta.49", candidate: "0.1.0-beta.50", image: "ghcr.io/twtcloud/twt-deploy:0.1.0-beta.50" });
  await verifierOuverture(accepte, "/init/update", "TWT Deploy 0.1.0-beta.50 est disponible", ouvrirEntree);
  await expect(accepte.getByText("PXE_TOOLS_IMAGE=ghcr.io/twtcloud/twt-deploy:0.1.0-beta.50")).toBeVisible();
  await expect(accepte.getByRole("button", { name: "Mettre à jour" })).toHaveCount(0);
});

test("la mise à jour se lance au clavier avec la version proposée", async ({ accepte }) => {
  const demandes = await repondre(accepte, PROPOSEE, { ...PROPOSEE, state: "installing", step: "download", progress: 42 });
  await ouvrirEntree(accepte, "/init/update", DISPONIBLE);
  await parcourirAuClavier(accepte, ["Plus tard", "Mettre à jour"]);
  await accepte.keyboard.press("Enter");
  await expect(titre(accepte)).toHaveText("Installation de TWT Deploy 0.1.0~beta.50-1");
  expect(demandes).toEqual([{ install: PROPOSEE.candidate }]);
});
