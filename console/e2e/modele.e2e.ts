// SPDX-License-Identifier: LGPL-3.0-only
/** La page d’un modèle, sa création, son import et son export. */
import { randomBytes } from "node:crypto";
import { readFile } from "node:fs/promises";
import { expect, test, type Serveur } from "./outils/essai.ts";
import { champSecret, ouvreEtFermeAuClavier, ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";
import { dupliquerModele, nomDEssai, trouverModele } from "./outils/modeles.ts";

const LISTE = "Modèles d’installation";
const motDePasse = () => randomBytes(12).toString("base64url");
const lireReglages = async (serveur: Serveur, id: number) => (await (await serveur.api.get(`/admin/api/presets/${id}/deployment`)).json()) as { partition_mode: string; partition_recipe: string; network_plan: string };

test("un modèle s’ouvre en clair et en sombre à 320 et 390 px", async ({ page }) => {
  await verifierOuverture(page, "/systemes/modeles/1", "Debian 13 · Standard");
});

test("chaque sujet du modèle tient à 320 px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes/modeles/1", "Debian 13 · Standard");
  const sujets = page.getByRole("main").getByRole("listitem").getByRole("link");
  const nombre = await sujets.count();
  expect(nombre).toBeGreaterThan(8);
  for (let rang = 0; rang < nombre; rang += 1) {
    await sujets.nth(rang).click();
    await expect(page.getByRole("link", { name: "Tout le modèle" })).toBeVisible();
    await sansDebordement(page);
    await page.getByRole("link", { name: "Tout le modèle" }).click();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Debian 13 · Standard");
  }
});

test("une modification attend « Enregistrer », s’abandonne, ou part au serveur", async ({ page, serveur }) => {
  const { id, nom } = await dupliquerModele(serveur);
  await ouvrir(page, `/systemes/modeles/${id}/general`, "Nom, compte et accès");
  const description = page.getByLabel("Description (facultatif)");
  const avant = await description.inputValue();
  await description.fill("Changée puis abandonnée");
  await expect(page.getByText("Modifications non enregistrées")).toBeVisible();
  await page.getByRole("button", { name: "Annuler" }).click();
  await expect(description).toHaveValue(avant);
  await expect(page.getByText("Modifications non enregistrées")).toHaveCount(0);
  await description.fill("Gardée par l’essai");
  await page.getByRole("button", { name: "Enregistrer" }).click();
  await expect(page.getByText("Modèle enregistré")).toBeVisible();
  expect(trouverModele(serveur, nom)).toMatchObject({ description: "Gardée par l’essai" });
});

test("des disques sur mesure se composent au clavier et s’enregistrent", async ({ page, serveur }) => {
  const { id } = await dupliquerModele(serveur);
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, `/systemes/modeles/${id}/disks`, "Disques");
  await page.getByRole("radio", { name: /^Sur mesure/ }).press("Space");
  const regler = page.getByRole("button", { name: /^Régler le disque/ }).first();
  await ouvreEtFermeAuClavier(page, regler, page.getByRole("dialog", { name: /^Disque / }));

  const ajouter = page.getByRole("button", { name: "Ajouter une partition" }).first();
  await ajouter.press("Enter");
  const fenetre = page.getByRole("dialog", { name: "Ajouter une partition" });
  await sansDebordement(page);
  await fenetre.getByRole("radio", { name: "Une taille fixe" }).press("Space");
  const dossier = fenetre.getByLabel("Dossier");
  await dossier.fill("srv");
  await expect(dossier).toHaveAttribute("aria-invalid", "true");
  await dossier.fill("/srv");
  await fenetre.getByLabel("Taille en Mo").fill("2000");
  await fenetre.getByRole("button", { name: "Ajouter" }).press("Enter");
  await expect(fenetre).toBeHidden();
  await expect(page.getByRole("button", { name: /\/srv .*2 Go/ })).toBeVisible();
  await sansDebordement(page);

  await page.getByRole("button", { name: "Enregistrer" }).press("Enter");
  await expect(page.getByText("Modèle enregistré")).toBeVisible();
  const lu = await lireReglages(serveur, id);
  expect(lu.partition_mode).toBe("custom");
  expect(lu.partition_recipe).toContain("/srv");
});

