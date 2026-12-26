// SPDX-License-Identifier: LGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/systemes/catalogue", "Catalogue");
});

test("les autres versions se déplient au clavier, et chaque processeur a les siennes", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes/catalogue", "Catalogue");
  const versions = page.getByRole("button", { name: /^Autres? versions? de Debian/ });
  await versions.press("Enter");
  await expect(versions).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByText("Debian 12.14.0")).toBeVisible();
  await sansDebordement(page);

  const processeur = page.getByRole("combobox", { name: "Processeur des appareils" });
  await ouvreEtFermeAuClavier(page, processeur, page.getByRole("listbox"));
  await processeur.click();
  await page.getByRole("option", { name: "ARM 64 bits" }).click();
  await expect(page.getByText("Pas pour ce processeur").first()).toBeVisible();
  await sansDebordement(page);
});

test("un téléchargement en échec se redemande depuis la sélection multiple", async ({ page, serveur }) => {
  // Sa propre version, que les autres essais ne lisent pas.
  serveur.base((b) => b.exec(`INSERT INTO catalog_entries(distro,codename,major,version_full,channel,arch,extract_method,kernel_url,initrd_url,discovered_at)
    VALUES('rocky',NULL,10,'10.1','stable','amd64','direct','https://media.atelier.invalid/linux','https://media.atelier.invalid/initrd.gz',datetime('now'))`));
  await ouvrir(page, "/systemes/catalogue", "Catalogue");
  await page.getByRole("button", { name: "Choisir plusieurs systèmes" }).click();
  const envoyer = page.getByRole("button", { name: "Télécharger la sélection" });
  await expect(envoyer).toBeDisabled();
  await page.getByRole("checkbox", { name: /^Choisir Rocky/ }).press("Space");
  await expect(page.getByText("1 système choisi")).toBeVisible();
  await envoyer.click();
  await expect(page.getByText("Téléchargement demandé", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Choisir plusieurs systèmes" })).toBeVisible();
  await expect.poll(() => serveur.base((b) => b.prepare("SELECT count(*) AS n FROM os_images WHERE distro='rocky'").get())).toMatchObject({ n: 1 });
});
