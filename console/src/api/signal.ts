/** Fait relire les données affichées : après une reprise du serveur, ou quand la démonstration change de parc. */
import { useSyncExternalStore } from "react";

let version = 0;
const abonnes = new Set<() => void>();

export function invalider() {
  version += 1;
  abonnes.forEach((prevenir) => prevenir());
}

const abonner = (prevenir: () => void) => {
  abonnes.add(prevenir);
  return () => abonnes.delete(prevenir);
};

export const useVersionDonnees = () => useSyncExternalStore(abonner, () => version);
