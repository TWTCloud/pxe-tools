/** Navigation par ancre : `#/appareils/atelier-03?mode=sombre&parc=vide`. */
import { useSyncExternalStore } from "react";

export interface Route {
  chemin: string;
  segments: string[];
  parametres: URLSearchParams;
}

const decoder = (segment: string): string => {
  try {
    return decodeURIComponent(segment);
  } catch {
    // Une adresse tapée à la main avec un « % » isolé ne doit pas vider l’écran.
    return segment;
  }
};

export function analyser(ancre: string): Route {
  const [chemin = "/", requete = ""] = ancre.replace(/^#/, "").split("?");
  const bruts = chemin.split("/").filter(Boolean);
  return { chemin: `/${bruts.join("/")}`, segments: bruts.map(decoder), parametres: new URLSearchParams(requete) };
}

const ancreCourante = () => (typeof window === "undefined" ? "" : window.location.hash);
let brut = ancreCourante();
let courante = analyser(brut);

const abonnes = new Set<() => void>();

// Un seul écouteur : avec un par composant, chacun s’afficherait à son tour, une page avant la coquille qui l’entoure.
if (typeof window !== "undefined") window.addEventListener("hashchange", () => abonnes.forEach((prevenir) => prevenir()));

function abonner(prevenir: () => void) {
  abonnes.add(prevenir);
  return () => void abonnes.delete(prevenir);
}

function instantane(): Route {
  const ancre = ancreCourante();
  if (ancre !== brut) {
    brut = ancre;
    courante = analyser(ancre);
  }
  return courante;
}

export const useRoute = (): Route => useSyncExternalStore(abonner, instantane, instantane);

export const lien = (chemin: string): string => `#${chemin}`;

export const aller = (chemin: string): void => {
  window.location.hash = chemin;
};

/** Comme `aller`, sans ajouter d’entrée à l’historique du navigateur. */
export const remplacer = (chemin: string): void => window.location.replace(`#${chemin}`);
