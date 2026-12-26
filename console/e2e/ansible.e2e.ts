// SPDX-License-Identifier: LGPL-3.0-only
/** Ansible : les réglages du module, et les commandes sur la fiche d’un appareil. */
import { randomBytes } from "node:crypto";
import { expect, test, type Page } from "./outils/essai.ts";
import { champSecret, ouvrir, sansDebordement } from "./outils/controles.ts";
import { colle } from "./outils/presse-papiers.ts";
import { LECTURE_TROP_TOT, dossierInstalle, ouvrirSection } from "./outils/reglages.ts";
import { jouer, modifierReponse } from "./outils/reponses.ts";

interface Vue {
  module: { workdir: string };
  approval: unknown;
}
const REGLAGES = "/admin/api/settings/ansible";
const ouvrirAnsible = (page: Page) => ouvrirSection(page, "ansible");

test.beforeEach(({ surveillance }) => surveillance.tolerer(LECTURE_TROP_TOT));

test("tout déplié, le module tient à 320 px en clair et en sombre", async ({ page }) => {
  await dossierInstalle(page);
  await page.setViewportSize({ width: 320, height: 720 });
  const ansible = await ouvrirAnsible(page);
  for (const partie of ["Profil PXE (facultatif)", "Publication sur GitHub (facultative)", "Redéploiement automatique (facultatif)"]) {
    const bouton = ansible.getByRole("button", { name: partie });
    if ((await bouton.getAttribute("aria-expanded")) !== "true") await bouton.press("Enter");
    await expect(bouton).toHaveAttribute("aria-expanded", "true");
  }
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await sansDebordement(page);
  }
});

test("un long dossier de playbooks tient à 320 px", async ({ page }) => {
  test.fail(true, "Défaut de la PR 416 : le dossier des playbooks ne va pas à la ligne et sort de l’écran.");
  await modifierReponse<Vue>(page, REGLAGES, (r) => ({ ...r, module: { ...r.module, workdir: "/srv/atelier/configurations/pxe-tools/ansible/espace-de-travail" } }));
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrirAnsible(page);
  await sansDebordement(page);
});

test("le dépôt Git : une adresse refusée s’explique sous son champ, une bonne est gardée", async ({ page, serveur, surveillance }) => {
  surveillance.tolerer(/status of 4\d\d.*\/settings\/ansible\/git/);
  const ansible = await ouvrirAnsible(page);
  const depot = ansible.getByLabel("Adresse du dépôt (facultatif)");
  const enregistrer = ansible.getByRole("button", { name: "Enregistrer le dépôt" });
  await expect(enregistrer).toBeDisabled();
  await depot.fill("pas une adresse");
  await enregistrer.click();
  await expect(depot).toHaveAttribute("aria-invalid", "true");
  const adresse = `https://git.example.test/${randomBytes(3).toString("hex")}.git`;
  await depot.fill(adresse);
  await enregistrer.click();
  await expect(page.getByText("Réglage enregistré")).toBeVisible();
  await expect(enregistrer).toBeDisabled();
  expect(((await (await serveur.api.get(REGLAGES)).json()) as { git: { repo_url: string } }).git.repo_url).toBe(adresse);
});

test("le secret du webhook s’affiche une fois, se copie, et ne revient pas après un rechargement", async ({ page, browserName }) => {
  if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
  const ansible = await ouvrirAnsible(page);
  const partie = ansible.getByRole("button", { name: "Redéploiement automatique (facultatif)" });
  if ((await partie.getAttribute("aria-expanded")) !== "true") await partie.click();
  await ansible.getByRole("button", { name: "Générer un secret" }).click();
  // Le formulaire se redessine une fois le secret enregistré.
  await expect(ansible.getByText("Un secret est enregistré. Laissez vide pour le garder.")).toBeVisible();
  const annonce = ansible.getByRole("status").filter({ hasText: "Nouveau secret, affiché cette seule fois" });
  const copier = annonce.getByRole("button", { name: /^Copier/ });
  const secret = (await copier.textContent())?.trim() ?? "";
  expect(secret.length).toBeGreaterThan(20);
  await copier.click();
  await expect(annonce.getByRole("button", { name: "Copié", exact: true })).toBeVisible();
  expect(await colle(page)).toBe(secret);
  await page.reload();
  await expect(ansible.getByText("Un secret est enregistré. Laissez vide pour le garder.")).toBeVisible();
  await expect(page.getByText(secret)).toHaveCount(0);
});

test("les sources à approuver se relisent à 320 px, puis s’approuvent une par une", async ({ page }) => {
  const digest = "a".repeat(64);
  await modifierReponse<Vue>(page, REGLAGES, (r) => ({
    ...r, module: { ...r.module, workdir: "/var/lib/pxe-tools-ansible/workspace" },
    approval: { candidate: {
      revision: "b".repeat(40), files: [{ path: "playbooks/atelier-principal-avec-un-nom-long.yml", sha256: "c".repeat(64) }],
      playbooks: [
        { name: "atelier", digest, approved: false, changes: { added: ["roles/essai/tasks/main.yml"], modified: ["playbooks/atelier.yml"], removed: [] } },
        { name: "base", digest: "d".repeat(64), approved: true, changes: null },
      ],
    } },
  }));
  const demandes = await jouer(page, "POST", `${REGLAGES}/approve`, {});
  await page.setViewportSize({ width: 320, height: 720 });
  const ansible = await ouvrirAnsible(page);
  await expect(ansible.getByText("Approuvé", { exact: true })).toBeVisible();
  await expect(ansible.getByText("roles/essai/tasks/main.yml")).toBeVisible();
  await sansDebordement(page);
  await ansible.getByRole("button", { name: "Approuver" }).click();
  await expect(page.getByText("Sources approuvées")).toBeVisible();
  expect(demandes.map((d) => JSON.parse(d) as object)).toEqual([{ playbook: "atelier", digest }]);
});

test("le mot de passe du coffre part au serveur et quitte le champ", async ({ page }) => {
  const demandes = await jouer(page, "POST", `${REGLAGES}/vault`, {});
  const ansible = await ouvrirAnsible(page);
  const champ = champSecret(ansible, "Mot de passe du coffre");
  await champ.fill("coffre-d-essai");
  await ansible.getByRole("button", { name: "Déverrouiller" }).click();
  await expect(page.getByText("Mot de passe transmis")).toBeVisible();
  await expect(champ).toHaveValue("");
  expect(demandes).toHaveLength(1);
});

test("depuis la fiche, « Synchroniser le dépôt » demande une tâche et l’annonce", async ({ page }) => {
  const demandes = await jouer(page, "POST", "/admin/api/devices/1/ansible/pull", { job_id: "1" });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/appareils/1/reglages", "atelier-01");
  await expect(page.getByRole("heading", { name: "Configuration automatique (Ansible)" })).toBeVisible();
  await sansDebordement(page);
  await page.getByRole("button", { name: "Synchroniser le dépôt" }).click();
  await expect(page.getByText("Synchronisation demandée")).toBeVisible();
  expect(demandes).toHaveLength(1);
});
