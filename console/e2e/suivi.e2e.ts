// SPDX-License-Identifier: LGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvreEtFermeAuClavier, ouvrir, verifierOuverture } from "./outils/controles.ts";

/** Les opérations de la base d’essai (`tools/ui-audit/seed.py`). */
for (const { cas, chemin, titre, bloc } of [
  { cas: "installation en attente", chemin: "/appareils/4/suivi", titre: /^Installation/, bloc: "Démarrez atelier-04 pour commencer" },
  { cas: "installation en cours", chemin: "/appareils/5/suivi", titre: /^Installation/, bloc: /^Étape \d+ sur \d+/ },
  { cas: "installation réussie", chemin: "/appareils/6/suivi", titre: /^Installation/, bloc: "atelier-06 est prêt" },
  { cas: "installation en échec", chemin: "/appareils/8/suivi", titre: /^Installation/, bloc: /./ },
  { cas: "effacement en cours", chemin: "/appareils/9/operation", titre: "Effacement des disques", bloc: /^Étape \d+ sur \d+/ },
  { cas: "effacement terminé", chemin: "/appareils/10/operation", titre: "Effacement des disques", bloc: "Les disques choisis sont vides" },
  { cas: "test de disques en cours", chemin: "/appareils/11/operation", titre: "Test des disques", bloc: /^Étape \d+ sur \d+/ },
  { cas: "test de disques terminé", chemin: "/appareils/12/operation", titre: "Test des disques", bloc: "Test terminé" },
])
  test(`${cas} : s’ouvre en clair et en sombre à 320 et 390 px`, async ({ page }) => {
    await verifierOuverture(page, chemin, titre);
    await expect(page.getByRole("status").getByRole("heading", { level: 2, name: bloc })).toBeVisible();
  });

test("les messages reçus et le journal s’ouvrent au clavier", async ({ page }) => {
  await ouvrir(page, "/appareils/10/operation", "Effacement des disques");
  for (const nom of ["Messages reçus de l’appareil", "Journal technique"]) {
    const repli = page.getByRole("button", { name: nom });
    await repli.press("Enter");
    await expect(repli).toHaveAttribute("aria-expanded", "true");
  }
});

test("clôturer un suivi demande confirmation, et Échap rend le focus", async ({ page }) => {
  await ouvrir(page, "/appareils/5/suivi", /^Installation/);
  const autres = page.getByRole("button", { name: "Autres actions" });
  await ouvreEtFermeAuClavier(page, autres, page.getByRole("menu"));
  await autres.click();
  await page.getByRole("menuitem", { name: "Clôturer le suivi…" }).click();
  await expect(page.getByRole("alertdialog", { name: "Clôturer le suivi ?" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("alertdialog")).toBeHidden();
  await expect(autres).toBeFocused();
});

test("une installation programmée s’annule", async ({ page, serveur }) => {
  const { id, nom } = await preparer(serveur);
  const reponse = await serveur.api.post(`/admin/api/devices/${id}/install/debian`, {
    data: { hostname: nom, disk: `/dev/nvme0n1:AUDIT-NVME-${nom.slice(6).toUpperCase()}`, image: "1", preset: "1", confirm: true },
  });
  expect(reponse.ok(), await reponse.text()).toBe(true);
  await ouvrir(page, `/appareils/${id}/suivi`, /^Installation/);
  const annuler = page.getByRole("button", { name: "Annuler l’installation…" });
  await ouvreEtFermeAuClavier(page, annuler, page.getByRole("alertdialog"));
  await annuler.click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Annuler l’installation" }).click();
  await expect(page).toHaveURL(new RegExp(`#/appareils/${id}$`));
  expect(serveur.base((b) => b.prepare("SELECT status FROM actions WHERE machine_id=?").get(id))).toMatchObject({ status: "cancelled" });
});
