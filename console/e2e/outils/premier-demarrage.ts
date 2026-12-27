// SPDX-License-Identifier: LGPL-3.0-only
/** Franchit sans écran les étapes que l’essai en cours ne juge pas. Le serveur, lui, les vérifie toutes. */
import { expect, type Page } from "@playwright/test";
import { CODE } from "./serveur.ts";

export const IDENTIFIANT = "atelier";
export const MOT_DE_PASSE = "essai-de-douze";

async function envoyer(page: Page, etape: string, data: unknown) {
  const reponse = await page.request.post(`/init/api/${etape}`, { data, headers: { Origin: new URL(page.url()).origin } });
  expect(reponse.status(), await reponse.text()).toBe(200);
}

export async function donnerCode(page: Page) {
  await page.goto("/init/code");
  await envoyer(page, "code", { code: CODE });
}

/** Le code, puis le compte : la session s’ouvre dans ce navigateur. */
export async function creerCompte(page: Page) {
  await donnerCode(page);
  await envoyer(page, "account", { username: IDENTIFIANT, password: MOT_DE_PASSE });
}

export const choisirReseau = (page: Page, reseau: unknown) => envoyer(page, "network", reseau);

export interface Prise { interface: string; address: string; subnet: string; fixed: boolean }
export const ETH0: Prise = { interface: "eth0", address: "192.0.2.10", subnet: "192.0.2.0/24", fixed: true };
export const ETH1: Prise = { interface: "eth1", address: "198.51.100.10", subnet: "198.51.100.0/24", fixed: true };

type Reponse = Record<string, unknown>;

/** Change une partie de l’état lu par la page, et garde le reste de la réponse du serveur. */
export async function remplacerEtat(page: Page, changer: (etat: Reponse) => Reponse) {
  await page.unroute("**/init/api/setup");
  await page.route("**/init/api/setup", async (r) => {
    const reponse = await r.fetch();
    const etat = (await reponse.json()) as Reponse;
    await r.fulfill({ response: reponse, json: { ...etat, ...changer(etat) } });
  });
}

/** Les prises dépendent de la machine d’essai. */
export const brancher = (page: Page, prises: Prise[]) => remplacerEtat(page, () => ({ interfaces: prises }));

/** Applique ce qui a été choisi : la console s’ouvre. */
export async function terminer(page: Page) {
  const { revision } = (await (await page.request.get("/init/api/setup")).json()) as { revision: string };
  await envoyer(page, "complete", { revision });
}
