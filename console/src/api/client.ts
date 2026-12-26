/**
 * Parle au serveur avec la session de la console.
 *
 * - 401 : retour à la page de connexion, qui ramène ensuite ici. Sauf si la session vient d’être remplacée : la demande
 *   portait l’ancienne, elle est refaite une fois avec la nouvelle.
 * - 503 : le serveur est occupé. Une lecture est refaite ; une écriture ne l’est jamais.
 * - coupure (redémarrage après un réglage réseau) : on interroge le serveur jusqu’à sa réponse,
 *   puis les données affichées sont relues. Une lecture restée sans réponse en est une.
 * - redirection (connexion unique expirée, essai d’un port) : la page est rechargée pour que le serveur
 *   ou le proxy la conduise ; suivie par `fetch`, elle ressemblerait à une coupure sans fin.
 */
import { useSyncExternalStore } from "react";

export class ErreurApi extends Error {
  constructor(
    readonly statut: number,
    message: string,
    readonly code?: string,
    readonly champ?: string,
  ) {
    super(message);
    this.name = "ErreurApi";
  }
}

/** Aucune réponse : pour une écriture, on ne sait pas si elle a été appliquée. */
export class ErreurCoupure extends Error {
  constructor() {
    super("Le serveur ne répond pas.");
    this.name = "ErreurCoupure";
  }
}

/** La page de connexion est en route : il n’y a rien à afficher. */
export class SessionTerminee extends Error {
  constructor() {
    super("La session est terminée.");
    this.name = "SessionTerminee";
  }
}

export interface Dependances {
  fetch: typeof fetch;
  quitter: (adresse: string) => void;
  /** Adresse à retrouver après la connexion. */
  adresse: () => string;
  attendre: (ms: number) => Promise<void>;
  /** Signal qui abandonne une lecture restée sans réponse. */
  limite: () => AbortSignal;
  recharger: () => void;
}

export type Connexion = "ouverte" | "coupee";

const ATTENTES_503 = [500, 1000, 2000];
const ATTENTES_REPRISE = [1000, 2000, 4000, 5000];
/** Ce que répond un relais quand le serveur derrière lui redémarre. */
const RELAIS_COUPE = [502, 504];
const DELAI_LECTURE = 8000;
const DERNIER_RECHARGEMENT = "pxe-console-rechargement";

