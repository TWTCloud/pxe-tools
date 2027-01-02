// SPDX-License-Identifier: AGPL-3.0-only
import type { ApplicationServeur, ApplicationsInstallees, DetailApplication, Moi } from "../src/api/types.ts";
import { ouvrir, sansDebordement, verifierOuverture } from "./outils/controles.ts";
import { expect, test } from "./outils/essai.ts";
import { jouer, modifierReponse } from "./outils/reponses.ts";

const SAUVEGARDE = "2026-12-27T15:00:00Z";
const catalogue = { read_at: "2026-12-30T08:00:00Z", refused_at: null };
const app: DetailApplication = {
  id: 81, name: "Nextcloud", application: "nextcloud", version: "33.0.12", address: "https://fichiers.exemple.test",
  status: "success", operation: "install", step: "controle", step_status: "ok", reason: null, last_backup: "/var/lib/pxe-tools-applications/backups/exemple.tar",
  last_backup_at: SAUVEGARDE, target_version: null, kept: false, steps: [], ended_at: "2026-12-20T10:00:00Z",
  host: { kind: "devices", id: "6", name: "atelier-06" },
  available: { version: "34.0.7", published_at: "2026-12-10", notes: { fr: ["Corrections des partages"], en: ["Fixes for shares"] }, changes_data: true },
  ready: true, release: { published_at: "2026-11-20", digest: `sha256:${"a1b2c3d4".repeat(8)}` }, previous: [], history: [], catalogue,
};
const echec: Partial<DetailApplication> = {
  operation: "update", status: "failed", target_version: "34.0.7", step: "retour", reason: "L’application n’a pas répondu au contrôle.",
  steps: [["application", "sauvegardee", 1_798_000_000], ["application", "demarree", 1_798_000_060], ["controle", "echec", 1_798_000_120], ["retour", "en_cours", 1_798_000_121], ["retour", "ok", 1_798_000_180]],
};
const FICHE = "/admin/api/application-installs/81";
const TITRE = "Nextcloud";

test("la liste du serveur montre la version et l’état de chaque installation", async ({ page, serveur }) => {
  const id = serveur.base((b) => Number(b.prepare(
    "INSERT INTO application_installs(machine_id,machine_action_id,application,version,settings_json,facade_json,address,status) "
      + "VALUES(6,6,'umami','3.5.0','{}','{}','https://mesure.exemple.test','success')",
  ).run().lastInsertRowid));
  await ouvrir(page, "/applications", "Applications");
  const ligne = page.getByRole("row", { name: /atelier-06/ });
  await expect(ligne.getByText("3.5.0")).toBeVisible();
  await expect(ligne.getByText("À jour")).toBeVisible();
  await ligne.getByRole("link").click();
  await expect(page).toHaveURL(new RegExp(`#/applications/${id}$`));
  await expect(page.getByRole("link", { name: "Ouvrir l’application" })).toHaveAttribute("href", "https://mesure.exemple.test");
  await page.getByRole("button", { name: "Rester sur la 3.5.0" }).click();
  await expect(page.getByText("Cette application reste sur la 3.5.0")).toBeVisible();
  await page.getByRole("button", { name: "Annuler" }).click();
  await expect(page.getByText("Cette application reste sur la 3.5.0")).toBeHidden();
  await expect(page.getByText("Version 3.5.0 libérée")).toBeVisible();
});

