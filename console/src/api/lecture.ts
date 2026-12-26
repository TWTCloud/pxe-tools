import { useEffect, useState } from "react";
import { suivreLecture } from "./actualisation.ts";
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
    return suivreLecture(lire, intervalle, document, {
      donnees: (donnees) => setLecture({ donnees }),
      erreur: (erreur) => setLecture((avant) => ({ ...avant, erreur })),
    });
  }, [lire, intervalle, version]);

  return lecture;
}
