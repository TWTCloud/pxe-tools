/** Les demandes faites avant toute session. Rien n’est refait tout seul : la page dit ce qui s’est passé. */
import { ErreurApi, ErreurCoupure } from "../api/client.ts";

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

const DELAI_LECTURE = 8000;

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
    throw new ErreurCoupure();
  }
  // Ce que répond un relais quand le serveur derrière lui redémarre.
  if ([502, 504].includes(reponse.status)) throw new ErreurCoupure();
  let donnees: { error?: string; message?: string; field?: string };
  try {
    donnees = JSON.parse(texte) as typeof donnees;
  } catch {
    throw new Refus(reponse.status, "Le serveur a renvoyé une réponse illisible.");
  }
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
