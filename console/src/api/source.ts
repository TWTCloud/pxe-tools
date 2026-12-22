/**
 * D’où viennent les données : le serveur (`serveur.ts`) ou, avec `VITE_DEMO=1`, la maquette
 * (`demo/source.tsx`). L’alias `@donnees` choisit à la construction.
 */
import type { ComponentType } from "react";
import type { AppareilResume, Moi, Notification, SystemeResume } from "./types.ts";

export interface Source {
  moi(): Promise<Moi>;
  notifications(): Promise<Notification[]>;
  /** Clés des notifications déjà lues : le moteur ne les retient pas. */
  lues: { lire(): string[]; marquer(cles: string[]): void };
  /** `null` : le moteur ne sert pas encore cette lecture (A1). */
  appareils(): Promise<AppareilResume[] | null>;
  /** `null` : le moteur ne sert pas encore cette lecture (A5). */
  systemes(): Promise<SystemeResume[] | null>;
  deconnecter(): void;
  /** Ce qui doit tourner tant que la page est ouverte. */
  demarrer(): void;
  /** Commandes « Maquette » du pied de page, dans la démonstration seulement. */
  Commandes?: ComponentType;
}
