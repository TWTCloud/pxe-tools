import { ErreurApi, ErreurCoupure, SessionTerminee } from "./client.ts";

/** La part de `document` qui dit si l’onglet est regardé. */
export interface Onglet {
  readonly hidden: boolean;
  addEventListener(type: "visibilitychange", ecouteur: () => void): void;
  removeEventListener(type: "visibilitychange", ecouteur: () => void): void;
}

/**
 * Rappelle `charger` à intervalle tant que l’onglet est affiché. Caché, plus aucun minuteur ne tourne ; au
 * retour, la lecture est refaite tout de suite. La première lecture revient à l’appelant.
 */
export function repeter(charger: () => void, intervalle: number, onglet: Onglet) {
  let minuteur: ReturnType<typeof setInterval> | undefined;
  const suivre = () => {
    clearInterval(minuteur);
    minuteur = onglet.hidden ? undefined : setInterval(charger, intervalle);
  };
  const surChangement = () => {
    if (!onglet.hidden) charger();
    suivre();
  };
  onglet.addEventListener("visibilitychange", surChangement);
  suivre();
  return () => {
    onglet.removeEventListener("visibilitychange", surChangement);
    clearInterval(minuteur);
  };
}

/** Ce qui n’existe plus, ou n’est plus permis, ne reviendra pas : inutile de le redemander. */
const DEFINITIFS = [401, 403, 404];

/**
 * Lit tout de suite, puis à intervalle tant que l’onglet est affiché. Une lecture à la fois : une réponse
 * ancienne n’écrase pas une plus récente. Rend l’arrêt.
 */
export function suivreLecture<T>(
  lire: () => Promise<T>,
  intervalle: number | undefined,
  onglet: Onglet,
  recu: { donnees: (donnees: T) => void; erreur: (erreur: Error) => void },
) {
  let abandonnee = false;
  let enCours = false;
  let rappel: ReturnType<typeof setTimeout> | undefined;
  let arreter: (() => void) | undefined;
  const charger = () => {
    if (enCours) return;
    enCours = true;
    void lire()
      .then(
        (donnees) => {
          if (!abandonnee) recu.donnees(donnees);
        },
        (erreur: Error) => {
          // Pendant une coupure ou avant la page de connexion, ce qui est affiché reste en place.
          if (abandonnee || erreur instanceof ErreurCoupure || erreur instanceof SessionTerminee) return;
          recu.erreur(erreur);
          if (!(erreur instanceof ErreurApi)) return;
          if (DEFINITIFS.includes(erreur.statut)) arreter?.();
          // Sans intervalle, rien ne repasserait : on revient tant que le serveur est occupé.
          else if (!intervalle && erreur.statut === 503) rappel = setTimeout(charger, 5000);
        },
      )
      .finally(() => {
        enCours = false;
      });
  };
  charger();
  arreter = intervalle ? repeter(charger, intervalle, onglet) : undefined;
  return () => {
    abandonnee = true;
    arreter?.();
    clearTimeout(rappel);
  };
}
