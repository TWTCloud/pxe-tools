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
      headers: { Accept: "application/json", "X-PXE-Console-Request": "1", ...(corps === undefined || corps instanceof URLSearchParams ? {} : { "Content-Type": "application/json" }) },
      ...(corps === undefined ? { signal: AbortSignal.timeout(DELAI_LECTURE) } : { body: corps instanceof URLSearchParams ? corps : JSON.stringify(corps) }),
    });
    texte = await reponse.text();
  } catch {
    throw new Muet();
  }
  // Ce que répond un relais quand le serveur derrière lui redémarre.
  if ([502, 504].includes(reponse.status)) throw new Muet();
  if (reponse.status === 401) return quitterVers(`/login?${new URLSearchParams({ next: window.location.pathname })}`);
  let donnees: { error?: string; message?: string; field?: string } | null;
  try {
    donnees = JSON.parse(texte) as typeof donnees;
  } catch {
    throw new Refus(reponse.status, "Le serveur a renvoyé une réponse illisible.");
  }
  // L’étape s’est terminée ailleurs : le serveur sait quelle page montrer.
  if (donnees?.error === "closed") return quitterVers("/init");
  if (!reponse.ok) throw new Refus(reponse.status, donnees?.message ?? "La demande a échoué.", donnees?.error, donnees?.field, Number(reponse.headers.get("retry-after")) || 0);
  return donnees as T;
}

export interface Acces {
  /** Le serveur tourne dans un conteneur : la commande qui affiche le code n’est pas la même. */
  container: boolean;
  /** Ce navigateur a déjà donné le bon code. */
  granted: boolean;
  /** La version que ce premier démarrage vient d’installer : le redémarrage a changé le code. */
  updated_to: string | null;
}

export const lireAcces = () => demander<Acces>("/init/api/access");
/** L’adresse de l’étape suivante, choisie par le serveur. */
interface Suite { next: string }
export const donnerCode = (code: string) => demander<Suite>("/init/api/code", { code });
export const creerCompte = (username: string, password: string) => demander<Suite>("/init/api/account", { username, password });

export interface EtatMiseAJour {
  state: "none" | "checking" | "unavailable" | "current" | "available" | "installing" | "restarting" | "installed" | "busy" | "changed" | "failed";
  installed?: string | null;
  candidate?: string | null;
  /** Avec Docker, l’image à indiquer : la mise à jour se fait hors de la console. */
  image?: string | null;
  step?: "verify" | "download" | "prepare" | "apply" | null;
  progress?: number | null;
}

export const lireMiseAJour = () => demander<EtatMiseAJour>("/init/api/update");
/** Une version : l’installer. Sans version : chercher de nouveau. */
export const lancerMiseAJour = (version?: string) => demander<EtatMiseAJour>("/init/api/update", version ? { install: version } : {});

export interface OptionsConnexion {
  /** `proxy` : seules entrent les personnes déjà identifiées par le portail placé devant la console. */
  mode: "local" | "proxy" | "unavailable";
  providers: { label: string; address: string }[];
  /** Le mot de passe n’ouvre plus que les comptes de secours. */
  break_glass_only: boolean;
  settings_valid: boolean;
}

export const lireConnexion = () => demander<OptionsConnexion>("/login/api/options");
/** `next` : l’adresse demandée avant de devoir se connecter. Le serveur la contrôle, et rend celle à ouvrir. */
export const seConnecter = (username: string, password: string, next: string | null) => demander<Suite>("/login/api/session", { username, password, next });

export interface EtatReinitialisation {
  /** `ready` : la configuration peut commencer. `idle` : aucune réinitialisation. */
  state: "pending" | "failed" | "ready" | "idle";
  network_active: boolean;
}

export const lireReinitialisation = () => demander<EtatReinitialisation>("/init/reset-status");

export interface EssaiPort {
  /** Le port de cette page. */
  port: number;
  /** Le port gardé. */
  active: number;
  /** `token` : seulement pour la personne qui a lancé l’essai. */
  trial: { port: number; mine: boolean; token: string | null } | null;
}

export const lireEssaiPort = () => demander<EssaiPort>("/settings/console/trial");
export const garderPort = (confirm: string) => demander<EssaiPort>("/settings/console/trial", { confirm });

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
  options: {
    /** Vide : le dossier d’origine. */
    directory: string;
    /** Où déposer les fichiers, d’après `directory`. */
    inbox: string;
    git: { repository: string; branch: string; profile: string } | null;
    ansible: boolean;
    ansible_available: boolean;
  };
  alpine_ready: boolean;
  /** Ce que montre le récapitulatif : le serveur refuse d’appliquer autre chose. */
  revision: string | null;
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
/** `null` retire le dépôt ; sinon, `probe` désigne la vérification qui l’a lu. */
type ChoixGit = { probe: string; profile: string; whole: boolean } | null;
export const garderOptions = (options: { directory?: string; ansible?: boolean; git?: ChoixGit }) => demander<Configuration>("/init/api/options", options);
export const appliquer = (revision: string) => demander<Suite>("/init/api/complete", { revision });

export interface Sonde {
  id: string;
  repository: string;
  state: "pending" | "running" | "ready" | "failed" | "git_unavailable" | "ssh_unavailable";
  branches: string[];
  default_branch: string | null;
  inspected_branch: string | null;
  requested_branch: string;
  requested_profile: string;
  profile_state: "found" | "missing" | "invalid" | "unavailable" | null;
  profiles: { name: string; path: string }[];
  /** Le dépôt peut servir sans profil. */
  whole_allowed: boolean;
  message: string;
}

export const lireSonde = () => demander<Sonde | null>("/init/api/git");
export const verifierDepot = (depot: { repository: string; branch: string; profile: string }) => demander<Sonde>("/init/api/git", depot);

export interface Dossier {
  path: string | null;
  parent: string | null;
  selectable: boolean;
  can_create: boolean;
  selection_reason: string | null;
  directories: { name: string; path: string; unavailable: string | null; note: string | null }[];
  truncated: boolean;
}

/** Vide : les emplacements de stockage du serveur. */
export const lireDossier = (chemin: string) => demander<Dossier>(`/settings/images/storage/browse${chemin ? `?${new URLSearchParams({ path: chemin })}` : ""}`);

const ESSAIS = 30;
/** Le service de traitement crée le dossier : on attend son résultat, et on rend le chemin créé. */
export async function creerDossier(parent: string, name: string, pause = 1000): Promise<string> {
  const { id, path } = await demander<{ id: number; path: string }>("/settings/images/storage/create", new URLSearchParams({ parent, name })).catch((erreur: unknown) => {
    // Cette adresse, partagée avec les pages actuelles, met sa phrase dans `error`.
    throw erreur instanceof Refus && erreur.code ? new Refus(erreur.statut, erreur.code) : erreur;
  });
  for (let essai = 0; essai < ESSAIS; essai++) {
    const { status, message } = await demander<{ status: string; message: string | null }>(`/jobs/${id}/status`);
    if (status === "success") return path;
    if (status === "failed" || status === "skipped") throw new Error(message ?? "Le dossier n’a pas pu être créé.");
    await new Promise((suite) => setTimeout(suite, pause));
  }
  throw new Error("La création attend encore le service de traitement. Rouvrez cette fenêtre dans un instant.");
}