test("une carte réseau s’ajoute, et sa fenêtre tient à 320 px", async ({ page, serveur }) => {
  const { id } = await dupliquerModele(serveur);
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, `/systemes/modeles/${id}/network`, "Réseau");
  const ajouter = page.getByRole("button", { name: "Ajouter une carte" });
  const fenetre = page.getByRole("dialog");
  await ouvreEtFermeAuClavier(page, ajouter, fenetre);
  await ajouter.click();
  await sansDebordement(page);
  await fenetre.getByRole("button", { name: "Ajouter", exact: true }).click();
  await expect(fenetre).toBeHidden();
  await page.getByRole("button", { name: "Enregistrer" }).click();
  await expect(page.getByText("Modèle enregistré")).toBeVisible();
  expect((await lireReglages(serveur, id)).network_plan).not.toBe("");
});

test("un texte JSON illisible se signale, sans casser l’éditeur de disques", async ({ page }) => {
  await ouvrir(page, "/systemes/modeles/1/json", "Données brutes (JSON)");
  const texte = page.getByRole("textbox", { name: "Disques, partitions, LVM et RAID" });
  await texte.fill("{ pas du JSON");
  await expect(texte).toHaveAttribute("aria-invalid", "true");
  await page.getByRole("link", { name: "Tout le modèle" }).click();
  await page.getByRole("link", { name: /^Disques/ }).click();
  await expect(page.getByText("Le texte JSON enregistré ne se lit pas")).toBeVisible();
});

test("un modèle se crée depuis la liste", async ({ page, serveur }) => {
  const nom = nomDEssai("Créé");
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes/modeles", LISTE);
  const bouton = page.getByRole("button", { name: "Créer un modèle" });
  const fenetre = page.getByRole("dialog", { name: "Créer un modèle" });
  await ouvreEtFermeAuClavier(page, bouton, fenetre);
  await bouton.click();
  const creer = fenetre.getByRole("button", { name: "Créer le modèle" });
  await expect(creer).toBeDisabled();
  await fenetre.getByLabel("Nom du modèle").fill(nom);
  await fenetre.getByLabel("Compte à créer").fill("atelier");
  const secret = motDePasse();
  await champSecret(fenetre, "Mot de passe").fill(secret);
  await champSecret(fenetre, "Le même mot de passe").fill(`${secret}x`);
  await sansDebordement(page);
  await creer.click();
  await expect(champSecret(fenetre, "Le même mot de passe")).toHaveAttribute("aria-invalid", "true");
  await champSecret(fenetre, "Le même mot de passe").fill(secret);
  await creer.click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(nom);
  expect(trouverModele(serveur, nom)).toMatchObject({ distro: "debian" });
});

test("un modèle s’exporte sans secret, puis s’importe sous un autre nom", async ({ page, serveur, browserName }) => {
  if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/systemes/modeles/1", "Debian 13 · Standard");
  const bouton = page.getByRole("button", { name: "Exporter" });
  const fenetre = page.getByRole("dialog", { name: "Exporter « Debian 13 · Standard »" });
  await ouvreEtFermeAuClavier(page, bouton, fenetre);
  await bouton.click();
  await sansDebordement(page);
  await fenetre.getByRole("button", { name: "Copier" }).click();
  await expect(page.getByText("Modèle copié")).toBeVisible();
  const [fichier] = await Promise.all([page.waitForEvent("download"), fenetre.getByRole("button", { name: "Enregistrer le fichier" }).click()]);
  const texte = await readFile(await fichier.path(), "utf8");
  expect(texte).not.toMatch(/\$6\$|password_hash|"password"/);
  await page.keyboard.press("Escape");

  const nom = nomDEssai("Importé");
  await ouvrir(page, "/systemes/modeles", LISTE);
  await page.getByRole("button", { name: "Importer" }).click();
  const importation = page.getByRole("dialog", { name: "Importer un modèle" });
  const contenu = importation.getByLabel("Contenu du modèle (JSON)");
  await contenu.fill("pas du JSON");
  await expect(contenu).toHaveAttribute("aria-invalid", "true");
  await contenu.fill(texte);
  await expect(importation.getByText("« Debian 13 · Standard » existe déjà : ses réglages seront remplacés.")).toBeVisible();
  await sansDebordement(page);
  await contenu.fill(JSON.stringify({ ...(JSON.parse(texte) as object), name: nom }));
  await champSecret(importation, "Mot de passe du compte").fill(motDePasse());
  await importation.getByRole("button", { name: "Importer", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(nom);
  expect(trouverModele(serveur, nom)).toBeDefined();
});
