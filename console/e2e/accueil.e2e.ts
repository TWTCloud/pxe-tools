// SPDX-License-Identifier: LGPL-3.0-only
import { expect, surveiller, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, parcourirAuClavier, verifierOuverture, sansDebordement } from "./outils/controles.ts";
import { modifierReponse } from "./outils/reponses.ts";
import { demarrer } from "./outils/serveur.ts";

const TITRE = /^Quel appareil voulez-vous installer/;

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/", TITRE);
});

test("montre les appareils prêts, ce qui est à suivre et les systèmes", async ({ page }) => {
  await ouvrir(page, "/", TITRE);
  for (const colonne of ["Prêts à installer", "À suivre", "Systèmes disponibles", "Activité récente"])
    await expect(page.getByRole("heading", { name: colonne })).toBeVisible();
  await page.getByRole("link", { name: "Installer atelier-01" }).click();
  await expect(page).toHaveURL(/#\/appareils\/1\/installer$/);
});

test("la recherche s’ouvre et se ferme au clavier, et rend le focus", async ({ page }) => {
  await ouvrir(page, "/", TITRE);
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: /^Rechercher un appareil/ }), page.getByRole("dialog"));
});

test("chaque arrêt du clavier dans la page se voit", async ({ page }) => {
  await ouvrir(page, "/", TITRE);
  await page.locator("#contenu").focus();
  await parcourirAuClavier(page, [/^Démarrage par le réseau/, /^Rechercher un appareil/]);
});

test("un serveur neuf explique comment démarrer un premier appareil", async ({ browser }) => {
  const serveur = await demarrer({ vide: true });
  const contexte = await browser.newContext({ baseURL: serveur.origine, storageState: serveur.session });
  try {
    const page = await contexte.newPage();
    const erreurs = surveiller(page, serveur.origine);
    await verifierOuverture(page, "/", "Démarrez votre premier appareil par le réseau");
    await page.getByRole("button", { name: "L’appareil n’apparaît pas ?" }).press("Enter");
    await expect(page.getByText("Il démarre sur son disque.")).toBeVisible();
    await verifierOuverture(page, "/appareils", "Appareils");
    await expect(page.getByText("Aucun appareil pour le moment")).toBeVisible();
    expect(erreurs()).toEqual([]);
  } finally {
    await contexte.close();
    await serveur.fermer();
  }
});

test("les réseaux écoutés s’affichent sans rien couper à 320 px", async ({ page }) => {
  // Le serveur d’essai n’écoute que sur la boucle locale : ses réseaux sont joués.
  await modifierReponse<{ network: { networks: object[] } }>(page, "/admin/api/home", (r) => ({
    ...r, network: { ...r.network, networks: [
      { interface: "enp3s0f0np0", address: "192.0.2.10", subnet: "192.0.2.0/24", status: "Actif", tone: "success" },
      { interface: "vlan-atelier", address: "198.51.100.200", subnet: "198.51.100.128/25", status: "Interface débranchée", tone: "failed" },
    ] },
  }));
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/", /^Quel appareil/);
  await expect(page.getByRole("heading", { name: "Réseaux écoutés" })).toBeVisible();
  await expect(page.getByText("Interface débranchée", { exact: true })).toBeVisible();
  await sansDebordement(page);
});
