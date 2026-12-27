// SPDX-License-Identifier: LGPL-3.0-only
/** L’accueil juste après l’assistant. L’essai écrit dans la base ce que le service de traitement y écrirait. */
import type { DatabaseSync } from "node:sqlite";
import { expect, testNeuf, type Page, type Serveur } from "./outils/essai.ts";
import { ouvrir, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { choisirReseau, creerCompte, terminer } from "./outils/premier-demarrage.ts";

const PREPARATION = "Bientôt votre premier appareil";

const test = testNeuf.extend<{ arrivee: Page }>({
  arrivee: async ({ page }, use) => {
    await creerCompte(page);
    await choisirReseau(page, { role: "console" });
    await terminer(page);
    await use(page);
  },
});

const reseauEnAttente = (neuf: Serveur, agir: (b: DatabaseSync) => void) =>
  neuf.base((b) => {
    b.exec("INSERT INTO settings(key,value) VALUES('rust_wizard_pending_activation','{}') ON CONFLICT(key) DO UPDATE SET value='{}'");
    agir(b);
  });
const tache = (b: DatabaseSync, id: number, type: string, statut: string, avancement = 0) =>
  b.prepare("INSERT OR REPLACE INTO init_jobs(id,job_type,status,progress_percent) VALUES(?,?,?,?)").run(id, type, statut, avancement);

test("sans démarrage par le réseau, la console s’ouvre sur la suite à donner", async ({ arrivee }) => {
  await verifierOuverture(arrivee, "/", "La console est à vous");
  await arrivee.getByRole("link", { name: "Activer…" }).click();
  await expect(arrivee).toHaveURL(/#\/reglages\/demarrage-reseau$/);
});

test("le téléchargement d’Alpine se suit, puis l’activation", async ({ arrivee, neuf }) => {
  reseauEnAttente(neuf, (b) => tache(b, 7, "bootstrap:prepare_alpine_service", "running", 42));
  await verifierOuverture(arrivee, "/", PREPARATION);
  await expect(arrivee.getByText("42 %")).toBeVisible();
  await expect(arrivee.getByText("Démarrage par le réseau en préparation")).toBeVisible();
  neuf.base((b) => tache(b, 7, "bootstrap:prepare_alpine_service", "success", 100));
  // Sans recharger : la page relit le serveur.
  await expect(arrivee.getByText("Alpine Linux est prêt. Le réseau s’active.")).toBeVisible({ timeout: 15_000 });
});

test("un téléchargement en échec mène à l’opération à relancer", async ({ arrivee, neuf }) => {
  reseauEnAttente(neuf, (b) => tache(b, 7, "bootstrap:prepare_alpine_service", "failed"));
  await ouvrir(arrivee, "/", PREPARATION);
  await expect(arrivee.getByRole("heading", { name: "Alpine Linux n’a pas pu être téléchargé" })).toBeVisible();
  await arrivee.getByRole("link", { name: "Voir le téléchargement" }).click();
  await expect(arrivee).toHaveURL(/#\/activite\/serveur\/7$/);
});

test("chaque arrêt du clavier se voit", async ({ arrivee }) => {
  await ouvrir(arrivee, "/", "La console est à vous");
  await arrivee.locator("#contenu").focus();
  await parcourirAuClavier(arrivee, [/^Démarrage par le réseau/, "Activer…"]);
});
