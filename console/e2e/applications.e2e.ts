// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import type { ApplicationCatalogue, ApplicationInstallee, Moi, OptionsInstallation } from "../src/api/types.ts";
import { preparer } from "./outils/appareils.ts";
import { ouvrir, saisirSecret, sansDebordement } from "./outils/controles.ts";
import { expect, surveiller, test, type Page } from "./outils/essai.ts";
import { colle } from "./outils/presse-papiers.ts";
import { NOM_NON_LOCAL, ouvrirRelais } from "./outils/relais.ts";
import { jouer, modifierReponse } from "./outils/reponses.ts";

const catalogue = ["nextcloud", "dolibarr", "docuseal"].map((id) =>
  JSON.parse(readFileSync(new URL(`../../modules/applications/catalogue/${id}/application.json`, import.meta.url), "utf8")) as ApplicationCatalogue);
const app: ApplicationInstallee = {
  id: 81, name: "Nextcloud", application: "nextcloud", version: "33.0.12", address: "https://fichiers.exemple.test",
  status: "success", operation: "install", step: "controle", step_status: "ok", reason: null,
  last_backup: "/var/lib/pxe-tools-applications/backups/exemple.tar", last_backup_at: "2026-12-27T15:00:00Z",
  initial_access_available: true,
};

test("l’assistant propose une étape facultative et transmet les champs de l’application", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const api = `/admin/api/devices/${id}`;
  await modifierReponse<OptionsInstallation>(page, `${api}/install-options`, (options) => ({ ...options, applications: catalogue }));
  const demandes = await jouer(page, "POST", `${api}/install/debian`, { action_id: "99" });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, `/appareils/${id}/installer`, "Installer un système");
  await page.getByRole("button", { name: /^Debian 13\.7\.0/ }).press("Enter");
  await page.getByRole("button", { name: /nvme0n1/ }).press("Enter");
  await page.getByRole("combobox", { name: "Modèle d’installation" }).press("Enter");
  await page.getByRole("option", { name: /^Debian 13 · Standard/ }).press("Enter");
  await page.getByRole("button", { name: "Continuer" }).press("Enter");
  await expect(page.getByRole("heading", { name: "Applications", exact: true })).toBeFocused();
  await expect(page.getByText("2048 Mio de mémoire et 20 Gio de disque conseillés").first()).toBeVisible();
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).press("Enter");
  await expect(page.getByRole("heading", { name: "Installer Debian 13.7.0 ?" })).toBeFocused();
  await page.getByRole("button", { name: "Retour" }).press("Enter");
  await page.getByRole("checkbox", { name: "Nextcloud" }).press("Space");
  await page.getByLabel("Nom d’hôte", { exact: true }).fill("fichiers.exemple.test");
  await page.getByLabel("Identifiant de connexion").fill("exemple");
  await page.getByLabel("Nom de la première personne").fill("Compte exemple");
  await page.getByLabel("Adresse e-mail de la première personne").fill("exemple@exemple.test");
  await page.getByLabel("Mot de passe SMTP").fill("valeur-fictive");
  await expect(page.getByLabel("Mot de passe SMTP")).toHaveAttribute("type", "password");
  await page.getByRole("checkbox", { name: "Agenda" }).press("Space");
  await sansDebordement(page);
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).press("Enter");
  await expect(page.getByRole("definition").filter({ hasText: /^Nextcloud$/ })).toBeVisible();
  await page.getByRole("checkbox", { name: /^J’ai compris que/ }).press("Space");
  await page.getByRole("button", { name: "Effacer le disque et installer" }).press("Enter");
  await expect(page).toHaveURL(new RegExp(`#/appareils/${id}$`));
  expect(JSON.parse(demandes[0]!)).toMatchObject({ applications: [
    { application: "nextcloud", settings: { hostname: "fichiers.exemple.test", calendar: true, smtp_password: "valeur-fictive" } },
  ] });
});

