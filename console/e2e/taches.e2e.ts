// SPDX-License-Identifier: LGPL-3.0-only
/** Les tâches du serveur, sous « Activité ». */
import { expect, test } from "./outils/essai.ts";
import { ouvrir, verifierOuverture } from "./outils/controles.ts";

test("la liste s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/activite/serveur", "Activité");
});

for (const [cas, id] of Object.entries({ "en cours": 2, "en échec": 3 }))
  test(`une tâche ${cas} s’ouvre en clair et en sombre à 320 et 390 px`, async ({ page }) => {
    await verifierOuverture(page, `/activite/serveur/${id}`, "Activité");
    await expect(page.getByRole("heading", { level: 2, name: `Tâche n° ${id}` })).toBeVisible();
  });

test("la liste mène au détail, et le détail ramène à la liste", async ({ page }) => {
  await ouvrir(page, "/activite/serveur", "Activité");
  await page.getByRole("listitem").filter({ hasText: "Contrôle d’intégrité en échec" }).getByRole("link").press("Enter");
  await expect(page).toHaveURL(/#\/activite\/serveur\/3$/);
  await expect(page.getByText("Erreur fictive du média Fedora.")).toBeVisible();
  const journal = page.getByRole("button", { name: "Journal technique" });
  await journal.press("Enter");
  await expect(journal).toHaveAttribute("aria-expanded", "false");
  await page.getByRole("link", { name: "Toutes les tâches" }).click();
  await expect(page).toHaveURL(/#\/activite\/serveur$/);
});

test("une tâche qui n’existe pas le dit", async ({ page, surveillance }) => {
  surveillance.tolerer(/status of 404.*\/admin\/api\/jobs\/99999/);
  await ouvrir(page, "/activite/serveur/99999", "Activité");
  await expect(page.getByRole("alert")).toHaveText("Cette tâche n’existe pas.");
});
