// SPDX-License-Identifier: LGPL-3.0-only
/** La connexion par mot de passe. L’annuaire n’existe pas sur le serveur d’essai : ses options sont remplacées. */
import { expect, testNeuf, type Page } from "./outils/essai.ts";
import { ouvrirEntree, parcourirAuClavier, verifierOuverture } from "./outils/controles.ts";
import { choisirReseau, creerCompte, IDENTIFIANT, MOT_DE_PASSE, terminer } from "./outils/premier-demarrage.ts";

const TITRE = "Connectez-vous";

/** Un serveur configuré, et un navigateur sans session. */
const test = testNeuf.extend<{ dehors: Page }>({
  dehors: async ({ page, context }, use) => {
    await creerCompte(page);
    await choisirReseau(page, { role: "console" });
    await terminer(page);
    await context.clearCookies();
    await use(page);
  },
});

const identifiant = (page: Page) => page.getByRole("textbox", { name: "Identifiant" });
const motDePasse = (page: Page) => page.getByLabel("Mot de passe", { exact: true });
const entrer = (page: Page) => page.getByRole("button", { name: "Se connecter", exact: true });

async function seConnecter(page: Page, secret = MOT_DE_PASSE) {
  await identifiant(page).fill(IDENTIFIANT);
  await motDePasse(page).fill(secret);
  await entrer(page).click();
}

const remplacerOptions = (page: Page, options: object) =>
  page.route("**/login/api/options", (r) => r.fulfill({ json: { mode: "local", providers: [], break_glass_only: false, settings_valid: true, ...options } }));
const EXEMPLE = { label: "Exemple SSO", address: "/login/oidc/exemple" };

test("s’ouvre sur téléphone, en clair et en sombre", async ({ dehors }) => {
  await verifierOuverture(dehors, "/login", TITRE, ouvrirEntree);
});

test("la connexion ramène à la page demandée", async ({ dehors, surveillance }) => {
  surveillance.tolerer(/status of 403/);
  await ouvrirEntree(dehors, "/login?next=%2Fapp%2F%23%2Freglages&reason=idle", TITRE);
  await expect(dehors.getByText("Vous avez été déconnecté")).toBeVisible();
  await expect(identifiant(dehors)).toBeFocused();
  await entrer(dehors).click();
  await expect(dehors.getByText("Saisissez votre identifiant.")).toBeVisible();
  await seConnecter(dehors, "pas-le-bon-mot");
  await expect(dehors.getByText("Identifiant ou mot de passe incorrect.")).toBeVisible();
  await expect(identifiant(dehors)).toHaveValue(IDENTIFIANT);
  await seConnecter(dehors);
  await expect(dehors).toHaveURL(/\/app\/#\/reglages/);
});

test("trop d’essais imposent une pause", async ({ dehors, surveillance }) => {
  surveillance.tolerer(/status of 429/);
  // Vingt vérifications de mot de passe, lentes exprès, dépasseraient le délai : `login.rs` prouve la vraie limite.
  await dehors.route("**/login/api/session", (r) => r.fulfill({ status: 429, headers: { "Retry-After": "60" }, json: { error: "rate_limited", message: "" } }));
  await ouvrirEntree(dehors, "/login", TITRE);
  await seConnecter(dehors);
  await expect(dehors.getByRole("button", { name: /^Réessayer dans \d+ s$/ })).toBeDisabled();
  await expect(dehors.getByText("Trop d’essais depuis cette adresse.")).toBeVisible();
});

test("une configuration inachevée reprend après la connexion", async ({ page, context }) => {
  await creerCompte(page);
  await context.clearCookies();
  await page.goto("/init/usage");
  await expect(page).toHaveURL(/\/login\?next=/);
  await expect(page.getByText("La configuration n’est pas terminée")).toBeVisible();
  await seConnecter(page);
  await expect(page).toHaveURL(/\/init\/usage/);
});

test("l’annuaire passe d’abord, et ramène à la page demandée", async ({ dehors, surveillance }) => {
  surveillance.tolerer(/status of 403/);
  await remplacerOptions(dehors, { providers: [EXEMPLE, { label: "Prestataires SSO", address: "/login/oidc/prestataires" }] });
  await verifierOuverture(dehors, "/login?next=%2Fapp%2F%23%2Factivite", TITRE, ouvrirEntree);
  await expect(dehors.getByRole("link", { name: "Se connecter avec Exemple SSO" })).toHaveAttribute("href", "/login/oidc/exemple?next=%2Fapp%2F%23%2Factivite");
  await expect(dehors.getByText("ou avec un mot de passe")).toBeVisible();
  await dehors.route("**/login/api/session", (r) => r.fulfill({ status: 403, json: { error: "directory_account", message: "" } }));
  await seConnecter(dehors);
  await expect(dehors.getByRole("alert")).toContainText("Ce compte passe par l’annuaire");
});

test("quand l’annuaire est seul, le compte de secours reste à portée", async ({ dehors }) => {
  await remplacerOptions(dehors, { providers: [EXEMPLE], break_glass_only: true });
  await ouvrirEntree(dehors, "/login", TITRE);
  await expect(identifiant(dehors)).toBeHidden();
  await dehors.getByRole("button", { name: "Compte de secours" }).click();
  await seConnecter(dehors);
  await expect(dehors).toHaveURL(/\/app\//);
});

test("un annuaire en panne, un portail ou un serveur occupé se disent", async ({ dehors, surveillance }) => {
  surveillance.tolerer(/status of 503/);
  await remplacerOptions(dehors, { break_glass_only: true, settings_valid: false });
  await ouvrirEntree(dehors, "/login", TITRE);
  await expect(dehors.getByText("La connexion par l’annuaire est en panne")).toBeVisible();
  await expect(identifiant(dehors)).toBeVisible();
  await dehors.route("**/login/api/session", (r) => r.fulfill({ status: 503, json: { error: "unavailable", message: "" } }));
  await seConnecter(dehors);
  await expect(dehors.getByRole("heading", { level: 2 })).toHaveText("La connexion est indisponible");
  await dehors.getByRole("button", { name: "Réessayer" }).click();
  await expect(identifiant(dehors)).toHaveValue(IDENTIFIANT);

  await dehors.unroute("**/login/api/options");
  await remplacerOptions(dehors, { mode: "proxy" });
  await ouvrirEntree(dehors, "/login", "Passez par votre portail de connexion");
});

test("tout se fait au clavier", async ({ dehors }) => {
  await ouvrirEntree(dehors, "/login", TITRE);
  await expect(identifiant(dehors)).toBeFocused();
  await dehors.keyboard.type(IDENTIFIANT);
  await dehors.keyboard.press("Tab");
  await dehors.keyboard.type(MOT_DE_PASSE);
  await parcourirAuClavier(dehors, ["Afficher : mot de passe", "Se connecter"]);
  await dehors.keyboard.press("Enter");
  await expect(dehors).toHaveURL(/\/app\//);
});