test("la liste trie ce qui demande une action, se filtre et tient sur un téléphone", async ({ page }) => {
  const item = (id: number, name: string, plus: Partial<ApplicationServeur>): ApplicationServeur => ({ ...app, id, name, available: null, ...plus });
  const reponse: ApplicationsInstallees = { catalogue: { ...catalogue, refused_at: "2026-12-31T08:00:00Z" }, items: [
    item(1, "Umami", {}), item(2, "Nextcloud", { available: app.available }), item(3, "Gitea", { ...echec }),
    item(4, "GLPI", { status: "running", operation: "update", target_version: "11.0.8", steps: [["application", "sauvegardee", null]] }),
    item(5, "WordPress", { kept: true, available: app.available }),
    item(6, "Dolibarr", { ...echec, steps: [["controle", "echec", null], ["retour", "echec", null]] }),
  ] };
  await jouer(page, "GET", "/admin/api/application-installs", reponse);
  await verifierOuverture(page, "/applications", "Applications");
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(page.getByText("Le nouveau catalogue a été refusé")).toBeVisible();
  await expect(page.getByRole("row").getByRole("link")).toHaveText([/^Dolibarr/, /^Gitea/, /^GLPI/, /^Nextcloud/, /^WordPress/, /^Umami/]);
  await expect(page.getByRole("table").getByText("Échec, ancienne version remise")).toBeVisible();
  await expect(page.getByRole("table").getByText("Étape 2 sur 4 : installation")).toBeVisible();
  await page.getByRole("combobox", { name: "État" }).click();
  await page.getByRole("option", { name: "À traiter" }).click();
  await expect(page.getByText("2 sur 6 installations")).toBeVisible();
  await page.getByRole("textbox", { name: "Rechercher une application ou un serveur" }).fill("dolí");
  await expect(page.getByText("1 sur 6 installations")).toBeVisible();
});

test("sans application, la liste dit où en installer une", async ({ page }) => {
  await jouer(page, "GET", "/admin/api/application-installs", { items: [], catalogue });
  await ouvrir(page, "/applications", "Applications");
  await expect(page.getByRole("heading", { name: "Aucune application installée" })).toBeVisible();
});

test("une nouvelle version se lit, puis se lance après confirmation", async ({ page }) => {
  await jouer(page, "GET", FICHE, app);
  await verifierOuverture(page, "/applications/81", TITRE);
  await expect(page.getByText("Corrections des partages")).toBeVisible();
  await expect(page.getByText("Modifie la base de données")).toBeVisible();
  await expect(page.getByText("Une fois l’application rouverte, revenir à la 33.0.12 demandera de restaurer la sauvegarde.")).toBeVisible();
  const demandes = await jouer(page, "POST", `${FICHE}/update`, {});
  await page.getByRole("button", { name: "Mettre à jour maintenant" }).click();
  const dialogue = page.getByRole("alertdialog", { name: "Mettre à jour vers la 34.0.7 ?" });
  expect(demandes).toEqual([]);
  await dialogue.getByRole("button", { name: "Mettre à jour", exact: true }).click();
  await expect(dialogue).toBeHidden();
  expect(demandes.map((d) => JSON.parse(d))).toEqual([{ version: "34.0.7" }]);
});

test("les étapes se suivent en direct, puis l’échec dit que l’ancienne version est remise", async ({ page }) => {
  let fiche: DetailApplication = { ...app, operation: "update", status: "running", target_version: "34.0.7", steps: [["application", "sauvegardee", 1_798_000_000]] };
  await page.route(`**${FICHE}`, (route) => route.fulfill({ json: fiche }));
  await ouvrir(page, "/applications/81", TITRE);
  const etapes = page.getByRole("list", { name: "Étapes" });
  await expect(etapes.locator("[aria-current=step]")).toContainText("Installation");
  await expect(page.getByRole("button", { name: "Ouvrir l’application" })).toBeDisabled();
  fiche = { ...fiche, steps: [...fiche.steps, ["application", "demarree", 1_798_000_060]] };
  await expect(etapes.locator("[aria-current=step]")).toContainText("Contrôle");
  fiche = { ...app, ...echec, history: [{ id: 2, operation: "update", status: "failed", from_version: "33.0.12", to_version: "34.0.7", recovery: "ok", actor: "admin", started_at: null, ended_at: SAUVEGARDE }] };
  await expect(page.getByText("La 33.0.12 et ses données ont été remises, sans perte : l’adresse était fermée. La 34.0.7 ne sera pas réinstallée seule.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Réessayer" })).toBeEnabled();
  await expect(page.getByText("L’état précédent a été remis, sans perte.")).toBeVisible();
  await page.getByRole("button", { name: "Voir le journal" }).click();
  const journal = page.getByRole("dialog", { name: "Journal de l’opération" });
  await expect(journal.getByText("L’application n’a pas répondu au contrôle.")).toBeVisible();
  await expect(journal.getByRole("listitem")).toHaveCount(5);
  await page.setViewportSize({ width: 320, height: 720 });
  await sansDebordement(page);
});

