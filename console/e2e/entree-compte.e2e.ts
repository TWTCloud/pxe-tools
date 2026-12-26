// SPDX-License-Identifier: LGPL-3.0-only
/** La deuxième étape d’un serveur neuf : le compte qui aura tous les droits. */
import { CODE, expect, testNeuf, type Page, type Serveur } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";

const TITRE = "Créez votre compte";
const MOT_DE_PASSE = "essai-de-douze";

/** Le code est donné sans écran : `entree-code.e2e.ts` s’en charge déjà. */
const test = testNeuf.extend<{ compte: Page }>({
  compte: async ({ page }, use) => {
    await page.goto("/init/code");
    expect((await page.request.post("/init/api/code", { data: { code: CODE }, headers: { Origin: new URL(page.url()).origin } })).status()).toBe(200);
    await use(page);
  },
});

const champ = (page: Page, nom: string) => page.getByRole("textbox", { name: nom, exact: true }).or(page.getByLabel(nom, { exact: true }));
const creer = (page: Page) => page.getByRole("button", { name: "Créer le compte" });

async function remplir(page: Page, identifiant = "atelier", motDePasse = MOT_DE_PASSE, encore = motDePasse) {
  await champ(page, "Identifiant").fill(identifiant);
  await champ(page, "Mot de passe").fill(motDePasse);
  await champ(page, "Le même, encore une fois").fill(encore);
}

const comptes = (serveur: Serveur) => serveur.base((b) => b.prepare("SELECT username, is_admin FROM users ORDER BY id DESC LIMIT 1").get());

test("s’ouvre sur téléphone, en clair et en sombre", async ({ compte }) => {
  await verifierOuverture(compte, "/init/admin", TITRE, ouvrirEntree);
});

test("crée un compte administrateur et ouvre sa session", async ({ compte, neuf }) => {
  await ouvrirEntree(compte, "/init/admin", TITRE);
  await expect(champ(compte, "Identifiant")).toBeFocused();
  await remplir(compte);
  await champ(compte, "Le même, encore une fois").press("Enter");
  await expect(compte).toHaveURL(/\/init\/network$/);
  expect(comptes(neuf)).toMatchObject({ username: "atelier", is_admin: 1 });
  expect((await compte.request.get("/admin/session")).status()).toBeLessThan(300);
  // L’étape est close : y revenir n’en crée pas un second.
  await compte.goto("/init/admin");
  await expect(compte).not.toHaveURL(/\/init\/admin$/);
});

test("les règles sont dites à côté de chaque champ", async ({ compte }) => {
  const envois: string[] = [];
  compte.on("request", (r) => r.method() === "POST" && envois.push(r.url()));
  await ouvrirEntree(compte, "/init/admin", TITRE);
  await creer(compte).click();
  await expect(compte.getByText("Choisissez un identifiant.")).toBeVisible();
  await expect(compte.getByText("12 caractères au minimum.")).toBeVisible();
  await remplir(compte, "ate:lier", "onze-lettre", "autre-chose");
  await expect(compte.getByText("Sans deux-points.")).toBeVisible();
  await expect(compte.getByText("12 caractères au minimum.")).toBeVisible();
  await expect(compte.getByText("Les deux mots de passe sont différents.")).toBeVisible();
  await creer(compte).click();
  expect(envois).toEqual([]);
});

test("un mot de passe se montre et se masque", async ({ compte }) => {
  await ouvrirEntree(compte, "/init/admin", TITRE);
  await champ(compte, "Mot de passe").fill(MOT_DE_PASSE);
  await expect(champ(compte, "Mot de passe")).toHaveAttribute("type", "password");
  await compte.getByRole("button", { name: "Afficher : mot de passe" }).click();
  await expect(champ(compte, "Mot de passe")).toHaveAttribute("type", "text");
  await compte.getByRole("button", { name: "Masquer : mot de passe" }).click();
  await expect(champ(compte, "Mot de passe")).toHaveAttribute("type", "password");
});

test("un code expiré entre-temps ramène au code", async ({ compte, context, surveillance }) => {
  surveillance.tolerer(/status of 403/);
  await ouvrirEntree(compte, "/init/admin", TITRE);
  await remplir(compte);
  await context.clearCookies();
  await creer(compte).click();
  await expect(compte).toHaveURL(/\/init\/code$/);
});

test("une coupure n’efface pas la saisie", async ({ compte, surveillance }) => {
  surveillance.tolerer(/Failed to load resource|ERR_FAILED|NetworkError|due to access control checks/);
  await ouvrirEntree(compte, "/init/admin", TITRE);
  await remplir(compte);
  await compte.route("**/init/api/account", (r) => r.abort());
  await creer(compte).click();
  await expect(compte.getByRole("alert")).toContainText("Le serveur ne répond pas");
  await expect(champ(compte, "Mot de passe")).toHaveValue(MOT_DE_PASSE);
  await compte.unroute("**/init/api/account");
  await creer(compte).click();
  await expect(compte).toHaveURL(/\/init\/network$/);
});

test("tout se fait au clavier", async ({ compte }) => {
  await ouvrirEntree(compte, "/init/admin", TITRE);
  await expect(champ(compte, "Identifiant")).toBeFocused();
  await parcourirAuClavier(compte, [/./, "Afficher : mot de passe", /./, "Afficher : le même, encore une fois", "Créer le compte"]);
});
