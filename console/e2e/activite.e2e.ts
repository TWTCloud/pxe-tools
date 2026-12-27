// SPDX-License-Identifier: LGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/activite", "Activité");
});

test("une opération se déplie au clavier et mène à son suivi", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/activite", "Activité");
  const ligne = page.getByRole("button", { name: /^Installation, atelier-08/ });
  await ligne.press("Enter");
  await expect(ligne).toHaveAttribute("aria-expanded", "true");
  await sansDebordement(page);
  await page.getByRole("link", { name: "Ouvrir le suivi" }).click();
  await expect(page).toHaveURL(/#\/appareils\/8\/suivi\?action=8$/);
});

test("la recherche et les filtres réduisent la liste", async ({ page }) => {
  await ouvrir(page, "/activite", "Activité");
  await page.getByPlaceholder("Appareil, auteur ou message").fill("atelier-09");
  await expect(page.getByRole("button", { name: /atelier-09/ })).toBeVisible();
  await expect(page.getByRole("button", { name: /atelier-08/ })).toHaveCount(0);
  const type = page.getByRole("combobox", { name: "Type d’opération" });
  await ouvreEtFermeAuClavier(page, type, page.getByRole("listbox"));
  await type.click();
  await page.getByRole("option", { name: "Inventaires" }).click();
  await expect(page.getByText("Aucune opération ne correspond.")).toBeVisible();
});

test("l’activité d’un seul appareil se quitte", async ({ page }) => {
  await ouvrir(page, "/activite?appareil=6", "Activité");
  await expect(page.getByRole("button", { name: /atelier-08/ })).toHaveCount(0);
  await page.getByRole("button", { name: "Voir tous les appareils" }).click();
  await expect(page.getByRole("button", { name: /atelier-08/ })).toBeVisible();
});
