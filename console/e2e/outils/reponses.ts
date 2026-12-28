// SPDX-License-Identifier: LGPL-3.0-only
/**
 * Des réponses jouées à la place du serveur, seulement quand la vraie changerait la machine (réseau, mises à jour,
 * réinitialisation) ou demanderait un service absent des essais. Tout le reste passe par le vrai serveur.
 */
import type { Page } from "@playwright/test";

/** Laisse le serveur répondre à une lecture, puis change ce que la page reçoit. */
export const modifierReponse = <T>(page: Page, chemin: string, changer: (corps: T) => T) =>
  page.route((adresse) => adresse.pathname === chemin, async (route) => {
    if (route.request().method() !== "GET") return route.fallback();
    const reponse = await route.fetch();
    await route.fulfill({ response: reponse, json: changer((await reponse.json()) as T) });
  });

/** Répond à la place du serveur et garde le corps de chaque demande : c’est lui que l’essai vérifie. */
export async function jouer(page: Page, methode: string, chemin: string, reponse: unknown): Promise<string[]> {
  const recues: string[] = [];
  await page.route((adresse) => adresse.pathname === chemin, async (route) => {
    if (route.request().method() !== methode) return route.fallback();
    recues.push(route.request().postData() ?? "");
    await route.fulfill({ json: reponse });
  });
  return recues;
}