export function creerClient(dependances: Dependances) {
  let connexion: Connexion = "ouverte";
  let partie = false;
  let surveillance: Promise<void> | null = null;
  let remplacement: Promise<void> | null = null;
  let session = 0;
  const abonnes = new Set<() => void>();
  const reprises = new Set<() => void>();

  const annoncerConnexion = (nouvelle: Connexion) => {
    connexion = nouvelle;
    abonnes.forEach((prevenir) => prevenir());
  };

  const appeler = (methode: string, chemin: string, corps?: unknown, signal?: AbortSignal) =>
    dependances.fetch(chemin, {
      method: methode,
      cache: "no-store",
      redirect: "manual",
      headers: {
        Accept: "application/json",
        "X-PXE-Console-Request": "1",
        // Pour un formulaire des pages, `fetch` écrit lui-même le type.
        ...(corps === undefined || corps instanceof URLSearchParams ? {} : { "Content-Type": "application/json" }),
      },
      ...(corps === undefined ? {} : { body: corps instanceof URLSearchParams ? corps : JSON.stringify(corps) }),
      ...(signal ? { signal } : {}),
    });

  /** Une seule surveillance à la fois, quel que soit le nombre de demandes coupées. */
  function surveillerReprise() {
    if (surveillance) return;
    annoncerConnexion("coupee");
    surveillance = (async () => {
      for (let essai = 0; ; essai += 1) {
        await dependances.attendre(ATTENTES_REPRISE[Math.min(essai, ATTENTES_REPRISE.length - 1)] as number);
        try {
          const reponse = await appeler("GET", "/admin/session", undefined, dependances.limite());
          if (![...RELAIS_COUPE, 503].includes(reponse.status)) break;
        } catch {
          /* Toujours coupé. */
        }
      }
      surveillance = null;
      annoncerConnexion("ouverte");
      reprises.forEach((reprendre) => reprendre());
    })();
  }

  function quitterVersConnexion(reponse: Response) {
    if (partie) return;
    partie = true;
    const demande = new URLSearchParams({ next: dependances.adresse() });
    const raison = reponse.headers.get("x-pxe-session-ended");
    if (raison === "idle" || raison === "expired") demande.set("reason", raison);
    dependances.quitter(`/login?${demande}`);
  }

  async function requete<T>(methode: string, chemin: string, corps?: unknown, remplace = false): Promise<T> {
    const lecture = methode === "GET";
    let portee = session;
    for (let essai = 0; ; essai += 1) {
      let reponse: Response;
      let texte: string;
      try {
        // Une écriture n’a pas de limite : l’abandonner ne dirait pas si elle a été appliquée.
        reponse = await appeler(methode, chemin, corps, lecture ? dependances.limite() : undefined);
        texte = await reponse.text();
      } catch {
        surveillerReprise();
        throw new ErreurCoupure();
      }
      if (reponse.type === "opaqueredirect") {
        dependances.recharger();
        throw new ErreurApi(reponse.status, "La connexion doit être renouvelée. Rechargez la page.");
      }
      if (RELAIS_COUPE.includes(reponse.status)) {
        surveillerReprise();
        throw new ErreurCoupure();
      }
      if (reponse.status === 401 && reponse.headers.get("x-pxe-login-required") === "1") {
        if (!remplace && remplacement) await remplacement;
        if (!remplace && portee !== session) {
          portee = session;
          continue;
        }
        quitterVersConnexion(reponse);
        throw new SessionTerminee();
      }
      const attente = ATTENTES_503[essai];
      if (reponse.status === 503 && lecture && attente !== undefined) {
        await dependances.attendre(attente);
        continue;
      }
      if (!reponse.ok) throw lireErreur(reponse, texte);
      if (reponse.status === 204) return undefined as T;
      try {
        return JSON.parse(texte) as T;
      } catch {
        throw new ErreurApi(reponse.status, "Le serveur a renvoyé une réponse illisible.");
      }
    }
  }

  return {
    lire: <T>(chemin: string) => requete<T>("GET", chemin),
    ecrire: <T>(methode: "POST" | "PUT" | "PATCH" | "DELETE", chemin: string, corps?: unknown) =>
      // L’API n’accepte une écriture qu’en JSON, même sans donnée ; les anciennes routes n’attendent alors aucun corps.
      requete<T>(methode, chemin, corps === undefined && chemin.startsWith("/admin/api/") ? {} : corps),
    /** Une écriture après laquelle le serveur ferme la session en cours et en donne une autre. */
    remplacerSession<T>(chemin: string, corps: unknown) {
      const demande = requete<T>("POST", chemin, corps, true);
      const finir = () => {
        session += 1;
        remplacement = null;
      };
      remplacement = demande.then(finir, finir);
      return demande;
    },
    /** Pour les routes qui n’existent que pour les formulaires des pages (mises à jour, réinitialisation). */
    formulaire: <T>(chemin: string, champs: Record<string, string>) => requete<T>("POST", chemin, new URLSearchParams(champs)),
    connexion: () => connexion,
    abonner(prevenir: () => void) {
      abonnes.add(prevenir);
      return () => {
        abonnes.delete(prevenir);
      };
    },
    /** Appelé quand le serveur répond de nouveau après une coupure. */
    surReprise(reprendre: () => void) {
      reprises.add(reprendre);
    },
  };
}

/** Les erreurs de l’API sont du JSON ; les anciennes routes répondent en texte. */
function lireErreur(reponse: Response, texte: string): ErreurApi {
  try {
    const { error, message, field } = JSON.parse(texte) as { error?: string; message?: string; field?: string };
    if (message) return new ErreurApi(reponse.status, message, error, field);
  } catch {
    /* Ce n’est pas du JSON. */
  }
  // Une page HTML (accès réservé, erreur d’un relais) n’est pas une phrase à afficher.
  const clair = reponse.headers.get("content-type")?.startsWith("text/plain") ? texte.trim() : "";
  const phrase = reponse.status === 503 ? "Le serveur est occupé. Réessayez dans un instant." : clair || "La demande a échoué.";
  return new ErreurApi(reponse.status, phrase);
}

export type Client = ReturnType<typeof creerClient>;

export const client = creerClient({
  fetch: (entree, options) => fetch(entree, options),
  quitter: (adresse) => window.location.replace(adresse),
  adresse: () => window.location.pathname + window.location.hash,
  attendre: (ms) => new Promise((rendre) => setTimeout(rendre, ms)),
  limite: () => AbortSignal.timeout(DELAI_LECTURE),
  recharger() {
    // Une fois par minute au plus : si la page revenue est encore redirigée, elle ne tourne pas en boucle.
    try {
      if (Date.now() - Number(sessionStorage.getItem(DERNIER_RECHARGEMENT)) < 60_000) return;
      sessionStorage.setItem(DERNIER_RECHARGEMENT, String(Date.now()));
    } catch {
      return;
    }
    window.location.reload();
  },
});

export const useConnexion = (): Connexion => useSyncExternalStore(client.abonner, client.connexion);
