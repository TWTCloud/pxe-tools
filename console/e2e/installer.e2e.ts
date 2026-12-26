// SPDX-License-Identifier: LGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";

test("le choix de l’appareil s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/installer", "Installer un système");
  await expect(page.getByRole("heading", { name: "Quel appareil ?" })).toBeVisible();
  await page.getByRole("button", { name: /^atelier-01/ }).click();
  await expect(page).toHaveURL(/#\/appareils\/1\/installer$/);
});

test("un appareil occupé explique pourquoi il ne s’installe pas", async ({ page }) => {
  await verifierOuverture(page, "/appareils/5/installer", "Installer un système");
  await expect(page.getByRole("heading", { name: "Installation impossible pour le moment" })).toBeVisible();
});

for (const [appareil, viewport] of Object.entries({ "un ordinateur": { width: 1280, height: 800 }, "un téléphone": { width: 390, height: 844 } }))
  test(`Debian s’installe au clavier depuis ${appareil}, de la première étape au suivi`, async ({ page, serveur }) => {
    const { id, nom } = await preparer(serveur);
    await page.setViewportSize(viewport);
    await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
    const etape = async (titre: string) => {
      // À chaque étape, le focus revient au titre pour le clavier et le lecteur d’écran.
      await expect(page.getByRole("heading", { name: titre })).toBeFocused();
      await sansDebordement(page);
    };
    await etape("Quel système installer ?");
    await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).press("Enter");
    await etape("Sur quel disque ?");
    await page.getByRole("button", { name: /nvme0n1/ }).press("Enter");
    await etape("Comment s’appellera-t-il ?");

    await page.getByRole("combobox", { name: "Modèle d’installation" }).press("Enter");
    await page.getByRole("option", { name: /^Debian 13 · Standard/ }).press("Enter");
    const champ = page.getByLabel("Nom de l’appareil");
    await champ.fill("nom_refusé");
    await champ.press("Enter");
    await expect(champ).toHaveAttribute("aria-invalid", "true");
    await expect(champ).toBeFocused();
    await champ.fill(nom);
    await champ.press("Enter");

    await etape("Installer Debian 13.7.0 ?");
    const lancer = page.getByRole("button", { name: "Effacer le disque et installer" });
    await expect(lancer).toBeDisabled();
    await page.getByRole("checkbox", { name: /^J’ai compris que/ }).press("Space");
    await lancer.press("Enter");
    await expect(page).toHaveURL(new RegExp(`#/appareils/${id}/suivi$`));
    await expect(page.getByRole("heading", { name: `Démarrez ${nom} pour commencer` })).toBeVisible();
    expect(serveur.base((b) => b.prepare("SELECT type, status FROM actions WHERE machine_id=?").get(id))).toMatchObject({ type: "install_only", status: "pending" });
  });

test("un long nom de modèle tient à 320 px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/1/installer", "Installer un système");
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  const liste = page.getByRole("combobox", { name: "Modèle d’installation" });
  await expect(liste).toHaveText(/prévu pour/);
  // Le reste de l’étape dépasse encore à cette largeur : voir `partitionner.e2e.ts`.
  const cadre = await liste.boundingBox();
  expect(cadre!.x + cadre!.width).toBeLessThan(320);
});

test("chaque système proposé montre ses réglages sans rien couper", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  for (const systeme of [/^Ubuntu/, /^Windows Server/]) {
    await page.goto("about:blank");
    await ouvrir(page, "/appareils/1/installer", "Installer un système");
    await page.getByRole("button", { name: systeme }).click();
    const disque = page.getByRole("button", { name: /nvme0n1/ });
    await expect(page.getByRole("heading", { name: /^(Sur quel disque|Quel modèle|Comment)/ })).toBeVisible();
    if (await disque.isVisible()) await disque.click();
    await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
    await sansDebordement(page);
  }
});
