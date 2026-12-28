// SPDX-License-Identifier: LGPL-3.0-only
/** Le premier écran d’un serveur neuf : le code de configuration. */
import { CODE, expect, testNeuf as test, type Page } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";

const TITRE = "Entrez le code de configuration";
const FAUX = "0000-0000";

const champ = (page: Page) => page.getByRole("textbox", { name: "Code de configuration" });
const continuer = (page: Page) => page.getByRole("button", { name: "Continuer" });

/** Le compte n’a pas à être l’écran porté pour que le code soit accepté : seule l’adresse compte ici. */
const auCompte = (page: Page) => expect(page).toHaveURL(/\/init\/admin$/);

test("s’ouvre sur téléphone, en clair et en sombre", async ({ page }) => {
  await verifierOuverture(page, "/init/code", TITRE, ouvrirEntree);
});

test("un serveur neuf mène au code, et le code au compte", async ({ page }) => {
  await ouvrirEntree(page, "/", TITRE);
  await expect(page.getByText("Étape 1 sur 5")).toBeHidden();
  await expect(page.getByRole("listitem").filter({ hasText: "Accès au serveur" })).toHaveAttribute("aria-current", "step");
  await expect(page.getByText("sudo pxe-tools setup")).toBeVisible();
  await expect(champ(page)).toBeFocused();
  await page.keyboard.type(CODE);
  await expect(champ(page)).toHaveValue("3182-6574");
  await page.keyboard.press("Enter");
  await auCompte(page);
});

test("le lien d’installation remplit le code sans le laisser dans l’adresse", async ({ page }) => {
  await ouvrirEntree(page, `/init/welcome#code=${CODE}`, "Votre code est déjà rempli");
  await expect(champ(page)).toHaveValue("3182-6574");
  expect(page.url()).toMatch(/\/init\/welcome$/);
  await continuer(page).click();
  await auCompte(page);
});

test("un code refusé garde la saisie et dit où relire le bon", async ({ page, surveillance }) => {
  surveillance.tolerer(/status of 403/);
  await ouvrirEntree(page, `/init/code#code=${FAUX}`, "Votre code est déjà rempli");
  await continuer(page).click();
  await expect(page.getByText("Ce n’est pas le code actuel.")).toBeVisible();
  await expect(champ(page)).toHaveValue(FAUX);
  await expect(champ(page)).toHaveAttribute("aria-invalid", "true");
  await expect(page.getByText("sudo pxe-tools setup")).toBeVisible();
  await champ(page).fill(CODE);
  await expect(page.getByText("Ce n’est pas le code actuel.")).toBeHidden();
  await continuer(page).click();
  await auCompte(page);
});

test("un envoi vide ne part pas", async ({ page }) => {
  const envois: string[] = [];
  page.on("request", (r) => r.method() === "POST" && envois.push(r.url()));
  await ouvrirEntree(page, "/init/code", TITRE);
  await continuer(page).click();
  await expect(page.getByText("Saisissez le code affiché par le serveur.")).toBeVisible();
  expect(envois).toEqual([]);
});

test("cinq refus imposent une pause, avec son décompte", async ({ page, neuf, surveillance }) => {
  surveillance.tolerer(/status of 429/);
  for (let i = 0; i < 5; i += 1) expect((await neuf.api.post("/init/api/code", { data: { code: FAUX } })).status()).toBe(403);
  await page.clock.install();
  await ouvrirEntree(page, "/init/code", TITRE);
  await champ(page).fill(CODE);
  await continuer(page).click();
  await expect(page.getByRole("button", { name: /^Réessayer dans \d+ s$/ })).toBeDisabled();
  await expect(champ(page)).toBeDisabled();
  // Une seconde à la fois : chaque minuterie pose la suivante.
  for (let i = 0; i < 31; i += 1) await page.clock.runFor(1000);
  await expect(continuer(page)).toBeEnabled();
  await expect(champ(page)).toHaveValue("3182-6574");
});

test("revenir avec un code expiré le redemande en le disant", async ({ page, context }) => {
  await ouvrirEntree(page, "/init/code", TITRE);
  await expect(page.getByText("Redonnez le code pour continuer")).toBeHidden();
  await champ(page).fill(CODE);
  await continuer(page).click();
  await auCompte(page);
  await context.clearCookies();
  await ouvrirEntree(page, "/init/admin", TITRE);
  await expect(page).toHaveURL(/\/init\/code$/);
  await expect(page.getByText("Redonnez le code pour continuer")).toBeVisible();
});

test("un serveur occupé ou muet se dit, sans perdre la saisie", async ({ page, surveillance }) => {
  surveillance.tolerer(/status of 409|Failed to load resource|ERR_FAILED|NetworkError|due to access control checks/);
  await ouvrirEntree(page, "/init/code", TITRE);
  await champ(page).fill(CODE);
  // Deux configurations au même instant : le serveur le refuse, mais l’essai ne peut pas en choisir le moment.
  await page.route("**/init/api/code", (r) => r.fulfill({ status: 409, json: { error: "busy", message: "Occupé." } }));
  await continuer(page).click();
  await expect(page.getByRole("heading", { level: 2 })).toHaveText("Le serveur est occupé");
  await page.getByRole("button", { name: "Réessayer" }).click();
  await expect(champ(page)).toHaveValue("3182-6574");

  await page.unroute("**/init/api/code");
  await page.route("**/init/api/code", (r) => r.abort());
  await continuer(page).click();
  await expect(page.getByRole("alert")).toContainText("Le serveur ne répond pas");
  await expect(champ(page)).toHaveValue("3182-6574");
  await page.unroute("**/init/api/code");
  await continuer(page).click();
  await auCompte(page);
});

test("tout se fait au clavier", async ({ page }) => {
  await ouvrirEntree(page, "/init/code", TITRE);
  await expect(champ(page)).toBeFocused();
  await parcourirAuClavier(page, ["Copier la commande", "Continuer"]);
});
