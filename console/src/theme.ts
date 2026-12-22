/** Le choix est le même que dans l’ancienne console (`pxe-theme`) : passer de l’une à l’autre ne le perd pas. */
import { useSyncExternalStore } from "react";
import type { Route } from "./route.ts";

export type ChoixTheme = "systeme" | "clair" | "sombre";

const CLE = "pxe-theme";
const VALEURS: Record<ChoixTheme, string> = { systeme: "auto", clair: "light", sombre: "dark" };

function enregistre(): ChoixTheme {
  try {
    const garde = localStorage.getItem(CLE);
    return garde === "light" ? "clair" : garde === "dark" ? "sombre" : "systeme";
  } catch {
    return "systeme";
  }
}

let choix: ChoixTheme | undefined;
const abonnes = new Set<() => void>();
const choisi = () => (choix ??= enregistre());

export function choisirTheme(theme: ChoixTheme) {
  choix = theme;
  try {
    localStorage.setItem(CLE, VALEURS[theme]);
  } catch {
    /* Le choix vaut alors pour cette visite seulement. */
  }
  abonnes.forEach((prevenir) => prevenir());
}

const abonner = (prevenir: () => void) => {
  abonnes.add(prevenir);
  return () => abonnes.delete(prevenir);
};

/** `?mode=clair` ou `?mode=sombre` dans l’adresse l’emporte sur le choix enregistré. */
export function themeAffiche(parametres: Route["parametres"]): ChoixTheme {
  const mode = parametres.get("mode");
  return mode === "clair" || mode === "sombre" ? mode : choisi();
}

export function useChoixTheme(parametres: Route["parametres"]): ChoixTheme {
  useSyncExternalStore(abonner, choisi);
  return themeAffiche(parametres);
}

export function appliquerTheme(theme: ChoixTheme) {
  const sombre = theme === "sombre" || (theme === "systeme" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.mode = sombre ? "dark" : "light";
}
