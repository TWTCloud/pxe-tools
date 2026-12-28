// SPDX-License-Identifier: AGPL-3.0-only
/** Relier un dépôt Git. Le service de traitement ne tourne pas ici : l’essai écrit dans la base ce qu’il y écrirait. */
import { expect, testNeuf, type Page, type Serveur } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { choisirReseau, creerCompte } from "./outils/premier-demarrage.ts";

const TITRE = "Reprendre vos modèles depuis Git";
const ROUTE = "/init/git";
const DEPOT = "https://git.example.test/equipe/modeles.git";

const test = testNeuf.extend<{ pret: Page }>({
  pret: async ({ page }, use) => {
    await creerCompte(page);
    await choisirReseau(page, { role: "console" });
    await use(page);
  },
});

const verifier = (page: Page) => page.getByRole("button", { name: "Vérifier le dépôt" });
const utiliser = (page: Page) => page.getByRole("button", { name: "Utiliser ce dépôt" });

const TROUVE = { state: "ready", branches: ["essai", "main"], default_branch: "main", inspected_branch: "main", profile_state: "found", profiles: [{ name: "Atelier", path: "atelier/profil.json" }] };

/** Demande la lecture, attend qu’elle soit en file, puis en écrit le résultat. */
async function lire(page: Page, neuf: Serveur, resultat: object, depot = DEPOT) {
  await page.getByLabel("Adresse du dépôt").fill(depot);
  await verifier(page).click();
  await expect(page.getByText("Le serveur lit le dépôt…")).toBeVisible();
  const lue = () => neuf.base((b) => b.prepare("SELECT value FROM settings WHERE key='rust_wizard_git_probe'").get())?.value;
  await expect.poll(() => (JSON.parse(String(lue() ?? "{}")) as { state?: string }).state).toBe("pending");
  neuf.base((b) => b.prepare("UPDATE settings SET value=?, updated_at=CURRENT_TIMESTAMP WHERE key='rust_wizard_git_probe'").run(JSON.stringify({ ...(JSON.parse(String(lue())) as object), ...resultat })));
}

test("s’ouvre sur téléphone, en clair et en sombre", async ({ pret }) => {
  await verifierOuverture(pret, ROUTE, TITRE, ouvrirEntree);
});

test("un dépôt lu se relie, se retrouve au récapitulatif et s’importe", async ({ pret, neuf }) => {
  await ouvrirEntree(pret, "/init/done", "Vérifiez, puis appliquez");
  await pret.getByRole("button", { name: /^Options avancées/ }).click();
  await pret.getByRole("link", { name: "Relier…" }).click();
  await expect(pret).toHaveURL(/\/init\/git$/);
  await lire(pret, neuf, TROUVE);
  await expect(pret.getByText("Le dépôt répond. Profil trouvé : Atelier.")).toBeVisible();
  await utiliser(pret).click();
  await expect(pret).toHaveURL(/\/init\/done$/);
  await expect(pret.getByRole("button", { name: /modèles depuis Git$/ })).toBeVisible();
  await pret.getByRole("button", { name: "Appliquer et ouvrir la console" }).click();
  await expect(pret).toHaveURL(/\/app\/$/);
  const [travail, depot] = neuf.base((b) => [b.prepare("SELECT status FROM init_jobs WHERE job_type='preset:pull_github'").get(), b.prepare("SELECT value FROM settings WHERE key='ansible_repo_url'").get()]);
  expect(travail?.status).toBe("pending");
  expect(depot?.value).toBe(DEPOT);
});

test("un dépôt relié se retire", async ({ pret, neuf }) => {
  await ouvrirEntree(pret, ROUTE, TITRE);
  await lire(pret, neuf, TROUVE);
  await utiliser(pret).click();
  await pret.getByRole("button", { name: /^Options avancées/ }).click();
  await expect(pret.getByText(DEPOT)).toBeVisible();
  await pret.getByRole("button", { name: "Retirer" }).click();
  await expect(pret.getByRole("link", { name: "Relier…" })).toBeVisible();
});

test("plusieurs profils : il faut choisir", async ({ pret, neuf }) => {
  await ouvrirEntree(pret, ROUTE, TITRE);
  await lire(pret, neuf, { ...TROUVE, profiles: [...TROUVE.profiles, { name: "Serveurs", path: "serveurs/profil.json" }] });
  await expect(utiliser(pret)).toBeDisabled();
  await pret.getByRole("radio", { name: /^Serveurs/ }).check();
  await utiliser(pret).click();
  await expect(pret).toHaveURL(/\/init\/done$/);
  const etat = (await (await pret.request.get("/init/api/setup")).json()) as { options: { git: unknown } };
  expect(etat.options.git).toEqual({ repository: DEPOT, branch: "main", profile: "serveurs/profil.json" });
});

test("sans profil, le dépôt entier se prend ou une autre lecture se demande", async ({ pret, neuf }) => {
  await ouvrirEntree(pret, ROUTE, TITRE);
  await lire(pret, neuf, { ...TROUVE, profile_state: "missing", profiles: [] });
  await expect(pret.getByText("Aucun profil TWT Deploy dans ce dépôt")).toBeVisible();
  await pret.getByRole("button", { name: "Branche et emplacement du profil" }).click();
  await pret.getByLabel("Emplacement du profil").fill("../secret");
  await expect(verifier(pret)).toBeEnabled();
});

test("un dépôt privé explique l’accès et propose l’adresse SSH", async ({ pret, neuf }) => {
  await ouvrirEntree(pret, ROUTE, TITRE);
  await lire(pret, neuf, { state: "failed" });
  await expect(pret.getByRole("alert")).toContainText("Le serveur n’a pas accès à ce dépôt");
  await pret.getByRole("button", { name: "Utiliser l’adresse SSH" }).click();
  await expect(pret.getByLabel("Adresse du dépôt")).toHaveValue("git@git.example.test:equipe/modeles.git");
  await expect(pret.getByRole("alert")).toBeHidden();
  await expect(verifier(pret)).toBeEnabled();
});

test("une adresse ou un emplacement refusé se dit à côté du champ", async ({ pret, surveillance }) => {
  surveillance.tolerer(/status of 422/);
  await ouvrirEntree(pret, ROUTE, TITRE);
  await pret.getByLabel("Adresse du dépôt").fill("https://jeton@git.example.test/a/b.git");
  await expect(pret.getByText("Une adresse HTTPS ou SSH, sans mot de passe dedans.")).toBeVisible();
  await expect(verifier(pret)).toBeDisabled();
  await pret.getByLabel("Adresse du dépôt").fill(DEPOT);
  await pret.getByRole("button", { name: "Branche et emplacement du profil" }).click();
  await pret.getByLabel("Emplacement du profil").fill("../secret");
  await verifier(pret).click();
  await expect(pret.getByText("Indiquez un chemin relatif au dépôt.")).toBeVisible();
});

test("tout se fait au clavier", async ({ pret }) => {
  await ouvrirEntree(pret, ROUTE, TITRE);
  await pret.getByLabel("Adresse du dépôt").fill(DEPOT);
  await pret.getByLabel("Adresse du dépôt").focus();
  await parcourirAuClavier(pret, ["Branche et emplacement du profil", "Retour", "Vérifier le dépôt"]);
});
