/** Le stockage des ISO de la maquette : des dossiers inventés, gardés le temps de la page. */
import { ErreurApi } from "../api/client.ts";
import type { DetailTache, Dossier, Dossiers, DossierDemande, Stockage } from "../api/types.ts";

const DEFAUT = "/srv/http/media/inbox";
const RACINES = ["/media", "/mnt", "/srv"];
const PROTEGE = "Ce dossier doit appartenir à root et être protégé en écriture.";

const enfants = new Map<string, string[]>([
  ["/media", []], ["/mnt", []], ["/srv", ["/srv/iso", "/srv/partage"]], ["/srv/iso", []],
]);
const autorises = new Set(["/srv/iso"]);
const creations = new Map<string, DetailTache>();
let retenu = "";

export const stockageDemo = (): Stockage => ({
  directory: retenu,
  http_root: "/srv/http",
  default_inbox: DEFAUT,
  inbox: retenu ? `${retenu}/inbox` : DEFAUT,
  isos: retenu ? `${retenu}/pxe-netboot-iso` : null,
});

export function choisirStockageDemo(directory: string) {
  const choix = directory.trim();
  if (choix && !autorises.has(choix)) throw new ErreurApi(422, "Vérifiez le montage en lecture-écriture, les droits du dossier et son fichier d’autorisation.");
  retenu = choix;
}

const dossier = (path: string, name: string): Dossier => ({ name, path, unavailable: enfants.has(path) ? null : PROTEGE, note: null });

export function dossiersDemo(chemin: string): Dossiers {
  if (!chemin)
    return { path: null, parent: null, selectable: false, can_create: false, selection_reason: null, directories: RACINES.map((r) => dossier(r, r)), truncated: false };
  const contenu = enfants.get(chemin);
  if (!contenu) throw new ErreurApi(404, "Ce dossier est inaccessible.", "folder_unavailable");
  const parent = chemin.slice(0, chemin.lastIndexOf("/"));
  return {
    path: chemin,
    parent: enfants.has(parent) ? parent : null,
    selectable: autorises.has(chemin),
    can_create: true,
    selection_reason: autorises.has(chemin) ? null : "Dossier à préparer sur le serveur. Le fichier d’autorisation manque.",
    directories: contenu.map((path) => dossier(path, path.slice(path.lastIndexOf("/") + 1))),
    truncated: false,
  };
}

export function creerDossierDemo(parent: string, name: string): DossierDemande {
  if (!name || name.startsWith(".") || /[/\\]/.test(name)) throw new ErreurApi(422, "Saisissez un nom de dossier valide, sans barre oblique.", "folder_refused", "name");
  const path = `${parent}/${name}`;
  const job = String(900 + creations.size);
  const existe = (enfants.get(parent) ?? []).includes(path);
  if (!existe) {
    enfants.set(parent, [...(enfants.get(parent) ?? []), path].sort());
    enfants.set(path, []);
    autorises.add(path);
  }
  const fin = new Date().toISOString();
  creations.set(job, {
    id: job, title: "Création d’un dossier ISO", status: existe ? "failed" : "success",
    message: existe ? "Un dossier ou un fichier porte déjà ce nom." : "Dossier ISO créé.", progress: existe ? 0 : 100,
    updated_at: fin, started_at: fin, ended_at: fin, log: "", network: null, retryable: false, redhat_token: false, preset: null,
  });
  return { job, path };
}

export const creationDemo = (job: string): DetailTache | undefined => creations.get(job);
