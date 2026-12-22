import { useEffect, useState } from "react";
import { ErreurApi, ErreurCoupure, SessionTerminee } from "./client.ts";
import { useVersionDonnees } from "./signal.ts";

export interface Lecture<T> {
  donnees?: T;
  erreur?: Error;
}

/** `lire` doit être stable (une méthode de la source). `null` : rien à lire pour l’instant. */
export function useLecture<T>(lire: (() => Promise<T>) | null, intervalle?: number): Lecture<T> {
  const version = useVersionDonnees();
  const [lecture, setLecture] = useState<Lecture<T>>({});

  // Le serveur est extérieur à la page : on le lit à l’affichage, après une reprise et, au besoin, à intervalle.
  useEffect(() => {
    if (!lire) return;
    let abandonnee = false;
    let enCours = false;
    let rappel: ReturnType<typeof setTimeout> | undefined;
    // Une lecture à la fois : une réponse ancienne n’écrase pas une plus récente.
    const charger = () => {
      if (enCours) return;
      enCours = true;
      void lire()
        .then(
          (donnees) => {
            if (!abandonnee) setLecture({ donnees });
          },
          (erreur: Error) => {
            // Pendant une coupure ou avant la page de connexion, ce qui est affiché reste en place.
            if (abandonnee || erreur instanceof ErreurCoupure || erreur instanceof SessionTerminee) return;
            setLecture((avant) => ({ ...avant, erreur }));
            // Sans intervalle, rien ne repasserait : on revient tant que le serveur est occupé.
            if (!intervalle && erreur instanceof ErreurApi && erreur.statut === 503) rappel = setTimeout(charger, 5000);
          },
        )
        .finally(() => {
          enCours = false;
        });
    };
    charger();
    const minuteur = intervalle ? setInterval(() => document.hidden || charger(), intervalle) : undefined;
    return () => {
      abandonnee = true;
      clearInterval(minuteur);
      clearTimeout(rappel);
    };
  }, [lire, intervalle, version]);

  return lecture;
}
