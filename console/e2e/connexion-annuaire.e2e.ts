// SPDX-License-Identifier: AGPL-3.0-only
/** Ce que montre la page de connexion au retour de l’annuaire. Le serveur d’essai n’en a pas : les adresses qu’il rendrait sont ouvertes telles quelles. */
import { expect, test as base } from "./outils/essai.ts";
import { ouvrirEntree, verifierOuverture } from "./outils/controles.ts";

/** Un navigateur sans session, devant le serveur commun. */
const test = base.extend({ storageState: { cookies: [], origins: [] } });

const ECHECS = {
  unreachable: "L’annuaire ne répond pas",
  denied: "L’annuaire a refusé la connexion",
  expired: "Cette tentative n’est plus valable",
  invalid: "La réponse reçue est inutilisable",
  person: "Une autre personne est connectée",
  changed: "Votre compte vient de changer",
  busy: "La console est occupée",
  groups: "Vos groupes sont illisibles",
  disabled: "Votre compte est désactivé",
  absent: "Cet annuaire n’est plus relié",
};

test("chaque échec s’explique, et se recommence quand cela peut servir", async ({ page }) => {
  await verifierOuverture(page, "/login?failed=denied&provider=exemple", ECHECS.denied, ouvrirEntree);
  for (const [cause, titre] of Object.entries(ECHECS)) {
    await ouvrirEntree(page, `/login?failed=${cause}&provider=exemple`, titre);
    const reprise = page.getByRole("link", { name: "Recommencer" });
    if (["groups", "disabled", "absent"].includes(cause)) await expect(reprise).toHaveCount(0);
    else await expect(reprise).toHaveAttribute("href", "/login/oidc/exemple");
  }
  await page.getByRole("link", { name: "Revenir à la connexion" }).click();
  await expect(page.getByRole("heading", { level: 2 })).toHaveText("Connectez-vous");
});

test("un annuaire retiré des réglages se dit, avec la réponse du vrai serveur", async ({ page }) => {
  await ouvrirEntree(page, "/login/oidc/exemple", ECHECS.absent);
  await expect(page).toHaveURL(/\/login\?failed=absent&provider=exemple$/);
});

test("une identité inconnue reçoit un code à transmettre, qui survit à un rechargement", async ({ page }) => {
  await verifierOuverture(page, "/login?access=unknown#code=7KQ2-M9XD-4HTR", "Il vous manque un accès", ouvrirEntree);
  await page.reload();
  await expect(page.getByText("7KQ2-M9XD-4HTR")).toBeVisible();
  await expect(page.getByRole("button", { name: "Copier le code" })).toBeVisible();
});

test("une connexion réussie ouvre la page demandée, jamais un autre site", async ({ page }) => {
  await page.goto("/login?opened=%2Flogin%3Freason%3Didle");
  await expect(page).toHaveURL(/\/login\?reason=idle$/);
  await expect(page.getByText("Vous avez été déconnecté")).toBeVisible();
  await ouvrirEntree(page, "/login?opened=https%3A%2F%2Fexample.test%2F", "Connectez-vous");
});
