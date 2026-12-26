// SPDX-License-Identifier: LGPL-3.0-only
/** La fenêtre qui reçoit un fichier Windows ou Red Hat, depuis le catalogue. */
import { expect, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement } from "./outils/controles.ts";

for (const nom of ["Windows", "Red Hat Enterprise Linux"])
  test(`la fenêtre « Ajouter ${nom} » tient sur un téléphone, se ferme avec Échap et rend le focus`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 720 });
    await ouvrir(page, "/systemes/catalogue", "Catalogue");
    const bouton = page.getByRole("button", { name: `Ajouter ${nom}` });
    const fenetre = page.getByRole("dialog", { name: `Ajouter ${nom}` });
    await ouvreEtFermeAuClavier(page, bouton, fenetre);
    await bouton.click();
    for (const origine of ["Derrière un lien autorisé sur ce serveur", "Déjà dans le dossier d’import du serveur"]) {
      await fenetre.getByRole("radio", { name: origine }).click();
      for (const colorScheme of ["light", "dark"] as const) {
        await page.emulateMedia({ colorScheme });
        await sansDebordement(page);
      }
    }
  });

test("une empreinte mal formée bloque l’envoi et s’explique", async ({ page }) => {
  await ouvrir(page, "/systemes/catalogue", "Catalogue");
  await page.getByRole("button", { name: "Ajouter Windows" }).click();
  const fenetre = page.getByRole("dialog", { name: "Ajouter Windows" });
  await fenetre.locator("input[type=file]").setInputFiles({ name: "windows-essai.iso", mimeType: "application/octet-stream", buffer: Buffer.from("pas une ISO") });
  await expect(fenetre.getByText("windows-essai.iso")).toBeVisible();
  const empreinte = fenetre.getByLabel(/^Empreinte SHA-256/);
  await empreinte.fill("abc");
  await expect(fenetre.getByText("64 caractères, de 0 à 9 et de a à f.")).toBeVisible();
  await expect(empreinte).toHaveAttribute("aria-invalid", "true");
  await expect(fenetre.getByRole("button", { name: "Envoyer" })).toBeDisabled();
  await empreinte.fill("0".repeat(64));
  await expect(fenetre.getByRole("button", { name: "Envoyer" })).toBeEnabled();
});

for (const { nom, origine } of [
  { nom: "Windows", origine: "Évaluation de Windows Server, chez Microsoft" },
  { nom: "Red Hat Enterprise Linux", origine: "Chez Red Hat, avec mon jeton" },
])
  test(`« ${origine} » : le choix tient à 320 px, et rien ne part incomplet`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 720 });
    await ouvrir(page, "/systemes/catalogue", "Catalogue");
    await page.getByRole("button", { name: `Ajouter ${nom}` }).click();
    const fenetre = page.getByRole("dialog", { name: `Ajouter ${nom}` });
    await fenetre.getByRole("radio", { name: origine }).click();
    await expect(fenetre.getByRole("checkbox").first()).toBeVisible();
    await sansDebordement(page);
    await expect(fenetre.getByRole("button", { name: "Télécharger et préparer" })).toBeDisabled();
  });
