// SPDX-License-Identifier: LGPL-3.0-only
/**
 * Copier une valeur affichée, en HTTPS puis en HTTP sous un nom qui n’est pas local : là, le navigateur retire
 * `navigator.clipboard`. `localhost` ne prouverait rien, c’est un contexte sécurisé.
 */
import { expect, surveiller, test, type Page } from "./outils/essai.ts";
import { ouvrir } from "./outils/controles.ts";
import { NOM_NON_LOCAL, ouvrirRelais } from "./outils/relais.ts";

const MAC = "02:00:00:00:00:06";

/** Colle comme une personne le ferait : lire le presse-papiers par script demande un droit que Firefox et WebKit n’ont pas. */
async function colle(page: Page): Promise<string> {
  await page.keyboard.press("Control+k");
  const champ = page.getByRole("combobox", { name: "Recherche rapide" });
  await expect(champ).toBeFocused();
  await page.keyboard.press("ControlOrMeta+v");
  const valeur = await champ.inputValue();
  await page.keyboard.press("Escape");
  await expect(champ).toBeHidden();
  return valeur;
}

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

  for (const geste of ["clic", "clavier"] as const)
    avecRelais(`une adresse se copie au ${geste}`, async ({ enHttp: page }) => {
      avecRelais.fail(true, "Défaut de main : pas de repli sans navigator.clipboard. Corrigé par la PR 449, qui retirera cette ligne.");
      await copier(page, geste);
    });
});
