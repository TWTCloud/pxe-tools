// SPDX-License-Identifier: LGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { declarer } from "./outils/appareils.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/appareils", "Appareils");
});

test("la recherche et les filtres réduisent la liste", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  const ligne = (nom: string) => page.getByRole("row", { name: new RegExp(nom) });
  await page.getByPlaceholder("Nom, adresse IP ou MAC").fill("atelier-06");
  await expect(ligne("atelier-06")).toBeVisible();
  await expect(ligne("atelier-01")).toHaveCount(0);
  await page.getByPlaceholder("Nom, adresse IP ou MAC").fill("introuvable-ici");
  await page.getByRole("button", { name: "Tout afficher" }).click();
  await expect(ligne("atelier-01")).toBeVisible();

  const filtre = page.getByRole("combobox", { name: "Filtrer par état" });
  await ouvreEtFermeAuClavier(page, filtre, page.getByRole("listbox"));
  await filtre.click();
  await page.getByRole("option", { name: "En échec" }).click();
  await expect(ligne("atelier-08")).toBeVisible();
  await expect(ligne("atelier-01")).toHaveCount(0);
});

test("le menu d’une ligne se ferme avec Échap et rend le focus", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: "Actions pour atelier-01" }), page.getByRole("menu"));
});

test("un appareil se déclare avec son adresse MAC, après une saisie refusée", async ({ page, serveur }) => {
  const { mac } = await declarer(serveur);
  await ouvrir(page, "/appareils", "Appareils");
  await page.getByRole("button", { name: "Ajouter un appareil" }).click();
  const fenetre = page.getByRole("dialog", { name: "Ajouter un appareil" });
  await fenetre.getByRole("button", { name: "Le déclarer à l’avance avec son adresse MAC" }).click();
  await fenetre.getByLabel("Adresse MAC").fill("02:00");
  await fenetre.getByRole("button", { name: "Déclarer l’appareil" }).click();
  await expect(fenetre.getByText("Six groupes de deux caractères")).toBeVisible();
  await expect(fenetre.getByLabel("Adresse MAC")).toHaveAttribute("aria-invalid", "true");
  await page.setViewportSize({ width: 320, height: 720 });
  await sansDebordement(page);

  const nouvelle = mac.replace(/^02:00:01/, "02:00:02");
  await fenetre.getByLabel("Adresse MAC").fill(nouvelle);
  await fenetre.getByRole("button", { name: "Déclarer l’appareil" }).click();
  await expect(fenetre).toBeHidden();
  await expect(page.getByText("Appareil déclaré", { exact: true })).toBeVisible();
  expect(serveur.base((b) => b.prepare("SELECT count(*) AS n FROM machines WHERE mac=?").get(nouvelle))).toMatchObject({ n: 1 });
});

test("« Ajouter un appareil » se ferme avec Échap et rend le focus", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: "Ajouter un appareil" }), page.getByRole("dialog"));
  await expect(page).toHaveURL(/#\/appareils$/);
});

test("supprimer demande de saisir le mot exact", async ({ page, serveur, surveillance }) => {
  const { id, nom } = await declarer(serveur);
  await ouvrir(page, "/appareils", "Appareils");
  await page.getByPlaceholder("Nom, adresse IP ou MAC").fill(nom);
  // La recherche part après un court délai : cliquer avant viserait une ligne qui bouge.
  await expect(page.getByText("1 appareil affiché")).toBeVisible();
  await page.getByRole("checkbox", { name: `Sélectionner ${nom}` }).click();
  await page.getByRole("button", { name: "Supprimer…" }).click();
  const fenetre = page.getByRole("alertdialog", { name: `Supprimer ${nom} ?` });
  const confirmer = fenetre.getByRole("button", { name: "Supprimer", exact: true });
  const champ = fenetre.getByLabel("Saisissez SUPPRIMER pour confirmer");
  await expect(confirmer).toBeDisabled();
  await champ.fill("supprimer");
  await expect(confirmer).toBeDisabled();
  await champ.fill("SUPPRIMER");

  // Le serveur n’efface les menus de démarrage que dans un dossier de root ; ici il refuse, et la fenêtre doit le dire.
  surveillance.tolerer(/status of 409.*\/admin\/api\/devices\/delete/);
  await confirmer.click();
  await expect(fenetre.getByRole("alert")).toHaveText("La suppression des appareils a été interrompue. Réessayez.");
  await expect(confirmer).toBeEnabled();

  // La suite se joue avec la réponse qu’il donne quand il est installé.
  await page.route("**/admin/api/devices/delete", (route) => {
    expect(route.request().postDataJSON()).toEqual({ ids: [String(id)], confirm: "SUPPRIMER" });
    return route.fulfill({ json: { deleted: 1, in_progress: 0, missing: 0 } });
  });
  await confirmer.click();
  await expect(fenetre).toBeHidden();
  await expect(page.getByText("Appareil supprimé", { exact: true })).toBeVisible();
});
