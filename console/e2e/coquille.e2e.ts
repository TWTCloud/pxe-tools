// SPDX-License-Identifier: LGPL-3.0-only
/** Ce qui entoure tous les écrans : menu latéral, barre du haut, aide, recherche, thème. */
import { COMPTE, INDICATEUR_REFUSE, expect, test } from "./outils/essai.ts";
import { ouvreEtFermeAuClavier, ouvrir, parcourirAuClavier, sansDebordement, verifierOuverture } from "./outils/controles.ts";

const TELEPHONE = { width: 390, height: 844 };

test("le clavier parcourt la page dans l’ordre, et chaque arrêt se voit", async ({ page }) => {
  await ouvrir(page, "/activite", "Activité");
  await parcourirAuClavier(page, [
    "Aller au contenu", "PXE Tools, accueil", /^Recherche rapide/, "Accueil", "Appareils", "Activité", "Systèmes", "Sur ce serveur", "Catalogue",
    "Modèles d’installation", "Réglages", "Réduire le menu",
    "Aide", /^Notifications/, "Mon compte",
  ]);
});

test("« Aller au contenu » passe le menu", async ({ page }) => {
  await ouvrir(page, "/activite", "Activité");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(page.locator("#contenu")).toBeFocused();
});

test("« Mon compte » se ferme avec Échap et rend le focus", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  const bouton = page.getByRole("button", { name: "Mon compte" });
  await ouvreEtFermeAuClavier(page, bouton, page.getByRole("menu"));
  await bouton.click();
  await expect(page.getByRole("menu")).toContainText(COMPTE);
});

test("« Mon compte » se ferme quand on choisit une entrée, et ne masque plus la page", async ({ page }) => {
  test.fail(true, "Défaut de main : un lien de ce menu ne le ferme pas. Corrigé par la PR 417, qui retirera cette ligne.");
  await ouvrir(page, "/appareils", "Appareils");
  await page.getByRole("button", { name: "Mon compte" }).click();
  await page.getByRole("menuitem", { name: "Mon profil" }).click();
  await expect(page).toHaveURL(/#\/compte$/);
  await expect(page.getByRole("menu")).toBeHidden();
  // Un clic ordinaire vérifie que rien ne recouvre le bouton.
  await page.getByRole("button", { name: "Aide" }).click();
  await expect(page.getByRole("menu")).toBeVisible();
});

test("le thème choisi s’applique tout de suite et reste après un rechargement", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  await page.getByRole("button", { name: "Mon compte" }).click();
  await page.getByRole("menuitem", { name: "Sombre" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-mode", "dark");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-mode", "dark");
});

test("les notifications se ferment avec Échap et rendent le focus", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  await ouvreEtFermeAuClavier(page, page.getByRole("button", { name: /^Notifications/ }), page.getByRole("dialog", { name: "Notifications" }));
});

test("les fenêtres d’aide se ferment avec Échap et rendent le focus au bouton « Aide »", async ({ page }) => {
  await ouvrir(page, "/appareils", "Appareils");
  const aide = page.getByRole("button", { name: "Aide", exact: true });
  await ouvreEtFermeAuClavier(page, aide, page.getByRole("menu"));
  for (const nom of ["Démarrer un appareil par le réseau", "Raccourcis clavier"]) {
    await aide.click();
    await page.getByRole("menuitem", { name: nom }).click();
    await expect(page.getByRole("dialog", { name: nom })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toBeHidden();
    await expect(aide).toBeFocused();
  }
});

test("la recherche rapide s’ouvre par son raccourci, trouve un appareil et l’ouvre", async ({ page }) => {
  await ouvrir(page, "/activite", "Activité");
  await page.keyboard.press("Control+k");
  const champ = page.getByRole("combobox", { name: "Recherche rapide" });
  await expect(champ).toBeFocused();
  await champ.fill("atelier-06");
  await expect(page.getByRole("option", { name: /atelier-06/ })).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/appareils\/6$/);
  await expect(page.getByRole("dialog")).toBeHidden();
});

test("sur téléphone, le menu s’ouvre, se ferme avec Échap et après un choix", async ({ page }) => {
  await page.setViewportSize(TELEPHONE);
  await ouvrir(page, "/activite", "Activité");
  const bouton = page.getByRole("button", { name: "Ouvrir le menu" });
  const menu = page.getByRole("navigation", { name: "Menu principal" });
  await ouvreEtFermeAuClavier(page, bouton, menu);
  await bouton.click();
  await sansDebordement(page);
  await menu.getByRole("link", { name: "Appareils" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Appareils");
  await expect(menu).toBeHidden();
});

test("une adresse inconnue le dit et ramène à l’accueil", async ({ page }) => {
  await verifierOuverture(page, "/nulle-part", "Cette page n’existe pas");
  await page.getByRole("link", { name: "Revenir à l’accueil" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(/^Quel appareil/);
});

test("un écran pas encore porté renvoie à l’ancienne console", async ({ page }) => {
  await verifierOuverture(page, "/reglages", "Réglages");
  await expect(page.getByRole("link", { name: "Ouvrir l’ancienne console" })).toHaveAttribute("href", "/admin/");
});

test("l’indicateur de chargement respecte la politique de sécurité", async ({ page, browserName }) => {
  test.fail(browserName === "firefox", "Défaut de main : Firefox refuse l’animation du trait de l’indicateur de Kumo (style-src).");
  const refus: string[] = [];
  page.on("console", (m) => {
    if (INDICATEUR_REFUSE.test(m.text())) refus.push(m.text());
  });
  await ouvrir(page, "/appareils/5/suivi", /^Installation/);
  await expect(page.locator("animate").first()).toBeAttached();
  // Deux images rendues suffisent à lancer l’animation.
  await page.evaluate(() => new Promise((rendre) => requestAnimationFrame(() => requestAnimationFrame(rendre))));
  expect(refus).toEqual([]);
});