test("Ubuntu propose le catalogue et Rocky Linux explique son indisponibilité", async ({ page, serveur }) => {
  const { id } = await preparer(serveur);
  const api = "/admin/api/devices/" + id;
  const raison = "Compose est absent des dépôts officiels. Vous pouvez choisir un playbook Ansible.";
  await modifierReponse<OptionsInstallation>(page, api + "/install-options", (options) => ({
    ...options,
    applications: catalogue,
    ansible: { mode: "local", playbooks: [] },
    linux: {
      images: [
        { id: "ubuntu-26.04", family: "ubuntu", version: "26.04", applications_unavailable: null },
        { id: "rocky-10", family: "rocky", version: "10", applications_unavailable: raison },
      ],
      models: [],
    },
  }));
  await ouvrir(page, "/appareils/" + id + "/installer", "Installer un système");
  await page.getByRole("button", { name: /Rocky Linux 10/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await expect(page.getByText(raison)).toBeVisible();
  await expect(page.getByRole("button", { name: "Vérifier avant d’installer" })).toBeVisible();
  await page.getByText("Avancé : configuration Ansible").click();
  await expect(page.getByRole("radio", { name: "Choisir le playbook et les variables" })).toBeVisible();

  // La même adresse ne recharge pas la page dans Chromium et Firefox.
  await page.reload();
  await page.getByRole("button", { name: /Ubuntu.*26\.04/ }).click();
  await page.getByRole("button", { name: /nvme0n1/ }).click();
  await expect(page.getByText(raison)).toHaveCount(0);
  const demandes = await jouer(page, "POST", api + "/install/linux", { action_id: "99" });
  await saisirSecret(page, "Mot de passe", "test-de-console");
  await saisirSecret(page, "Le même mot de passe", "test-de-console");
  await page.getByRole("button", { name: "Continuer" }).click();
  await page.getByRole("checkbox", { name: "Nextcloud" }).check();
  await page.getByLabel("Nom d’hôte", { exact: true }).fill("fichiers.exemple.test");
  await page.getByLabel("Identifiant de connexion").fill("exemple");
  await page.getByLabel("Nom de la première personne").fill("Compte exemple");
  await page.getByLabel("Adresse e-mail de la première personne").fill("exemple@exemple.test");
  await page.getByRole("button", { name: "Vérifier avant d’installer" }).click();
  await page.getByRole("checkbox", { name: /^J’ai compris que/ }).check();
  await page.getByRole("button", { name: "Effacer le disque et installer" }).click();
  await expect.poll(() => demandes.map((body) => JSON.parse(body))).toMatchObject([
    { image: "ubuntu-26.04", applications: [{ application: "nextcloud" }] },
  ]);
});

test("la fiche relit l’étape après une coupure et attend le résultat avant d’annoncer la réussite", async ({ page }) => {
  let item: ApplicationInstallee = { ...app, address: null, status: "running", step: "base", step_status: "en_cours" };
  await page.route("**/admin/api/devices/6/applications", (route) => route.fulfill({ json: { items: [item], ready: true } }));
  await ouvrir(page, "/appareils/6", "atelier-06");
  const barre = page.getByRole("meter", { name: "Avancement de l’installation" });
  await expect(barre).toHaveAttribute("aria-valuenow", "20");
  await expect(page.getByRole("heading", { name: "Tout est prêt" })).toHaveCount(0);
  item = { ...item, status: "interrupted", reason: "Le worker a redémarré." };
  await page.reload();
  await expect(page.getByText("Opération interrompue")).toBeVisible();
  await expect(barre).toHaveAttribute("aria-valuenow", "20");
  item = app;
  await page.reload();
  await expect(page.getByRole("heading", { name: "Tout est prêt" })).toBeVisible();
  await expect(barre).toHaveAttribute("aria-valuenow", "100");
  await expect(page.getByRole("link", { name: "Ouvrir l’application" })).toHaveAttribute("href", app.address!);
});

test("la fiche d’un serveur existant propose la maintenance et confirme par saisie", async ({ page, browserName }) => {
  if (browserName === "chromium") await page.context().grantPermissions(["clipboard-write"]);
  await jouer(page, "GET", "/admin/api/remote-hosts", { items: [{ id: 9, name: "Serveur exemple", address: "192.0.2.9", state: "ready" }] });
  await jouer(page, "GET", "/admin/api/remote-hosts/9/applications", { items: [app], ready: true });
  await page.setViewportSize({ width: 320, height: 720 });
  await ouvrir(page, "/reglages/serveurs-existants", "Réglages");
  await expect(page.getByRole("heading", { name: "Nextcloud" })).toBeVisible();
  await expect(page.getByText("33.0.12")).toBeVisible();
  await expect(page.getByText("Dernière sauvegarde")).toBeVisible();
  await sansDebordement(page);
  for (const [command, label] of [["update", "Mettre à jour"], ["backup", "Sauvegarder"], ["reset-access", "Réinitialiser l’accès"], ["restore", "Restaurer"], ["remove", "Retirer"]] as const) {
    const demandes = await jouer(page, "POST", `/admin/api/application-installs/81/${command}`, {});
    await page.getByRole("button", { name: label, exact: true }).press("Enter");
    if (command === "restore" || command === "remove" || command === "reset-access") {
      const dialogue = page.getByRole("alertdialog", { name: `${label} Nextcloud ?` });
      const confirmer = dialogue.getByRole("button", { name: label, exact: true });
      if (command !== "reset-access") {
        await expect(confirmer).toBeDisabled();
        await dialogue.getByTitle("Copier").press("Enter");
        const champ = dialogue.getByRole("textbox");
        await expect(champ).toBeFocused();
        await page.keyboard.press("ControlOrMeta+v");
        await expect(champ).toHaveValue("nextcloud");
      }
      await confirmer.press("Enter");
      await expect(dialogue).toBeHidden();
    }
    await expect.poll(() => demandes.map((s) => JSON.parse(s))).toEqual(command === "restore" || command === "remove" ? [{ confirm: "nextcloud" }] : [{}]);
  }
});

test("un compte en lecture ne peut ni ouvrir l’accès ni demander une opération", async ({ page }) => {
  await modifierReponse<Moi>(page, "/admin/api/me", (moi) => ({
    ...moi, permissions: moi.permissions.filter((droit) => !["applications.access", "applications.write"].includes(droit)),
  }));
  await jouer(page, "GET", "/admin/api/devices/6/applications", { items: [app], ready: true });
  await ouvrir(page, "/appareils/6", "atelier-06");
  await expect(page.getByRole("heading", { name: "Nextcloud" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Afficher l’accès" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Sauvegarder", exact: true })).toHaveCount(0);
});

test("l’identifiant et le mot de passe se copient au clavier en HTTP sur le réseau local", async ({ browser, serveur }) => {
  const relais = await ouvrirRelais(serveur.origine, serveur.cookie);
  const origine = `http://${NOM_NON_LOCAL}`;
  const contexte = await browser.newContext({ baseURL: origine, proxy: { server: relais.adresse }, storageState: { cookies: [], origins: [] } });
  try {
    const page: Page = await contexte.newPage();
    const erreurs = surveiller(page, origine);
    await jouer(page, "GET", "/admin/api/devices/6/applications", { items: [app], ready: true });
    const lectures = await jouer(page, "POST", "/admin/api/application-installs/81/access", { login: "exemple", password: "acces-fictif" });
    await ouvrir(page, "/appareils/6", "atelier-06");
    expect(await page.evaluate(() => [window.isSecureContext, typeof navigator.clipboard])).toEqual([false, "undefined"]);
    await page.getByRole("button", { name: "Afficher l’accès" }).press("Enter");
    for (const [label, valeur] of [["Copier l’identifiant", "exemple"], ["Copier le mot de passe", "acces-fictif"]]) {
      await page.getByRole("button", { name: label }).press("Enter");
      expect(await colle(page)).toBe(valeur);
    }
    expect(lectures).toEqual(["{}"]);
    expect(erreurs()).toEqual([]);
  } finally {
    await contexte.close();
    relais.fermer();
  }
});
