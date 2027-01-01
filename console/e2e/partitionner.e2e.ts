// SPDX-License-Identifier: AGPL-3.0-only
/** « Partitionner à la main », depuis l’assistant d’installation. */
import { expect, test, type Page } from "./outils/essai.ts";
import { preparer, type Appareil } from "./outils/appareils.ts";
import { ouvreEtFermeAuClavier, ouvrir, saisirSecret, sansDebordement } from "./outils/controles.ts";

const TITRE = "Installer un système";

async function choisirDebian(page: Page, id: number) {
  await ouvrir(page, `/appareils/${id}/installer`, TITRE);
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).click();
  await expect(page.getByRole("heading", { name: "Sur quel disque ?" })).toBeFocused();
}

async function partitionner(page: Page, { id }: Appareil) {
  await choisirDebian(page, id);
  await page.getByRole("button", { name: /^Partitionner à la main/ }).click();
  await expect(page.getByRole("heading", { name: "Comment préparer les disques ?" })).toBeFocused();
}

test("le choix du disque tient à 320 px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await choisirDebian(page, 1);
  await sansDebordement(page);
});

test("l’éditeur tient à 320 et 390 px, et ses fenêtres se ferment avec Échap", async ({ page, serveur }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await partitionner(page, await preparer(serveur));
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: 720 });
      await sansDebordement(page);
    }
  }
  await page.setViewportSize({ width: 320, height: 720 });
  for (const [bouton, fenetre] of [[/^Régler le disque/, /^Disque /], [/^Système part/, /^Partition /], [/^Ajouter une partition/, /^Ajouter une partition/]] as const) {
    const declencheur = page.getByRole("button", { name: bouton }).first();
    await ouvreEtFermeAuClavier(page, declencheur, page.getByRole("dialog", { name: fenetre }));
    await declencheur.click();
    await sansDebordement(page);
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toBeHidden();
  }
});

test("sans modèle, une partition retirée bloque la suite et le dit", async ({ page, serveur }) => {
  await partitionner(page, await preparer(serveur));
  const continuer = page.getByRole("button", { name: "Continuer" });
  await expect(continuer).toBeEnabled();
  await page.getByRole("button", { name: /^Système part/ }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Retirer cette partition" }).click();
  await expect(page.getByText("À corriger avant de continuer")).toBeVisible();
  await expect(continuer).toBeDisabled();
});

test("de l’éditeur au suivi : rien ne part sans l’accord et le mot exact", async ({ page, serveur }) => {
  const appareil = await preparer(serveur);
  await page.setViewportSize({ width: 390, height: 844 });
  await partitionner(page, appareil);
  await page.getByRole("combobox", { name: /\/dev\/sda/ }).click();
  await page.getByRole("option", { name: /^Effacement partiel/ }).click();
  await page.getByRole("button", { name: "Continuer" }).click();

  await expect(page.getByRole("heading", { name: "Comment s’appellera-t-il ?" })).toBeFocused();
  await sansDebordement(page);
  await page.getByLabel("Nom de l’appareil").fill(appareil.nom);
  await page.getByLabel("Identifiant du compte").fill("atelier");
  for (const libelle of ["Nouveau mot de passe du compte", "Le même nouveau mot de passe"]) await saisirSecret(page, libelle, "un-mot-de-passe-d-essai");
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();

  await expect(page.getByRole("heading", { name: "Installer Debian 13.7.0 ?" })).toBeFocused();
  await expect(page.getByText("Ces disques seront entièrement effacés")).toBeVisible();
  await sansDebordement(page);
  const lancer = page.getByRole("button", { name: "Effacer et installer" });
  await page.getByRole("checkbox", { name: /^J’ai compris que/ }).click();
  await expect(lancer, "le mot manque").toBeDisabled();
  await page.getByRole("textbox", { name: /^Saisissez EFFACER/ }).fill("EFFACER");
  await lancer.click();
  await expect(page).toHaveURL(new RegExp(`#/appareils/${appareil.id}/suivi$`));
  expect(serveur.base((b) => b.prepare("SELECT status FROM actions WHERE machine_id=? ORDER BY id DESC").get(appareil.id))).toMatchObject({ status: "pending" });
});

test("la recette d’un modèle se pose sur les disques de l’appareil", async ({ page, serveur }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await choisirDebian(page, (await preparer(serveur)).id);
  await page.getByRole("button", { name: /^Debian 13 · Partitionnement/ }).click();
  await expect(page.getByRole("combobox", { name: "Partir de" })).toHaveText(/^Debian 13 · Partitionnement/);
  const disque = page.getByRole("combobox", { name: "Disque 1 de la recette" });
  await disque.click();
  await page.getByRole("option", { name: /\/dev\/sda/ }).click();
  await expect(disque).toHaveText(/\/dev\/sda/);
  await sansDebordement(page);
});

test("les réglages de l’installation tiennent à 320 px", async ({ page, serveur }) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await partitionner(page, await preparer(serveur));
  await page.getByRole("button", { name: "Continuer" }).click();
  await expect(page.getByRole("heading", { name: "Comment s’appellera-t-il ?" })).toBeFocused();
  await sansDebordement(page);
});

