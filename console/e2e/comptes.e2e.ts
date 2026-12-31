// SPDX-License-Identifier: AGPL-3.0-only
/** Les comptes et leurs droits, « Mon compte », et les jetons d’accès. */
import { randomBytes } from "node:crypto";
import { COMPTE, expect, surveiller, test, type Page, type Serveur } from "./outils/essai.ts";
import { champSecret, ouvreEtFermeAuClavier, ouvrir, saisirSecret, sansDebordement, verifierOuverture } from "./outils/controles.ts";
import { colle } from "./outils/presse-papiers.ts";
import { ouvrirSection } from "./outils/reglages.ts";
import { jouer } from "./outils/reponses.ts";

const suffixe = () => randomBytes(3).toString("hex");
const motDePasse = () => randomBytes(12).toString("base64url");

interface CompteLu {
  username: string;
  enabled: boolean;
  admin: boolean;
  rights: string[];
}
const lireCompte = async (serveur: Serveur, nom: string) =>
  ((await (await serveur.api.get("/admin/api/accounts")).json()) as { accounts: CompteLu[] }).accounts.find((c) => c.username === nom);

async function creerCompte(serveur: Serveur, rights: string[]) {
  const [nom, secret] = [`essai-${suffixe()}`, motDePasse()];
  const reponse = await serveur.api.post("/admin/api/accounts", { data: { username: nom, password: secret, admin: false, rights, code: "" } });
  expect(reponse.ok(), await reponse.text()).toBe(true);
  return { nom, secret };
}

async function demanderEntree(page: Page, nom: string, secret: string) {
  await page.goto("/login?next=/app/");
  await page.getByLabel("Identifiant").fill(nom);
  await saisirSecret(page, "Mot de passe", secret);
  await page.getByRole("button", { name: "Se connecter", exact: true }).click();
}

async function connecter(page: Page, nom: string, secret: string) {
  await demanderEntree(page, nom, secret);
  // L’adresse de la connexion contient elle aussi « /app/ », dans sa demande de retour.
  await expect(page).toHaveURL(/^[^?]*\/app\//, { timeout: 30_000 });
}

const ouvrirComptes = (page: Page) => ouvrirSection(page, "comptes");

test("« Mon compte » s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/compte", "Mon compte");
  await expect(page.getByText(`Compte « ${COMPTE} », administrateur de TWT Deploy.`)).toBeVisible();
});

test("les fenêtres des comptes tiennent à 320 px, se ferment avec Échap et rendent le focus", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  const comptes = await ouvrirComptes(page);
  const ajouter = comptes.getByRole("button", { name: "Ajouter un compte" });
  await ouvreEtFermeAuClavier(page, ajouter, page.getByRole("dialog", { name: "Ajouter un compte" }));
  await ajouter.click();
  await sansDebordement(page);
  await page.keyboard.press("Escape");
  for (const [rang, nom] of ["Jetons de tous les comptes", "Journal des accès"].entries()) {
    const bouton = comptes.getByRole("button", { name: "Consulter" }).nth(rang);
    await bouton.click();
    await expect(page.getByRole("dialog", { name: nom })).toBeVisible();
    await sansDebordement(page);
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toBeHidden();
    await expect(bouton).toBeFocused();
  }
});

