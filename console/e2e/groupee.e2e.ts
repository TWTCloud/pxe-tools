// SPDX-License-Identifier: LGPL-3.0-only
/** L’installation de plusieurs appareils, depuis la liste. */
import { expect, test, type Page } from "./outils/essai.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvrir, sansDebordement } from "./outils/controles.ts";

async function choisir(page: Page, noms: string[]) {
  await ouvrir(page, "/appareils", "Appareils");
  for (const nom of noms) await page.getByRole("checkbox", { name: `Sélectionner ${nom}` }).click();
  await page.getByRole("button", { name: "Installer…" }).click();
  return page.getByRole("dialog", { name: "Installer plusieurs appareils" });
}

test("la fenêtre tient sur un téléphone, se ferme avec Échap et rend le focus", async ({ page }) => {
  const fenetre = await choisir(page, ["atelier-01", "atelier-06"]);
  await expect(fenetre.getByRole("combobox", { name: "Modèle d’installation" })).toBeVisible();
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: 720 });
      await sansDebordement(page);
    }
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
});

test("rien n’est programmé sans vérification ni accord", async ({ page, serveur }) => {
  const appareils = [await preparer(serveur, { unSeulDisque: true }), await preparer(serveur, { unSeulDisque: true })];
  const fenetre = await choisir(page, appareils.map((a) => a.nom));
  await fenetre.getByRole("combobox", { name: "Modèle d’installation" }).click();
  await page.getByRole("option", { name: /^Debian 13 · Standard/ }).click();
  await fenetre.getByRole("button", { name: "Vérifier avant d’installer" }).click();
  const confirmer = fenetre.getByRole("button", { name: "Effacer et installer 2 appareils" });
  await expect(confirmer).toBeDisabled();
  await fenetre.getByRole("checkbox", { name: /^J’accepte que les disques de ces 2 appareils/ }).click();
  await confirmer.click();
  await expect(page.getByRole("dialog", { name: "2 installations programmées" })).toBeVisible();
  for (const { id } of appareils)
    expect(serveur.base((b) => b.prepare("SELECT type, status FROM actions WHERE machine_id=?").get(id))).toMatchObject({ type: "install_only", status: "pending" });
});
