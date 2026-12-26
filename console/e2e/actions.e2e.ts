// SPDX-License-Identifier: LGPL-3.0-only
/** Les fenêtres qui agissent sur un appareil : une confirmation, un effet annoncé, un retour. */
import { expect, test, type Page } from "./outils/essai.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvrir, sansDebordement } from "./outils/controles.ts";
import { nomDEssai, trouverModele } from "./outils/modeles.ts";

async function demander(page: Page, entree: string) {
  await page.getByRole("button", { name: "Actions" }).click();
  await page.getByRole("menuitem", { name: entree }).click();
  const fenetre = page.getByRole("alertdialog");
  await expect(fenetre).toBeVisible();
  return fenetre;
}

test("chaque action demande confirmation, tient sur un téléphone, se ferme avec Échap et rend le focus", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/1", "atelier-01");
  for (const entree of ["Redémarrer…", "Arrêter…", "Refaire l’inventaire…", "Démarrer en mode récupération…", "Tester les disques…", "Effacer des disques…"])
    await test.step(entree, async () => {
      const fenetre = await demander(page, entree);
      await sansDebordement(page);
      await page.keyboard.press("Escape");
      await expect(fenetre).toBeHidden();
      await expect(page.getByRole("button", { name: "Actions" })).toBeFocused();
    });
});

test("effacer demande un disque et le mot exact", async ({ page, serveur }) => {
  const { id, nom } = await preparer(serveur);
  await ouvrir(page, `/appareils/${id}`, nom);
  const fenetre = await demander(page, "Effacer des disques…");
  const champ = fenetre.getByLabel("Saisissez EFFACER pour confirmer");
  await champ.fill("EFFACER");
  await expect(fenetre.getByRole("button", { name: "Effacer", exact: true })).toBeDisabled();
  await fenetre.getByRole("checkbox").first().click();
  const confirmer = fenetre.getByRole("button", { name: "Effacer 1 disque" });
  await expect(confirmer).toBeEnabled();
  await champ.fill("effacer");
  await expect(confirmer).toBeDisabled();
  await champ.fill("EFFACER");
  await confirmer.click();
  await expect(fenetre).toBeHidden();
  await expect(page.getByText("Effacement demandé")).toBeVisible();
  expect(serveur.base((b) => b.prepare("SELECT type, status FROM actions WHERE machine_id=?").get(id))).toMatchObject({ type: "wipe_only", status: "pending" });
});

test("« tester en écrivant » change le mot à saisir et vide le champ", async ({ page }) => {
  await ouvrir(page, "/appareils/1", "atelier-01");
  const fenetre = await demander(page, "Effacer des disques…");
  await fenetre.getByLabel("Saisissez EFFACER pour confirmer").fill("EFFACER");
  await fenetre.getByRole("radio", { name: /^Tester en écrivant/ }).click();
  await expect(fenetre.getByLabel("Saisissez DETRUIRE pour confirmer")).toHaveValue("");
});

test("un test de disques se demande", async ({ page, serveur }) => {
  const { id, nom } = await preparer(serveur);
  await ouvrir(page, `/appareils/${id}`, nom);
  const fenetre = await demander(page, "Tester les disques…");
  await fenetre.getByRole("button", { name: "Lancer le test" }).click();
  await expect(fenetre).toBeHidden();
  await expect(page.getByText("Test demandé")).toBeVisible();
  expect(serveur.base((b) => b.prepare("SELECT type FROM actions WHERE machine_id=?").get(id))).toMatchObject({ type: "disktest" });
});

test("plusieurs disques se testent en même temps quand on le demande", async ({ page, serveur }) => {
  const { id, nom } = await preparer(serveur);
  await ouvrir(page, `/appareils/${id}`, nom);
  const fenetre = await demander(page, "Effacer des disques…");
  await fenetre.getByRole("radio", { name: /^Tester en écrivant/ }).click();
  const ensemble = fenetre.getByRole("switch", { name: "Tester tous les disques en même temps" });
  await fenetre.getByRole("checkbox").nth(0).click();
  await expect(ensemble).toHaveCount(0);
  await fenetre.getByRole("checkbox").nth(1).click();
  await ensemble.click();
  await fenetre.getByRole("textbox", { name: /^Saisissez DETRUIRE/ }).fill("DETRUIRE");
  const [demande] = await Promise.all([page.waitForRequest((r) => r.method() === "POST" && r.url().includes(`/devices/${id}/`)), fenetre.getByRole("button", { name: /2 disques/ }).click()]);
  expect(demande.postDataJSON()).toMatchObject({ parallel: true });
  await expect(fenetre).toBeHidden();
});

test("une installation passée devient un modèle", async ({ page, serveur }) => {
  const nom = nomDEssai("Repris");
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/6", "atelier-06");
  const fenetre = await demander(page, "Enregistrer comme modèle…");
  await expect(fenetre.getByText("LVM guidé, sur un disque choisi à chaque installation")).toBeVisible();
  await sansDebordement(page);
  const enregistrer = fenetre.getByRole("button", { name: "Enregistrer le modèle" });
  await expect(enregistrer).toBeDisabled();
  await fenetre.getByLabel("Nom du modèle").fill(nom);
  await enregistrer.click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(nom);
  expect(trouverModele(serveur, nom)).toMatchObject({ distro: "debian" });
});
