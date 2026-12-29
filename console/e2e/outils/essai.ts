// SPDX-License-Identifier: AGPL-3.0-only
/** Le `test` de cette suite : un serveur par processus, une session ouverte, et une page surveillée. */
import { test as base, expect, type Page } from "@playwright/test";
import { CODE, COMPTE, demarrer, type Serveur } from "./serveur.ts";

export { CODE, COMPTE, expect };
export type { Page, Serveur };

interface Surveillance {
  /** Accepte une erreur que l’essai provoque exprès, par exemple une adresse qui n’existe pas. */
  tolerer: (motif: RegExp) => void;
}

export const test = base.extend<{ surveillance: Surveillance }, { serveur: Serveur }>({
  serveur: [
    async ({}, use) => {
      const serveur = await demarrer();
      await use(serveur);
      await serveur.fermer();
    },
    { scope: "worker", timeout: 60_000 },
  ],
  baseURL: ({ serveur }, use) => use(serveur.origine),
  storageState: ({ serveur }, use) => use(serveur.session),
  surveillance: [
    async ({ page, baseURL }, use, essai) => {
      const relever = surveiller(page, baseURL ?? "");
      const toleres: RegExp[] = [];
      await use({ tolerer: (motif) => toleres.push(motif) });
      // Une réponse modifiée en route au moment de la fermeture n’est pas une erreur de l’essai.
      await page.unrouteAll({ behavior: "ignoreErrors" });
      const erreurs = relever().filter((e) => !toleres.some((t) => t.test(e)));
      // Un essai déjà en échec garde sa vraie cause en tête : la capture d’écran de Playwright ajoute elle-même une erreur.
      if (essai.errors.length > 0) await essai.attach("erreurs du navigateur", { body: erreurs.join("\n"), contentType: "text/plain" });
      else expect(erreurs, "erreurs relevées dans le navigateur").toEqual([]);
    },
    { auto: true },
  ],
});

/** Le même `test`, mais chaque essai a son propre serveur, jamais configuré, et aucune session. */
export const testNeuf = test.extend<{ neuf: Serveur }>({
  neuf: [
    async ({}, use) => {
      const serveur = await demarrer({ vide: true, configure: false });
      await use(serveur);
      await serveur.fermer();
    },
    { timeout: 60_000 },
  ],
  baseURL: ({ neuf }, use) => use(neuf.origine),
  storageState: ({}, use) => use({ cookies: [], origins: [] }),
  page: async ({ page }, use) => {
    await use(page);
    // Une réponse que l’essai réécrit peut encore être en route quand il se termine.
    await page.unrouteAll({ behavior: "ignoreErrors" });
  },
});

/** Firefox note une police dont la page a été quittée avant la fin du chargement (`NS_BINDING_ABORTED`). Une police absente a un autre code. */
const POLICE_ABANDONNEE = /downloadable font: download failed .*status=2152398850\b/;

/** Relève les erreurs de la page et toute demande qui sortirait du serveur. */
export function surveiller(page: Page, origine: string): () => string[] {
  const erreurs: string[] = [];
  page.on("pageerror", (e) => erreurs.push(`exception : ${e.message}`));
  page.on("console", (m) => {
    // Un serveur occupé répond 503 et la console refait la lecture (`client.ts`) : le navigateur le note quand même.
    if (m.type() === "error" && !/status of 503/.test(m.text()) && !POLICE_ABANDONNEE.test(m.text())) erreurs.push(`console : ${m.text()} (${m.location().url})`);
  });
  page.on("request", (r) => {
    if (!r.url().startsWith(`${origine}/`) && !/^(data|blob|about):/.test(r.url())) erreurs.push(`demande vers l’extérieur : ${r.url()}`);
  });
  return () => [...erreurs];
}
