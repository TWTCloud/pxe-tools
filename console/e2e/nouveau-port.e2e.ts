// SPDX-License-Identifier: AGPL-3.0-only
/** Le nouveau port de la console, essayé puis gardé sur le vrai serveur : chaque essai ouvre un second port. */
import { createServer, type AddressInfo } from "node:net";
import { expect, surveiller, testNeuf, type Page } from "./outils/essai.ts";
import { ouvrir, ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { choisirReseau, creerCompte, IDENTIFIANT, MOT_DE_PASSE, terminer } from "./outils/premier-demarrage.ts";

const ROUTE = "/settings/console";

async function portLibre(): Promise<number> {
  const ecoute = createServer();
  await new Promise<void>((pret) => ecoute.listen(0, "127.0.0.1", pret));
  const { port } = ecoute.address() as AddressInfo;
  await new Promise((fini) => ecoute.close(fini));
  return port;
}

/** Un essai lancé depuis le port actuel, par la personne connectée. */
const test = testNeuf.extend<{ essai: { page: Page; port: number; adresse: string } }>({
  essai: async ({ page, neuf, surveillance }, use) => {
    // Le nouveau port est une autre origine que celle du serveur surveillé.
    surveillance.tolerer(/^demande vers l’extérieur : https:\/\/127\.0\.0\.1:/);
    await creerCompte(page);
    await choisirReseau(page, { role: "console" });
    await terminer(page);
    const port = await portLibre();
    const reponse = await page.request.post(ROUTE, { form: { port: String(port) }, headers: { Origin: neuf.origine }, maxRedirects: 0 });
    expect(reponse.status()).toBe(303);
    await use({ page, port, adresse: `https://127.0.0.1:${port}${ROUTE}` });
  },
});

test("s’ouvre sur téléphone, en clair et en sombre", async ({ essai: { page, port, adresse } }) => {
  await verifierOuverture(page, adresse, `Garder le port ${port} ?`, ouvrirEntree);
});

test("des réglages à la confirmation, le port gardé au clavier remplace l’ancien", async ({ page, neuf }) => {
  await creerCompte(page);
  await choisirReseau(page, { role: "console" });
  await terminer(page);
  await ouvrir(page, "/reglages/acces", "Réglages");
  const port = await portLibre();
  await page.getByRole("textbox", { name: "Port de la console" }).fill(String(port));
  await parcourirAuClavier(page, ["Essayer"]);
  await page.keyboard.press("Enter");
  const ouvrirPort = page.getByRole("link", { name: `Ouvrir le port ${port}` });
  await expect(ouvrirPort).toBeFocused();
  const [nouveau] = await Promise.all([page.waitForEvent("popup"), page.keyboard.press("Enter")]);
  const origine = `https://127.0.0.1:${port}`;
  const erreurs = surveiller(nouveau, origine);
  await expect(nouveau).toHaveURL(`${origine}${ROUTE}`);
  const titre = nouveau.getByRole("heading", { level: 2 });
  await expect(titre).toHaveText(`Garder le port ${port} ?`);
  await expect(titre).toBeFocused();
  await expect(nouveau.getByText(neuf.origine, { exact: true })).toBeVisible();
  await parcourirAuClavier(nouveau, [`Garder le port ${port}`]);
  await nouveau.keyboard.press("Enter");
  await expect(titre).toHaveText(`La console utilise maintenant le port ${port}`);
  await expect(titre).toBeFocused();
  // Une connexion restée ouverte reçoit encore un refus ; les nouvelles n’aboutissent plus.
  expect([410, "fermé"]).toContain(await page.request.get(`${neuf.origine}/healthz`).then((r) => r.status(), () => "fermé"));
  await parcourirAuClavier(nouveau, ["Ouvrir la console"]);
  await nouveau.keyboard.press("Enter");
  await expect(nouveau).toHaveURL(`${origine}/app/`);
  await expect(nouveau.getByRole("heading", { level: 1 })).toHaveText("La console est à vous");
  expect(erreurs()).toEqual([]);
});

test("un essai annulé se dit, et ramène à l’ancien port", async ({ essai: { page, port, adresse }, neuf, surveillance }) => {
  surveillance.tolerer(/Failed to load resource|ERR_|NetworkError|due to access control checks|status of 410/);
  await ouvrirEntree(page, adresse, `Garder le port ${port} ?`);
  const { trial } = (await (await page.request.get(`${adresse}/trial`)).json()) as { trial: { token: string } };
  await page.request.post(`${neuf.origine}${ROUTE}`, { form: { cancel: trial.token }, headers: { Origin: neuf.origine } });
  await expect(page.getByRole("heading", { level: 2 })).toHaveText("L’essai est terminé", { timeout: 15_000 });
  await expect(page.getByRole("link", { name: "Revenir aux réglages" })).toHaveAttribute("href", `${neuf.origine}${ROUTE}`);
});

test("sans session, la connexion se fait sur le nouveau port", async ({ essai: { page, port, adresse }, context }) => {
  await context.clearCookies();
  await ouvrirEntree(page, adresse, "Connectez-vous");
  await page.getByRole("textbox", { name: "Identifiant" }).fill(IDENTIFIANT);
  await page.getByLabel("Mot de passe", { exact: true }).fill(MOT_DE_PASSE);
  await page.getByRole("button", { name: "Se connecter", exact: true }).click();
  await expect(page.getByRole("heading", { level: 2 })).toHaveText(`Garder le port ${port} ?`);
});

test("un refus s’explique sans fermer l’essai", async ({ essai: { page, port, adresse }, surveillance }) => {
  surveillance.tolerer(/status of (409|503)/);
  await ouvrirEntree(page, adresse, `Garder le port ${port} ?`);
  for (const [error, titre] of [["proxmox", "Attendez la fin des installations"], ["not_saved", "Le port n’a pas pu être enregistré"]] as const) {
    await page.route("**/settings/console/trial", (r) => (r.request().method() === "POST" ? r.fulfill({ status: error === "proxmox" ? 409 : 503, json: { error, message: "" } }) : r.continue()));
    await page.getByRole("button", { name: `Garder le port ${port}` }).click();
    await expect(page.getByRole("alert")).toContainText(titre);
  }
  await page.unroute("**/settings/console/trial");
  await page.route("**/settings/console/trial", async (r) => {
    const reponse = await r.fetch();
    const etat = (await reponse.json()) as { trial: object };
    await r.fulfill({ response: reponse, json: { ...etat, trial: { ...etat.trial, mine: false, token: null } } });
  });
  await expect(page.getByRole("heading", { level: 2 })).toHaveText("Cet essai n’est pas le vôtre", { timeout: 15_000 });
});

test("tout se fait au clavier", async ({ essai: { page, port, adresse } }) => {
  await ouvrirEntree(page, adresse, `Garder le port ${port} ?`);
  await parcourirAuClavier(page, [`Garder le port ${port}`]);
});
