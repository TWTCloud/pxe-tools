// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";
import { ajouterSysteme } from "./outils/systemes.ts";

const carte = (page: Page, nom: string | RegExp) => page.getByRole("listitem").filter({ has: page.getByRole("heading", { level: 2, name: nom }) });

test("s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/systemes", "Systèmes");
  await expect(page.getByRole("complementary", { name: "Entretien des systèmes" })).toBeVisible();
});

test("un téléchargement bloqué le dit, et se relance", async ({ page, serveur }) => {
  const systeme = ajouterSysteme(serveur, { status: "downloading", progress_percent: 42, muetDepuis: 600 });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes", "Systèmes");
  const bloquee = carte(page, new RegExp(systeme.version));
  await expect(bloquee.getByText("Transfert sans progression")).toBeVisible();
  await expect(bloquee.getByText(/Aucune progression depuis plus de \d+ minutes.*Arrêté à 42 %\./)).toBeVisible();
  await sansDebordement(page);

  await bloquee.getByRole("button", { name: "Relancer le téléchargement" }).press("Enter");
  await expect(page.getByText("Téléchargement demandé", { exact: true })).toBeVisible();
  await expect(bloquee.getByText("En attente")).toBeVisible();
  expect(systeme.lire()).toEqual({ status: "pending", enabled: 1 });
});

test("un transfert montre sa progression et attend la confirmation pour s’annuler", async ({ page, serveur }) => {
  const systeme = ajouterSysteme(serveur, { status: "downloading", progress_percent: 42 });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes", "Systèmes");
  const transfert = carte(page, new RegExp(systeme.version));
  await expect(transfert.getByRole("meter", { name: "Téléchargement" })).toHaveAttribute("aria-valuenow", "42");
  await expect(transfert.getByRole("button", { name: "Relancer le téléchargement" })).toHaveCount(0);
  const annuler = transfert.getByRole("button", { name: "Annuler le téléchargement…" });
  const confirmation = page.getByRole("alertdialog", { name: /^Annuler le téléchargement de / });
  await annuler.click();
  await sansDebordement(page);
  await confirmation.getByRole("button", { name: "Fermer" }).click();
  expect(systeme.lire().status).toBe("downloading");
  await annuler.click();
  await confirmation.getByRole("button", { name: "Annuler le téléchargement" }).click();
  await expect(transfert.getByText("Annulation en cours")).toBeVisible();
  expect(systeme.lire().status).toBe("cancelling");
});

test("un téléchargement en échec donne sa raison, et se relance", async ({ page, serveur }) => {
  const systeme = ajouterSysteme(serveur, { status: "failed", error_msg: "Empreinte inattendue" });
  await ouvrir(page, "/systemes", "Systèmes");
  const echec = carte(page, new RegExp(systeme.version));
  await expect(echec.getByText("Empreinte inattendue")).toBeVisible();
  await echec.getByRole("button", { name: "Relancer", exact: true }).click();
  await expect(echec.getByText("En attente")).toBeVisible();
  expect(systeme.lire().status).toBe("pending");
});

test("le menu et la fenêtre des usages se ferment avec Échap et rendent le focus", async ({ page }) => {
  await ouvrir(page, "/systemes", "Systèmes");
  const menu = page.getByRole("button", { name: "Actions pour Debian 13.7.0" }).first();
  await ouvreEtFermeAuClavier(page, menu, page.getByRole("menu"));
  await menu.click();
  await page.getByRole("menuitem", { name: "Voir où il est utilisé" }).click();
  const fenetre = page.getByRole("dialog", { name: "Où est utilisé Debian 13.7.0 ?" });
  await expect(fenetre.getByRole("link", { name: "Debian 13 · Standard" })).toBeVisible();
  await page.setViewportSize({ width: 320, height: 720 });
  await sansDebordement(page);
  await page.keyboard.press("Escape");
  await expect(fenetre).toBeHidden();
  await expect(menu).toBeFocused();
});

test("un système utilisé par un modèle ne se supprime pas, et dit pourquoi", async ({ page }) => {
  await ouvrir(page, "/systemes", "Systèmes");
  await page.getByRole("button", { name: "Actions pour Ubuntu 24.04.4" }).click();
  await page.getByRole("menuitem", { name: "Supprimer…" }).click();
  const fenetre = page.getByRole("alertdialog", { name: "Ubuntu 24.04.4 ne peut pas être supprimé" });
  await expect(fenetre).toContainText("Suppression bloquée par un modèle d’installation.");
  await expect(fenetre.getByRole("button", { name: "Supprimer" })).toBeDisabled();
});

test("un système libre se désactive, puis se supprime après confirmation", async ({ page, serveur }) => {
  const systeme = ajouterSysteme(serveur, { status: "downloaded" });
  await ouvrir(page, "/systemes", "Systèmes");
  const menu = page.getByRole("button", { name: new RegExp(`^Actions pour .*${systeme.version}`) });
  await menu.click();
  await page.getByRole("menuitem", { name: "Désactiver" }).click();
  await expect(page.getByText("Système désactivé", { exact: true })).toBeVisible();
  expect(systeme.lire().enabled).toBe(0);

  await menu.click();
  await page.getByRole("menuitem", { name: "Supprimer…" }).click();
  await page.getByRole("alertdialog", { name: new RegExp(`^Supprimer .*${systeme.version}`) }).getByRole("button", { name: "Supprimer" }).click();
  await expect(page.getByText("Suppression demandée", { exact: true })).toBeVisible();
  await expect(carte(page, new RegExp(systeme.version)).getByText("Suppression en cours", { exact: true })).toBeVisible();
});

test("l’actualisation automatique du catalogue s’enregistre", async ({ page, serveur }) => {
  await ouvrir(page, "/systemes", "Systèmes");
  const interrupteur = page.getByRole("switch", { name: "Actualiser automatiquement le catalogue" });
  const depart = await interrupteur.getAttribute("aria-checked");
  await interrupteur.press("Space");
  await expect(page.getByText("Actualisation du catalogue enregistrée")).toBeVisible();
  await page.reload();
  await expect(interrupteur).toHaveAttribute("aria-checked", depart === "true" ? "false" : "true");
  const { auto } = (await (await serveur.api.get("/admin/api/catalog")).json()) as { auto: { enabled: boolean } };
  expect(auto.enabled).toBe(depart !== "true");
});
