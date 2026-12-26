// SPDX-License-Identifier: LGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { declarer } from "./outils/appareils.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";
import { jouer } from "./outils/reponses.ts";

for (const [onglet, chemin] of Object.entries({
  "Vue d’ensemble": "", Matériel: "/materiel", Disques: "/disques", Activité: "/activite", Réglages: "/reglages",
}))
  test(`l’onglet « ${onglet} » s’ouvre en clair et en sombre à 320 et 390 px`, async ({ page }) => {
    await verifierOuverture(page, `/appareils/1${chemin}`, "atelier-01");
    await expect(page.getByRole("tab", { name: onglet })).toHaveAttribute("aria-selected", "true");
  });

test("chaque état d’appareil a sa fiche", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  for (let id = 2; id <= 13; id += 1) {
    await ouvrir(page, `/appareils/${id}`, /./);
    await expect(page.getByRole("heading", { level: 1 })).not.toHaveText("Cette page n’existe pas");
    await sansDebordement(page);
  }
});

test("un appareil qui n’existe pas le dit", async ({ page, surveillance }) => {
  surveillance.tolerer(/status of 404.*\/admin\/api\/devices\/99999/);
  await verifierOuverture(page, "/appareils/99999", "Cette page n’existe pas");
});

test("le détail du relevé s’ouvre au clavier et tient sur un téléphone", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/1/materiel", "atelier-01");
  await page.getByRole("button", { name: "Tout le détail du relevé" }).press("Enter");
  await expect(page.getByRole("heading", { name: "Micrologiciel et noyau" })).toBeVisible();
  await sansDebordement(page);
});

test("le détail technique de chaque disque tient sur un téléphone", async ({ page }) => {
  test.fail(true, "Défaut de main : le CID et le CSD d’une mémoire eMMC sont coupés, « .donnee » interdit le retour à la ligne.");
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/1/disques", "atelier-01");
  for (const repli of await page.getByRole("button", { name: "Relevé de santé (SMART) et détails techniques" }).all()) await repli.press("Enter");
  await expect(page.getByText("Autodiagnostic").first()).toBeVisible();
  await sansDebordement(page);
});

test("les onglets se parcourent aux flèches", async ({ page }) => {
  await ouvrir(page, "/appareils/1", "atelier-01");
  await page.getByRole("tab", { name: "Vue d’ensemble" }).focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/appareils\/1\/materiel$/);
});

test("les menus se ferment avec Échap et rendent le focus", async ({ page }) => {
  await ouvrir(page, "/appareils/1", "atelier-01");
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: "Actions" }), page.getByRole("menu"));
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: "Changer d’appareil" }), page.getByRole("menu"));
});

test("une note s’enregistre", async ({ page, serveur }) => {
  const { id, nom } = await declarer(serveur);
  await ouvrir(page, `/appareils/${id}`, nom);
  await page.getByRole("button", { name: "Ajouter" }).click();
  await page.getByRole("textbox", { name: "Note" }).fill("Baie 3, sous la fenêtre");
  await page.getByRole("button", { name: "Enregistrer" }).click();
  await expect(page.getByText("Note enregistrée")).toBeVisible();
  await page.reload();
  await expect(page.getByText("Baie 3, sous la fenêtre")).toBeVisible();
});

test("une installation de Windows réservée s’annonce sur la fiche et se retire", async ({ page }) => {
  // Une vraie réservation demande un média Windows préparé par le service de traitement.
  const affectation = { label: "Windows Server 2025 Standard", unattended: true, playbook: null, served: false, applied: false, first_boot: false, expires_at: new Date(Date.now() + 3_600_000).toISOString() };
  const adresse = "/admin/api/devices/6/windows-assignment";
  await jouer(page, "GET", adresse, { assignment: affectation });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/6", "atelier-06");
  await expect(page.getByText("Windows Server 2025 Standard sera installé au prochain démarrage")).toBeVisible();
  await sansDebordement(page);
  const demandes = await jouer(page, "DELETE", adresse, {});
  await jouer(page, "GET", adresse, { assignment: null });
  await page.getByRole("button", { name: "Retirer" }).click();
  await expect(page.getByText("Installation de Windows retirée")).toBeVisible();
  await expect(page.getByText("sera installé au prochain démarrage")).toHaveCount(0);
  expect(demandes).toHaveLength(1);
});
