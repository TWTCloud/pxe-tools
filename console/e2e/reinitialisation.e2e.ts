// SPDX-License-Identifier: AGPL-3.0-only
/** L’attente d’une réinitialisation. L’essai écrit dans la base l’avancement que le service de traitement y écrirait. */
import { expect, testNeuf as test, type Page, type Serveur } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";

const EN_COURS = "TWT Deploy se réinitialise";
const INTERROMPUE = "La réinitialisation s’est interrompue";
const CODE = "Entrez le code de configuration";

const titre = (page: Page) => page.getByRole("heading", { level: 2 });

/** L’état d’un serveur que la réinitialisation vient de vider : une base neuve, aucun compte, et le nettoyage à faire. */
function reinitialiser(neuf: Serveur, statut: string) {
  neuf.base((b) => {
    b.exec("INSERT INTO settings(key,value) VALUES('db_init_done','1') ON CONFLICT(key) DO UPDATE SET value='1'");
    b.prepare("INSERT OR REPLACE INTO init_jobs(id,job_type,status) VALUES(900,'system:factory_reset_wipe',?)").run(statut);
  });
}

test("l’attente se suit jusqu’au nouveau premier démarrage", async ({ page, neuf, surveillance }) => {
  surveillance.tolerer(/Failed to load resource|ERR_FAILED|NetworkError|due to access control checks/);
  reinitialiser(neuf, "running");
  await verifierOuverture(page, "/init", EN_COURS, ouvrirEntree);
  // Toute autre adresse de l’assistant y ramène.
  await ouvrirEntree(page, "/init/code", EN_COURS);
  await expect(page).toHaveURL(/\/init$/);
  await expect(page.getByRole("status")).toContainText("efface les fichiers de démarrage");
  await page.route("**/init/reset-status", (r) => r.abort());
  await expect(page.getByRole("status")).toContainText("Cette page se reconnecte seule.");
  reinitialiser(neuf, "success");
  await page.unroute("**/init/reset-status");
  await expect(titre(page)).toHaveText(CODE);
  await expect(page).toHaveURL(/\/init\/code$/);
});

test("une réinitialisation interrompue laisse reprendre la configuration", async ({ page, neuf }) => {
  reinitialiser(neuf, "failed");
  await verifierOuverture(page, "/init", INTERROMPUE, ouvrirEntree);
  await parcourirAuClavier(page, ["Reprendre la configuration"]);
  await page.keyboard.press("Enter");
  await expect(titre(page)).toHaveText(CODE);
});

test("tant que le réseau est actif, la configuration attend", async ({ page, neuf }) => {
  reinitialiser(neuf, "failed");
  // Sur la machine d’essai, le démarrage par le réseau ne s’active pas.
  await page.route("**/init/reset-status", (r) => r.fulfill({ json: { state: "failed", network_active: true } }));
  await ouvrirEntree(page, "/init", INTERROMPUE);
  await expect(page.getByRole("link", { name: "Reprendre la configuration" })).toHaveCount(0);
  await page.unroute("**/init/reset-status");
  await page.getByRole("button", { name: "Vérifier de nouveau" }).click();
  await expect(page.getByRole("link", { name: "Reprendre la configuration" })).toBeVisible();
});

test("sans réinitialisation, l’adresse mène au code", async ({ page }) => {
  await ouvrirEntree(page, "/init", CODE);
});
