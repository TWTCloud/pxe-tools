// SPDX-License-Identifier: AGPL-3.0-only
/** Ansible : les réglages du module, et les commandes sur la fiche d’un appareil. */
import { randomBytes } from "node:crypto";
import { expect, test, type Page } from "./outils/essai.ts";
import { champSecret, ouvreEtFermeAuClavier, ouvrir, sansDebordement } from "./outils/controles.ts";
import { colle } from "./outils/presse-papiers.ts";
import { dossierInstalle, ouvrirSection } from "./outils/reglages.ts";
import { jouer, modifierReponse } from "./outils/reponses.ts";

interface Vue {
  module: { workdir: string };
  approval: unknown;
}
const REGLAGES = "/admin/api/settings/ansible";
const ouvrirAnsible = (page: Page) => ouvrirSection(page, "ansible");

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

test("à 320 px, le clavier permet de relire, annuler et approuver les variables à jour", async ({ browserName, page, serveur, surveillance }) => {
  surveillance.tolerer(/status of 409/);
  // Kumo ajuste la hauteur de la notification pendant sa mesure. WebKit la termine à l’image suivante et la relecture reste utilisable.
  if (browserName === "webkit") surveillance.tolerer(/^exception : ResizeObserver loop completed with undelivered notifications\.$/);
  const nom = `Variables ${randomBytes(3).toString("hex")}`;
  const ancien = JSON.stringify({ site: `démo<${"a".repeat(90)}>` });
  const nouveau = JSON.stringify({ site: nom });
  const cle = "ansible_approved_sources";
  const precedent = serveur.base((b) => b.prepare("SELECT value FROM settings WHERE key=?").get(cle)?.value as string | undefined);
  const activer = (valeur: string) => serveur.base((b) => b.prepare("INSERT OR REPLACE INTO settings(key,value) VALUES (?,?)").run(cle, valeur));
  const id = serveur.base((b) => b.prepare(
    "INSERT INTO presets(name,distro,admin_user_login,ansible_role,ansible_extra_vars) VALUES (?,'debian','technique','atelier',?)",
  ).run(nom, ancien).lastInsertRowid);
  const demandes: unknown[] = [];
  page.on("request", (r) => {
    if (r.method() === "POST" && new URL(r.url()).pathname === `${REGLAGES}/approve-variables`) demandes.push(r.postDataJSON());
  });
  try {
    await dossierInstalle(page);
    await page.setViewportSize({ width: 320, height: 720 });
    activer("off");
    const ansible = await ouvrirAnsible(page);
    await expect(ansible.getByRole("button", { name: "Enregistrer le dépôt" })).toBeVisible();
    const titre = ansible.getByRole("heading", { name: "Variables supplémentaires" });
    await expect(titre).toHaveCount(0);

    activer("on");
    await page.reload();
    await expect(titre).toBeVisible();
    await expect(ansible.getByText(`modèle ${nom}`, { exact: false })).toBeVisible();
    const contenu = String.raw`d\u{e9}mo<${"a".repeat(90)}>`;
    await expect(ansible.locator("pre")).toContainText(contenu);
    await sansDebordement(page);
    const bouton = ansible.getByRole("button", { name: "Approuver ces variables" });
    const confirmation = page.getByRole("alertdialog", { name: "Approuver ces variables ?" });
    await ouvreEtFermeAuClavier(page, bouton, confirmation);
    expect(demandes).toEqual([]);

    const confirmer = async (texte: string) => {
      await bouton.press("Enter");
      await expect(confirmation.locator("pre")).toContainText(texte);
      await expect(confirmation.getByText(`modèle ${nom}`, { exact: false })).toBeVisible();
      await sansDebordement(page);
      const valider = confirmation.getByRole("button", { name: "Approuver", exact: true });
      await confirmation.getByRole("button", { name: "Annuler" }).focus();
      await page.keyboard.press("Tab");
      await expect(valider).toBeFocused();
      await page.keyboard.press("Enter");
    };

    serveur.base((b) => b.prepare("UPDATE presets SET ansible_extra_vars=? WHERE id=?").run(nouveau, id));
    await confirmer(contenu);
    await expect(page.getByText("Les variables ont changé. Relisez-les avant de les approuver.")).toBeVisible();
    await expect(ansible.locator("pre")).toContainText(nom);
    const [ancienneDemande] = demandes;
    expect(ancienneDemande).toEqual({ digest: expect.stringMatching(/^[a-f0-9]{64}$/) });

    await confirmer(nom);
    await expect(ansible.getByText("Variables approuvées", { exact: true })).toBeVisible();
    await expect(bouton).toHaveCount(0);
    expect(demandes).toHaveLength(2);
    expect(demandes[1]).toEqual({ digest: expect.stringMatching(/^[a-f0-9]{64}$/) });
    expect(demandes[1]).not.toEqual(ancienneDemande);
  } finally {
    serveur.base((b) => {
      b.prepare("DELETE FROM presets WHERE id=?").run(id);
      b.prepare("DELETE FROM settings WHERE key LIKE 'ansible_approved_variables:%' AND value=?").run(nouveau);
      if (precedent === undefined) b.prepare("DELETE FROM settings WHERE key=?").run(cle);
    });
    if (precedent !== undefined) activer(precedent);
  }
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