test("le réseau se règle carte par carte", async ({ page, serveur }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await partitionner(page, await preparer(serveur));
  await page.getByRole("button", { name: "Continuer" }).click();
  await page.getByRole("button", { name: /^Réglages du réseau/ }).click();
  await page.getByRole("combobox", { name: "Réseau de cette installation" }).click();
  await page.getByRole("option", { name: "Régler carte par carte" }).click();
  await page.getByRole("combobox", { name: "Adresse IPv4" }).first().click();
  await page.getByRole("option", { name: "Adresse fixe" }).click();
  await expect(page.getByLabel("Préfixe").first()).toHaveValue("24");
  await sansDebordement(page);
});

test("Kickstart propose le partitionnement pris en charge puis demande l’accord pour les deux disques", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const api = `**/admin/api/devices/${id}`;
  await page.route(`${api}/install-options`, async (route) => {
    const response = await route.fetch();
    const options = await response.json();
    await route.fulfill({ response, json: {
      ...options, linux: { ...options.linux, images: [{ id: "almalinux-10", family: "almalinux", version: "10" }], models: [] },
    } });
  });
  const targets = [
    { path: "/dev/nvme0n1", serial: "DEMO-01", size_mb: 512000 },
    { path: "/dev/sda", serial: "DEMO-02", size_mb: 256000 },
  ];
  await page.route(`${api}/partition-review`, async (route) => {
    const body = route.request().postDataJSON();
    expect(body).toMatchObject({ system: "almalinux", login: "admin" });
    expect(body).not.toHaveProperty("password");
    expect(body).not.toHaveProperty("wipe_disk_0");
    const recipe = JSON.parse(body.partition_recipe);
    expect(recipe.target_disks).toHaveLength(2);
    expect(recipe.raid_arrays.map((r: { level: number }) => r.level)).toEqual([1, 1]);
    await route.fulfill({ json: {
      fingerprint: "verification-raid", version: "10", series: "almalinux", architecture: "amd64",
      hostname: body.hostname, account: body.login, partitions: ["md0 · RAID 1", "md1 · RAID 1"],
      targets, preserved: [], bootloader: "/dev/nvme0n1", erase: [], network: ["Automatique (DHCP)"],
      network_notes: [], password_required: true, root_password_required: false, playbook: null, ansible_source: null,
    } });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await ouvrir(page, `/appareils/${id}/installer`, TITRE);
  await page.getByRole("button", { name: /^AlmaLinux 10/ }).click();
  await page.getByRole("button", { name: "Partitionner à la main" }).click();
  await expect(page.getByText("Effacer avant d’installer", { exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: "Ajouter une partition" }).first().click();
  await page.getByRole("combobox", { name: "Usage" }).click();
  await expect(page.getByRole("option", { name: "Fichiers (XFS)" })).toBeVisible();
  await expect(page.getByRole("option", { name: /BIOS|btrfs/ })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Repartir d’un exemple" }).click();
  await page.getByRole("menuitem", { name: "Deux disques en RAID 1 avec LVM" }).click();
  await sansDebordement(page);
  await page.getByRole("button", { name: "Continuer" }).click();
  for (const libelle of ["Mot de passe", "Le même mot de passe"]) await saisirSecret(page, libelle, "phrase-de-demo");
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
  await expect(page.getByText("Ces disques seront entièrement effacés")).toBeVisible();
  const lancer = page.getByRole("button", { name: "Effacer et installer" });
  await expect(lancer).toBeDisabled();
  await page.getByRole("checkbox", { name: /contenu de \/dev\/nvme0n1, \/dev\/sda sera perdu/ }).check();
  await expect(lancer).toBeEnabled();
  await sansDebordement(page);
});
