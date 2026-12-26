// SPDX-License-Identifier: LGPL-3.0-only
/** Le dossier d’import des ISO, choisi depuis « Systèmes ». */
import { expect, test, type Page } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement } from "./outils/controles.ts";
import { jouer } from "./outils/reponses.ts";

const DOSSIERS = "/admin/api/storage/folders";
const bouton = (page: Page) => page.getByRole("button", { name: "Choisir le dossier" });

test("la fenêtre tient à 320 px, se ferme avec Échap et rend le focus", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes", "Systèmes");
  const fenetre = page.getByRole("dialog", { name: "Stockage des ISO" });
  await ouvreEtFermeAuClavier(page, bouton(page), fenetre);
  await bouton(page).click();
  await expect(fenetre.getByLabel("Dossier d’import des ISO")).toBeVisible();
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await sansDebordement(page);
  }
});

test("un dossier refusé s’explique, et la fenêtre reste ouverte", async ({ page, surveillance }) => {
  surveillance.tolerer(/status of 4\d\d.*\/admin\/api\/storage/);
  await ouvrir(page, "/systemes", "Systèmes");
  await bouton(page).click();
  const fenetre = page.getByRole("dialog", { name: "Stockage des ISO" });
  await fenetre.getByLabel("Dossier d’import des ISO").fill("/dossier-qui-n-existe-pas");
  await fenetre.getByRole("button", { name: "Enregistrer le répertoire" }).click();
  await expect(fenetre.getByRole("alert")).toBeVisible();
  await expect(fenetre).toBeVisible();
});

test("les dossiers du serveur se parcourent et celui qu’on choisit remplit le champ", async ({ page }) => {
  // Le serveur d’essai n’a aucun espace de stockage : les dossiers sont joués.
  const racine = { path: null, parent: null, selectable: false, can_create: false, selection_reason: null, truncated: false, directories: [{ name: "Disque de données", path: "/srv/donnees", note: "2 To libres", unavailable: null }] };
  await jouer(page, "GET", DOSSIERS, { ...racine });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes", "Systèmes");
  await bouton(page).click();
  await page.getByRole("button", { name: "Parcourir" }).click();
  const fenetre = page.getByRole("dialog", { name: "Choisir un dossier" });
  await expect(fenetre.getByRole("button", { name: "Choisir ce dossier" })).toBeDisabled();
  await sansDebordement(page);
  await jouer(page, "GET", DOSSIERS, { ...racine, path: "/srv/donnees", selectable: true, can_create: true, directories: [] });
  await fenetre.getByRole("button", { name: /^Disque de données/ }).click();
  await expect(fenetre.getByText("/srv/donnees", { exact: true })).toBeVisible();
  await fenetre.getByRole("button", { name: "Nouveau dossier" }).click();
  await expect(fenetre.getByLabel("Nom du dossier")).toBeFocused();
  await sansDebordement(page);
  await fenetre.getByRole("button", { name: "Choisir ce dossier" }).click();
  await expect(page.getByLabel("Dossier d’import des ISO")).toHaveValue("/srv/donnees");
});