test("un compte se crée, change de droits, se désactive, se réactive, et le journal le dit", async ({ page, serveur, surveillance }) => {
  surveillance.tolerer(/status of 4\d\d.*\/admin\/api\/accounts/);
  const nom = `essai-${suffixe()}`;
  const comptes = await ouvrirComptes(page);
  await comptes.getByRole("button", { name: "Ajouter un compte" }).click();
  const creation = page.getByRole("dialog", { name: "Ajouter un compte" });
  const valider = creation.getByRole("button", { name: "Ajouter le compte" });
  await expect(valider).toBeDisabled();
  await creation.getByLabel("Identifiant").fill(nom);
  const initial = champSecret(creation, "Mot de passe initial");
  await saisirSecret(creation, "Mot de passe initial", "court");
  await valider.click();
  await expect(initial).toHaveAttribute("aria-invalid", "true");
  await saisirSecret(creation, "Mot de passe initial", motDePasse());
  await creation.getByRole("checkbox", { name: "Consulter l’inventaire" }).click();
  await valider.click();
  await expect(creation).toBeHidden();
  expect((await lireCompte(serveur, nom))?.rights).toHaveLength(1);

  const menu = comptes.getByRole("button", { name: `Actions pour ${nom}` });
  await menu.click();
  await page.getByRole("menuitem", { name: "Modifier…" }).click();
  const edition = page.getByRole("dialog", { name: `Modifier « ${nom} »` });
  await expect(edition.getByRole("button", { name: "Enregistrer" }), "rien n’a changé").toBeDisabled();
  await edition.getByRole("checkbox", { name: "Administrateur : tous les droits" }).click();
  await edition.getByRole("button", { name: "Enregistrer" }).click();
  await expect(edition).toBeHidden();
  expect(await lireCompte(serveur, nom)).toMatchObject({ admin: true });

  await menu.click();
  await page.getByRole("menuitem", { name: "Désactiver…" }).click();
  const retrait = page.getByRole("alertdialog", { name: `Désactiver le compte « ${nom} » ?` });
  await page.keyboard.press("Escape");
  await expect(retrait).toBeHidden();
  await expect(menu).toBeFocused();
  await menu.click();
  await page.getByRole("menuitem", { name: "Désactiver…" }).click();
  await retrait.getByRole("button", { name: "Désactiver" }).click();
  await expect(page.getByText("Compte désactivé")).toBeVisible();
  expect(await lireCompte(serveur, nom)).toMatchObject({ enabled: false });
  await menu.click();
  await page.getByRole("menuitem", { name: "Réactiver" }).click();
  await expect(page.getByText("Compte réactivé")).toBeVisible();
  expect(await lireCompte(serveur, nom)).toMatchObject({ enabled: true });

  await comptes.getByRole("button", { name: "Consulter" }).nth(1).click();
  await expect(page.getByRole("dialog", { name: "Journal des accès" })).toContainText(`Compte créé : ${nom}`);
});

test("un jeton s’affiche une seule fois, se copie, se renouvelle et se révoque", async ({ page, browserName }) => {
  if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
  await page.setViewportSize({ width: 390, height: 844 });
  const nom = `Jeton ${suffixe()}`;
  await ouvrir(page, "/compte/jetons", "Mon compte");
  await page.getByRole("button", { name: "Créer un jeton" }).click();
  const creation = page.getByRole("dialog", { name: "Créer un jeton" });
  await sansDebordement(page);
  await creation.getByLabel("Nom du jeton").fill(nom);
  await creation.getByRole("button", { name: "Créer le jeton" }).click();

  const affichage = page.getByRole("alertdialog", { name: "Copiez votre jeton maintenant" });
  const lireSecret = async () => {
    await expect(affichage).toBeVisible();
    await sansDebordement(page);
    const copier = affichage.getByRole("button", { name: "Copier le jeton" });
    const secret = (await copier.textContent())?.trim() ?? "";
    expect(secret.length).toBeGreaterThan(20);
    await copier.click();
    await expect(affichage.getByRole("button", { name: "Copié", exact: true })).toBeVisible();
    await affichage.getByRole("button", { name: "J’ai copié le jeton" }).click();
    await expect(affichage).toBeHidden();
    expect(await colle(page)).toBe(secret);
    await expect(page.getByText(secret)).toHaveCount(0);
    return secret;
  };
  const premier = await lireSecret();

  const menu = page.getByRole("button", { name: `Actions pour ${nom}` });
  await menu.click();
  await page.getByRole("menuitem", { name: "Renouveler…" }).click();
  await page.getByRole("alertdialog", { name: `Renouveler « ${nom} » ?` }).getByRole("button", { name: "Renouveler" }).click();
  expect(await lireSecret()).not.toBe(premier);

  await menu.click();
  await page.getByRole("menuitem", { name: "Révoquer…" }).click();
  const retrait = page.getByRole("alertdialog", { name: `Révoquer « ${nom} » ?` });
  await page.keyboard.press("Escape");
  await expect(retrait).toBeHidden();
  await expect(menu).toBeFocused();
  await menu.click();
  await page.getByRole("menuitem", { name: "Révoquer…" }).click();
  await retrait.getByRole("button", { name: "Révoquer" }).click();
  await expect(page.getByText("Jeton révoqué")).toBeVisible();
  await expect(menu).toHaveCount(0);
});

