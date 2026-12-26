// SPDX-License-Identifier: LGPL-3.0-only
/** Le schéma en tête de la fiche : dessiné en large, empilé sur téléphone. */
import { expect, test } from "./outils/essai.ts";
import { ouvrir, sansDebordement } from "./outils/controles.ts";

for (const [largeur, viewport] of Object.entries({ large: { width: 1440, height: 900 }, étroit: { width: 320, height: 720 } }))
  test(`en ${largeur}, un nœud s’ouvre et se referme au clavier`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await ouvrir(page, "/appareils/6", "atelier-06");
    const schema = page.getByRole("region", { name: "Schéma de l’appareil" });
    const noeud = schema.getByRole("button", { name: "Démarrage par le réseau" });
    await noeud.press("Enter");
    await expect(noeud).toHaveAttribute("aria-expanded", "true");
    await expect(schema.getByRole("button", { name: "Copier 02:00:00:00:00:06" })).toBeVisible();
    await expect(noeud).toBeFocused();
    await sansDebordement(page);
    await noeud.press("Enter");
    await expect(noeud).toHaveAttribute("aria-expanded", "false");
  });

test("montre le système installé, le modèle et les disques", async ({ page }) => {
  await ouvrir(page, "/appareils/6", "atelier-06");
  const schema = page.getByRole("region", { name: "Schéma de l’appareil" });
  await expect(schema.getByRole("button", { name: /^Debian 13/ }).first()).toBeVisible();
  await expect(schema.getByRole("button", { name: /^(476|477|512|4 To|3,6)/ }).first()).toBeVisible();
});
