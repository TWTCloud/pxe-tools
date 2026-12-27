import type { EssaiPort } from "./serveur.ts";

export const adresse = (hote: string, port: number) => `https://${hote}${port === 443 ? "" : `:${port}`}`;

export type Moment = "confirme" | "termine" | "autre" | "a-confirmer";

/** `coupe` : le port ne répond plus. Le serveur ferme celui de l’essai quand personne ne l’a gardé. */
export function momentDe({ port, active, trial }: EssaiPort, coupe: boolean): Moment {
  if (port === active) return "confirme";
  if (coupe || trial?.port !== port) return "termine";
  return trial.mine ? "a-confirmer" : "autre";
}
