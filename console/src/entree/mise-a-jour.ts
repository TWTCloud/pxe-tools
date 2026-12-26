import { Muet, type EtatMiseAJour } from "./serveur.ts";

/** `silent` : la console aurait déjà dû revenir. */
export type Suivi = Omit<EtatMiseAJour, "state"> & { state: EtatMiseAJour["state"] | "silent" };

const PATIENCE = 3 * 60_000;

/** Relit l’avancement. La mise à jour redémarre la console : son silence en fait partie, tant qu’il ne dure pas. */
export function creerSuivi(lire: () => Promise<EtatMiseAJour>, horloge: () => number = Date.now) {
  let derniere: EtatMiseAJour | undefined;
  let muetDepuis: number | undefined;
  return async (): Promise<Suivi> => {
    try {
      derniere = await lire();
      muetDepuis = undefined;
      return derniere;
    } catch (erreur) {
      if (!(erreur instanceof Muet) || !derniere || !["installing", "restarting"].includes(derniere.state)) throw erreur;
      muetDepuis ??= horloge();
      return { ...derniere, state: horloge() - muetDepuis > PATIENCE ? "silent" : "restarting" };
    }
  };
}
