/** Les demandes faites avant toute session. Rien n’est refait tout seul : la page dit ce qui s’est passé. */
import { ErreurApi } from "../api/client.ts";

export class Refus extends ErreurApi {
  constructor(
    statut: number,
    message: string,
    code?: string,
    champ?: string,
    /** Secondes à attendre avant de recommencer. */
    readonly attente = 0,
  ) {
    super(statut, message, code, champ);
    this.name = "Refus";
  }
}

/** Aucune réponse : pour un envoi, on ne sait pas s’il a été appliqué. */
export class Muet extends Error {
  constructor() {
    super("Le serveur ne répond pas.");
    this.name = "Muet";
  }
}

const DELAI_LECTURE = 8000;

/** La page change : rien de ce qui suit la demande ne doit plus s’exécuter. */
export function quitterVers(adresse: string): Promise<never> {
  window.location.assign(adresse);
  return new Promise(() => {});
}

async function demander<T>(chemin: string, corps?: unknown): Promise<T> {
  let reponse: Response;
  let texte: string;
  try {
    reponse = await fetch(chemin, {
      method: corps === undefined ? "GET" : "POST",
      cache: "no-store",
      headers: { Accept: "application/json", "X-PXE-Console-Request": "1", ...(corps === undefined ? {} : { "Content-Type": "application/json" }) },
      ...(corps === undefined ? { signal: AbortSignal.timeout(DELAI_LECTURE) } : { body: JSON.stringify(corps) }),
    });
    texte = await reponse.text();
  } catch {
    throw new Muet();
  }
  // Ce que répond un relais quand le serveur derrière lui redémarre.
  if ([502, 504].includes(reponse.status)) throw new Muet();
  if (reponse.status === 401) return quitterVers(`/login?${new URLSearchParams({ next: window.location.pathname })}`);
  let donnees: { error?: string; message?: string; field?: string };
  try {
    donnees = JSON.parse(texte) as typeof donnees;
  } catch {
    throw new Refus(reponse.status, "Le serveur a renvoyé une réponse illisible.");
  }
  // L’étape s’est terminée ailleurs : le serveur sait quelle page montrer.
  if (donnees.error === "closed") return quitterVers("/init");
  if (!reponse.ok) throw new Refus(reponse.status, donnees.message ?? "La demande a échoué.", donnees.error, donnees.field, Number(reponse.headers.get("retry-after")) || 0);
  return donnees as T;
}

export interface Acces {
  /** Le serveur tourne dans un conteneur : la commande qui affiche le code n’est pas la même. */
  container: boolean;
  /** Ce navigateur a déjà donné le bon code. */
  granted: boolean;
}

export const lireAcces = () => demander<Acces>("/init/api/access");
/** L’adresse de l’étape suivante, choisie par le serveur. */
interface Suite { next: string }
export const donnerCode = (code: string) => demander<Suite>("/init/api/code", { code });
export const creerCompte = (username: string, password: string) => demander<Suite>("/init/api/account", { username, password });

export type Role = "console" | "external" | "proxy" | "server";

export interface Interface {
  interface: string;
  address: string;
  subnet: string;
  /** Réglée sur le serveur, et non reçue d’un DHCP. */
  fixed: boolean;
}

export interface ReseauGarde {
  role: Role;
  networks?: string[];
  /** Vide : tout le réseau de la prise. */
  clients?: string;
  announcements?: string;
  dhcp?: { first: string; last: string; gateway: string | null; dns: string } | null;
}

export interface Configuration {
  user: string;
  interfaces: Interface[];
  /** `null` tant que l’usage n’a pas été choisi. */
  network: ReseauGarde | null;
}

export interface DemandeReseau {
  role: Role;
  networks?: string[];
  clients?: string;
  announcements?: string;
  dhcp?: { first: string; last: string; gateway: string; dns: string; confirm: boolean };
}

export const lireConfiguration = () => demander<Configuration>("/init/api/setup");
/** Garde la réponse pour la suite : rien n’est appliqué avant la dernière étape. */
export const garderReseau = (reseau: DemandeReseau) => demander<Suite>("/init/api/network", reseau);
