// SPDX-License-Identifier: LGPL-3.0-only
/**
 * Copier une valeur affichée, en HTTPS puis en HTTP sous un nom qui n’est pas local : là, le navigateur retire
 * `navigator.clipboard`. `localhost` ne prouverait rien, c’est un contexte sécurisé.
 */
import { expect, surveiller, test, type Page } from "./outils/essai.ts";
import { ouvrir } from "./outils/controles.ts";
import { colle } from "./outils/presse-papiers.ts";
import { NOM_NON_LOCAL, ouvrirRelais } from "./outils/relais.ts";

const MAC = "02:00:00:00:00:06";

async function copier(page: Page, geste: "clic" | "clavier") {
  await ouvrir(page, "/appareils/6", "atelier-06");
  const valeur = page.getByRole("button", { name: `Copier ${MAC}` });
  if (geste === "clic") await valeur.click();
  else await valeur.press("Enter");
  // Une fois copiée, la valeur porte « Copié » comme nom, puis reprend le sien.
  const copie = page.getByRole("button", { name: "Copié", exact: true });
  await expect(copie).toBeVisible();
  await expect(copie).toBeFocused();
  expect(await colle(page)).toBe(MAC);
  await expect(valeur).toBeVisible();
}

/** Le mot d’une confirmation se copie, le champ reprend la main, et un collage suffit à débloquer l’action. */
async function copierLeMot(page: Page, geste: "clic" | "clavier") {
  await ouvrir(page, "/appareils/6/reglages", "atelier-06");
  await page.getByRole("button", { name: "Supprimer…" }).click();
  const fenetre = page.getByRole("alertdialog", { name: /^Supprimer atelier-06/ });
  const champ = fenetre.getByRole("textbox");
  const confirmer = fenetre.getByRole("button", { name: "Supprimer", exact: true });
  const mot = fenetre.getByTitle("Copier");
  await expect(mot).toHaveText("SUPPRIMER");
  await expect(champ).toHaveValue("");
  await expect(confirmer).toBeDisabled();
  if (geste === "clic") await mot.click();
  else await mot.press("Enter");
  await expect(fenetre.getByRole("status").filter({ hasText: "Copié" })).toBeVisible();
  await expect(champ).toBeFocused();
  await page.keyboard.press("ControlOrMeta+v");
  await expect(champ).toHaveValue("SUPPRIMER");
  await expect(confirmer).toBeEnabled();
  // Rien n’est supprimé : la fenêtre se referme sans confirmer.
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
}

for (const geste of ["clic", "clavier"] as const)
  test(`en HTTPS, le mot d’une confirmation se copie au ${geste}`, async ({ page, browserName }) => {
    if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
    await copierLeMot(page, geste);
  });

test("un double-clic sélectionne le mot d’une confirmation, sans le copier", async ({ page }) => {
  await ouvrir(page, "/appareils/6/reglages", "atelier-06");
  await page.getByRole("button", { name: "Supprimer…" }).click();
  const fenetre = page.getByRole("alertdialog");
  await fenetre.getByTitle("Copier").locator("[data-valeur]").dblclick();
  expect(await page.evaluate(() => getSelection()?.toString().trim())).toBe("SUPPRIMER");
  // Plus long que l’attente d’un second appui : la copie aurait été annoncée.
  await page.evaluate(() => new Promise((rendre) => setTimeout(rendre, 600)));
  await expect(fenetre.getByRole("status").filter({ hasText: "Copié" })).toHaveCount(0);
});

test("après un glissé, qui sélectionne le mot d’une confirmation sans le copier, un clic le copie encore", async ({ page, browserName }) => {
  if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
  await ouvrir(page, "/appareils/6/reglages", "atelier-06");
  await page.getByRole("button", { name: "Supprimer…" }).click();
  const fenetre = page.getByRole("alertdialog", { name: /^Supprimer atelier-06/ });
  const mot = fenetre.getByTitle("Copier");
  const copie = fenetre.getByRole("status").filter({ hasText: "Copié" });
  await expect(mot).toBeVisible();
  // La fenêtre s’ouvre en grandissant : le mot ne se vise qu’une fois en place.
  await mot.click({ trial: true });
  const cadre = (await mot.locator("[data-valeur]").boundingBox())!;
  const y = cadre.y + cadre.height / 2;
  await page.mouse.move(cadre.x + 5, y);
  await page.mouse.down();
  await page.mouse.move(cadre.x + 40, y, { steps: 6 });
  await page.mouse.up();
  // Plus long que l’attente d’un second appui : la copie aurait été annoncée.
  await page.evaluate(() => new Promise((rendre) => setTimeout(rendre, 600)));
  await expect(copie).toHaveCount(0);
  // Selon le navigateur, le glissé prend tout le mot ou une partie.
  expect("SUPPRIMER").toContain(await page.evaluate(() => getSelection()!.toString().trim() || "rien n’est sélectionné"));

  await page.mouse.click(cadre.x + 20, y);
  await expect(copie).toBeVisible();
  await expect(fenetre.getByRole("textbox")).toBeFocused();
  await page.keyboard.press("ControlOrMeta+v");
  await expect(fenetre.getByRole("textbox")).toHaveValue("SUPPRIMER");
});

for (const geste of ["clic", "clavier"] as const)
  test(`en HTTPS, une adresse se copie au ${geste}`, async ({ page, browserName }) => {
    // Chrome accorde l’écriture à l’onglet actif ; le Chromium sans fenêtre de la CI la refuse si on ne la lui donne pas.
    if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
    await copier(page, geste);
    expect(await page.evaluate(() => window.isSecureContext)).toBe(true);
  });

test.describe("en HTTP, sous un nom non local", () => {
  const avecRelais = test.extend<{ enHttp: Page }>({
    enHttp: async ({ browser, serveur }, use) => {
      const relais = await ouvrirRelais(serveur.origine, serveur.cookie);
      const origine = `http://${NOM_NON_LOCAL}`;
      const contexte = await browser.newContext({ baseURL: origine, proxy: { server: relais.adresse }, storageState: { cookies: [], origins: [] } });
      const page = await contexte.newPage();
      const erreurs = surveiller(page, origine);
      await use(page);
      // Relevées avant la fermeture : la capture que Playwright prend alors ajoute sa propre erreur sous WebKit.
      const relevees = erreurs();
      await contexte.close();
      relais.fermer();
      expect(relevees, "erreurs relevées dans le navigateur").toEqual([]);
    },
  });

  avecRelais("la console s’ouvre, lit et écrit hors contexte sécurisé", async ({ enHttp: page }) => {
    await ouvrir(page, "/appareils/6", "atelier-06");
    expect(await page.evaluate(() => [window.isSecureContext, location.protocol, location.hostname, typeof navigator.clipboard])).toEqual([false, "http:", NOM_NON_LOCAL, "undefined"]);
    await page.getByRole("button", { name: /^Notifications/ }).click();
    await expect(page.getByRole("dialog", { name: "Notifications" })).toBeVisible();
  });

  for (const geste of ["clic", "clavier"] as const) {
    avecRelais(`une adresse se copie au ${geste}`, async ({ enHttp: page }) => {
      await copier(page, geste);
    });
    avecRelais(`le mot d’une confirmation se copie au ${geste}`, async ({ enHttp: page }) => {
      await copierLeMot(page, geste);
    });
  }
});
