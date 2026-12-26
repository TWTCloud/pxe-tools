// SPDX-License-Identifier: LGPL-3.0-only
import { randomBytes } from "node:crypto";
import { expect, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";

const TITRE = "Modèles d’installation";

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/systemes/modeles", TITRE);
  await expect(page.getByRole("heading", { level: 2, name: "Debian 13 · Standard", exact: true })).toBeVisible();
});

test("le menu et ses fenêtres se ferment avec Échap et rendent le focus", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes/modeles", TITRE);
  const menu = page.getByRole("button", { name: "Actions pour Debian 13 · Standard", exact: true });
  await ouvreEtFermeAuClavier(page, menu, page.getByRole("menu"));
  for (const entree of ["Dupliquer…", "Supprimer…"]) {
    await menu.click();
    await page.getByRole("menuitem", { name: entree }).click();
    await expect(page.getByRole("alertdialog")).toBeVisible();
    await sansDebordement(page);
    await page.keyboard.press("Escape");
    await expect(page.getByRole("alertdialog")).toBeHidden();
    await expect(menu).toBeFocused();
  }
});

test("un modèle se duplique sous un nom libre, puis la copie se supprime", async ({ page, serveur, surveillance }) => {
  const copie = `Copie ${randomBytes(3).toString("hex")}`;
  const compter = () => serveur.base((b) => b.prepare("SELECT count(*) AS n FROM presets WHERE name=?").get(copie));
  surveillance.tolerer(/status of 409.*\/admin\/api\/presets\//);
  await ouvrir(page, "/systemes/modeles", TITRE);
  await page.getByRole("button", { name: "Actions pour Ubuntu 24.04 · Atelier", exact: true }).click();
  await page.getByRole("menuitem", { name: "Dupliquer…" }).click();
  const fenetre = page.getByRole("alertdialog", { name: "Dupliquer « Ubuntu 24.04 · Atelier »" });
  const nom = fenetre.getByLabel("Nom de la copie");
  await expect(nom).toHaveValue("Ubuntu 24.04 · Atelier (copie)");
  await nom.fill("");
  await expect(fenetre.getByRole("button", { name: "Dupliquer" })).toBeDisabled();
  await nom.fill("Debian 13 · Standard");
  await fenetre.getByRole("button", { name: "Dupliquer" }).click();
  await expect(fenetre.getByRole("alert")).toContainText("déjà utilisé");
  await nom.fill(copie);
  await fenetre.getByRole("button", { name: "Dupliquer" }).click();
  await expect(fenetre).toBeHidden();
  await expect(page.getByRole("heading", { level: 2, name: copie })).toBeVisible();
  expect(compter()).toMatchObject({ n: 1 });

  await page.getByRole("button", { name: `Actions pour ${copie}` }).click();
  await page.getByRole("menuitem", { name: "Supprimer…" }).click();
  await page.getByRole("alertdialog", { name: `Supprimer le modèle « ${copie} » ?` }).getByRole("button", { name: "Supprimer" }).click();
  await expect(page.getByRole("heading", { level: 2, name: copie })).toHaveCount(0);
  expect(compter()).toMatchObject({ n: 0 });
});