test("une application arrêtée se remet en service depuis sa fiche", async ({ page }) => {
  await jouer(page, "GET", FICHE, { ...app, ...echec, steps: [["controle", "echec", null], ["retour", "echec", null]] });
  await ouvrir(page, "/applications/81", TITRE);
  await expect(page.getByText("Nextcloud est arrêté sur atelier-06")).toBeVisible();
  const demandes = await jouer(page, "POST", `${FICHE}/recover`, {});
  await page.getByRole("button", { name: "Restaurer la sauvegarde" }).click();
  await page.getByRole("button", { name: "Remettre en service" }).click();
  await expect.poll(() => demandes.length).toBe(1);
});

test("revenir à une version dit si les données sont gardées, et fait confirmer leur perte", async ({ page, browserName, surveillance }) => {
  // Kumo mesure la notification qui apparaît à la fermeture de la fenêtre ; WebKit termine cette mesure à l’image suivante.
  if (browserName === "webkit") surveillance.tolerer(/^exception : ResizeObserver loop completed with undelivered notifications\.$/);
  await jouer(page, "GET", FICHE, { ...app, version: "34.0.7", available: null, previous: [
    { version: "34.0.6", backup_at: SAUVEGARDE, keeps_data: true }, { version: "33.0.12", backup_at: SAUVEGARDE, keeps_data: false },
  ] });
  const demandes = await jouer(page, "POST", `${FICHE}/rollback`, {});
  const revenir = async () => {
    await page.getByRole("button", { name: "Actions" }).click();
    await page.getByRole("menuitem", { name: "Revenir à une version précédente…" }).click();
  };
  await ouvrir(page, "/applications/81", TITRE);
  await revenir();
  await expect(page.getByText("Les données sont conservées. L’application est coupée une à deux minutes.")).toBeVisible();
  await page.getByRole("button", { name: "Revenir à la 34.0.6" }).click();
  await expect.poll(() => demandes.map((d) => JSON.parse(d))).toEqual([{ version: "34.0.6" }]);
  await revenir();
  await page.getByRole("radio", { name: "33.0.12" }).click();
  await expect(page.getByText(/^Les données reçues depuis .+ seront perdues$/)).toBeVisible();
  const perdre = page.getByRole("button", { name: "Restaurer l’ancienne version" });
  await expect(perdre).toBeDisabled();
  await page.setViewportSize({ width: 320, height: 720 });
  await sansDebordement(page);
  await page.getByRole("alertdialog").getByRole("textbox").fill("nextcloud");
  await perdre.click();
  await expect.poll(() => demandes.length).toBe(2);
  expect(JSON.parse(demandes[1]!)).toEqual({ version: "33.0.12", confirm: "nextcloud" });
});

test("un compte en lecture voit les actions grisées", async ({ page }) => {
  await modifierReponse<Moi>(page, "/admin/api/me", (moi) => ({ ...moi, permissions: moi.permissions.filter((droit) => droit !== "applications.write") }));
  await jouer(page, "GET", FICHE, app);
  await ouvrir(page, "/applications/81", TITRE);
  for (const nom of ["Actions", "Mettre à jour maintenant", "Rester sur la 33.0.12"]) await expect(page.getByRole("button", { name: nom })).toBeDisabled();
});