test("un compte limité ne voit que ses écrans, et change lui-même son mot de passe", async ({ browser, serveur, baseURL }) => {
  test.slow();
  const { nom, secret } = await creerCompte(serveur, ["devices.read"]);
  const contexte = await browser.newContext({ storageState: { cookies: [], origins: [] } });
  const page = await contexte.newPage();
  const erreurs = surveiller(page, baseURL ?? "");
  await connecter(page, nom, secret);
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  const menu = page.getByRole("complementary", { name: "Menu principal" });
  await expect(menu.getByRole("link", { name: "Appareils" })).toBeVisible();
  await expect(menu.getByRole("link", { name: "Réglages" })).toHaveCount(0);
  await ouvrir(page, "/appareils", "Appareils");
  await expect(page.getByRole("button", { name: "Ajouter un appareil" })).toHaveCount(0);
  const demandes: string[] = [];
  page.on("request", (r) => demandes.push(new URL(r.url()).pathname));
  await page.keyboard.press("Control+k");
  const recherche = page.getByRole("combobox", { name: "Recherche rapide" });
  await recherche.fill("atelier-06");
  await expect(page.getByRole("option", { name: /atelier-06/ })).toBeVisible();
  await recherche.fill("Télécharger un système");
  await expect(page.getByText(/^Aucun résultat/)).toBeVisible();
  await page.keyboard.press("Escape");
  expect(demandes).not.toContain("/admin/api/systems");
  const refus = await page.request.get("/admin/api/systems");
  expect(refus.status()).toBe(403);
  expect(await refus.json()).toMatchObject({ error: "forbidden" });
  await ouvrir(page, "/reglages", "Cette page n’existe pas");

  await ouvrir(page, "/compte", "Mon compte");
  await expect(page.getByText(`Compte « ${nom} », accès personnalisé.`)).toBeVisible();
  const [actuel, nouveau, encore] = ["Mot de passe actuel", "Nouveau mot de passe", "Le même, encore une fois"] as const;
  const changer = page.getByRole("button", { name: "Changer le mot de passe" });
  // Le vrai rappel d’activité peut être refusé pendant le changement, et le navigateur le noterait : l’essai suivant s’en charge.
  await jouer(page, "POST", "/admin/session", { remaining: 3600 });
  const suivant = motDePasse();
  await saisirSecret(page, actuel, "ce-n-est-pas-lui");
  await saisirSecret(page, nouveau, suivant);
  await saisirSecret(page, encore, suivant);
  await changer.click();
  await expect(champSecret(page, actuel)).toHaveAttribute("aria-invalid", "true");
  await saisirSecret(page, actuel, secret);
  await changer.click();
  // Compilé sans optimisation, le serveur met plusieurs secondes à vérifier puis à protéger un mot de passe.
  await expect(page.getByText("Mot de passe changé")).toBeVisible({ timeout: 30_000 });
  await expect(champSecret(page, nouveau)).toHaveValue("");
  const relevees = erreurs().filter((e) => !/status of 4\d\d.*\/me\/password/.test(e));
  await contexte.close();
  expect(relevees, "erreurs relevées dans le navigateur").toEqual([]);

  const autre = await browser.newContext({ storageState: { cookies: [], origins: [] } });
  const retour = await autre.newPage();
  await demanderEntree(retour, nom, secret);
  await expect(retour.getByText("Identifiant ou mot de passe incorrect."), "l’ancien mot de passe ne sert plus").toBeVisible({ timeout: 30_000 });
  await connecter(retour, nom, suivant);
  await autre.close();
});

test("changer son mot de passe ne renvoie pas à la connexion", async ({ browser, serveur }) => {
  test.slow();
  const { nom, secret } = await creerCompte(serveur, ["devices.read"]);
  const contexte = await browser.newContext({ storageState: { cookies: [], origins: [] } });
  const page = await contexte.newPage();
  await connecter(page, nom, secret);
  await ouvrir(page, "/compte", "Mon compte");
  // Le serveur ferme l’ancienne session avant que la page ait reçu la nouvelle : ce moment est tenu ouvert ici.
  let rappele = () => {};
  const rappel = new Promise<void>((rendre) => (rappele = rendre));
  let enCours = false;
  await page.route("**/admin/session", async (route) => {
    if (!enCours) return route.continue();
    await route.fulfill({ status: 401, headers: { "x-pxe-login-required": "1" }, body: "Authentication required\n" });
    rappele();
  });
  await page.route("**/admin/api/me/password", async (route) => {
    enCours = true;
    // La console envoie son rappel au plus toutes les cinq secondes ; sans rappel, le changement suit son cours.
    await Promise.race([rappel, new Promise((rendre) => setTimeout(rendre, 7000))]);
    await route.continue();
    enCours = false;
  });
  const suivant = motDePasse();
  await saisirSecret(page, "Mot de passe actuel", secret);
  for (const libelle of ["Nouveau mot de passe", "Le même, encore une fois"]) await saisirSecret(page, libelle, suivant);
  await page.getByRole("button", { name: "Changer le mot de passe" }).click();
  const annonce = page.getByText("Mot de passe changé");
  await expect(annonce.or(page.getByRole("heading", { name: "Connectez-vous" }))).toBeVisible({ timeout: 30_000 });
  const reussi = await annonce.isVisible();
  await page.unrouteAll({ behavior: "ignoreErrors" });
  await contexte.close();
  expect(reussi, "la page annonce le changement").toBe(true);
});
