import { useEffect, useState } from "react";
import { suivreLecture, type Onglet } from "./actualisation.ts";
import { useVersionDonnees } from "./signal.ts";

export interface Lecture<T> {
  donnees?: T;
  erreur?: Error;
}

/** `lire` et `onglet` doivent être stables. `null` : rien à lire pour l’instant. */
export function useLecture<T>(lire: (() => Promise<T>) | null, intervalle?: number, onglet: Onglet = document): Lecture<T> {
  const version = useVersionDonnees();
  const [lecture, setLecture] = useState<Lecture<T>>({});

  // Le serveur est extérieur à la page : on le lit à l’affichage, après une reprise et, au besoin, à intervalle.
  useEffect(() => {
    if (!lire) return;
    return suivreLecture(lire, intervalle, onglet, {
      donnees: (donnees) => setLecture({ donnees }),
      erreur: (erreur) => setLecture((avant) => ({ ...avant, erreur })),
    });
  }, [lire, intervalle, onglet, version]);

  return lecture;
}
