/**
 * Une lecture ne prolonge pas la session : c’est le geste d’une personne qui le fait, par `POST /admin/session`.
 * Même rythme que l’ancienne console (`server/src/web/ui/console-request.js`).
 */
import { ErreurApi, SessionTerminee, type Client } from "./client.ts";

const ESPACEMENT = 5000;
const GESTES = ["pointerdown", "keydown", "input", "wheel"] as const;

type Page = Pick<Document, "addEventListener" | "removeEventListener" | "hidden">;

export function surveillerSession(client: Pick<Client, "lire" | "ecrire">, page: Page) {
  let echeance: ReturnType<typeof setTimeout> | undefined;
  let attente: ReturnType<typeof setTimeout> | undefined;
  let dernier = Number.NEGATIVE_INFINITY;

  function programmer(dans: number) {
    clearTimeout(echeance);
    echeance = setTimeout(() => void interroger(false), dans);
  }

  async function interroger(geste: boolean) {
    try {
      const { remaining } = geste
        ? await client.ecrire<{ remaining: number }>("POST", "/admin/session")
        : await client.lire<{ remaining: number }>("/admin/session");
      if (remaining > 0) return programmer(remaining * 1000);
    } catch (erreur) {
      // En route vers la connexion, ou sans session locale (403) : il n’y a plus d’échéance à suivre.
      if (erreur instanceof SessionTerminee || (erreur instanceof ErreurApi && erreur.statut === 403)) return;
    }
    // Comme l’ancienne console : une échéance qu’on n’a pas pu lire est redemandée.
    if (!geste) programmer(ESPACEMENT);
  }

  function noter(evenement: Event) {
    if (!evenement.isTrusted || page.hidden || attente !== undefined) return;
    attente = setTimeout(() => {
      attente = undefined;
      dernier = performance.now();
      void interroger(true);
    }, Math.max(0, dernier + ESPACEMENT - performance.now()));
  }

  for (const geste of GESTES) page.addEventListener(geste, noter, { capture: true, passive: true });
  void interroger(false);

  return () => {
    for (const geste of GESTES) page.removeEventListener(geste, noter, { capture: true });
    clearTimeout(echeance);
    clearTimeout(attente);
  };
}
