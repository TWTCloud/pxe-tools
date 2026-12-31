/** Le suivi, l’activité, les tâches et l’accueil de la démonstration, déduits des appareils d’exemple. */
import { ErreurApi } from "../api/client.ts";
import type {
  Accueil, Activite, AlerteService, DetailTache, Etape, EtatEtape, FicheAppareil, GenreOperation, Issue, ListeActivite, ListeTaches, RequeteActivite,
  RequeteTaches, SuiviAction,
} from "../api/types.ts";
import { nomAppareil } from "../composants.tsx";
import { famille } from "../systemes.ts";
import { modifierDemo } from "./appareils.ts";
import { SYSTEMES } from "./donnees.ts";

const ETAPES: Record<GenreOperation, string[]> = {
  install: ["Démarrage de la machine", "Préparation de l’installation", "Préparation du disque", "Installation du système", "Premier démarrage"],
  wipe: ["Démarrage de la machine", "Effacement des disques", "Fin de l’effacement"],
  disktest: ["Démarrage de la machine", "Test des disques", "Résultats"],
  inventory: ["Démarrage de la machine", "Lecture du matériel"],
  other: ["Démarrage de la machine"],
};

/** Où l’opération d’exemple en est : le rang de l’étape courante, et ce qu’elle montre. */
function etapes(genre: GenreOperation, issue: Issue, debut: string): Etape[] {
  const libelles = ETAPES[genre];
  const courante = issue === "success" ? libelles.length : issue === "pending" ? 0 : Math.min(issue === "running" || issue === "failed" ? 2 : 1, libelles.length - 1);
  return libelles.map((label, rang) => {
    const state: EtatEtape = rang < courante ? "done"
      : issue === "failed" && rang === courante ? "failed"
      : issue === "running" && rang === courante ? "current"
      : issue === "pending" && rang === 0 ? "waiting"
      : issue === "failed" || issue === "closed" || issue === "cancelled" ? "unreached"
      : "upcoming";
    return { code: `etape-${rang}`, label, state, long: false, assumed: false, at: rang < courante ? new Date(Date.parse(debut) + rang * 180_000).toISOString() : null };
  });
}

const trouver = (tous: FicheAppareil[], action: string) => {
  const appareil = tous.find((a) => a.last_operation?.id === action);
  if (!appareil) throw new ErreurApi(404, "Cette opération n’existe pas.", "not_found");
  return appareil;
};

export function suiviDemo(tous: FicheAppareil[], action: string): SuiviAction {
  const a = trouver(tous, action);
  const { kind, outcome, at } = a.last_operation!;
  const fini = outcome === "success" || outcome === "failed" || outcome === "cancelled";
  const disques = kind === "wipe" || kind === "disktest" ? (a.inventory?.disks ?? []) : [];
  return {
    id: action,
    kind,
    outcome,
    device: { id: a.id, name: nomAppareil(a) },
    author: "admin",
    created_at: at,
    ended_at: fini ? at : null,
    last_signal_at: outcome === "pending" ? null : at,
    steps: etapes(kind, outcome, at),
    failure: outcome === "failed" ? {
      step: "etape-2",
      message: "Le miroir de téléchargement n’a pas répondu.",
      explanation: "L’appareil a commencé l’installation, puis n’a pas pu récupérer les fichiers dont il avait besoin.",
      remedies: ["Vérifiez que l’appareil est branché et que votre connexion Internet fonctionne.", "Refaites l’inventaire. Si l’appareil ne redémarre pas seul, redémarrez-le à la main.", "Relancez l’installation depuis sa fiche."],
      reported: null,
      partitioning_reported: true,
      disk_erased: false,
    } : null,
    ansible_failed: false,
    events: outcome === "pending" ? [] : [{ at, level: outcome === "failed" ? "error" : "info", message: outcome === "failed" ? "Le miroir n’a pas répondu" : "Signal reçu de l’appareil" }],
    disks: disques.map((d) => ({ disk: d.path, mode: kind === "wipe" ? "Effacement rapide" : "Test court", percent: outcome === "success" ? 100 : outcome === "running" ? 40 : null, pass: null, bad_blocks: kind === "disktest" ? 0 : null, eta_seconds: outcome === "running" ? 900 : null })),
    log: disques.length && outcome !== "pending" ? "Journal d’exemple\n" : null,
    downloads: kind === "install" && outcome !== "pending" ? ["install"] : [],
    actions: {
      cancel: outcome === "pending" && kind === "install",
      close: outcome === "running" || (outcome === "pending" && kind !== "install"),
      reschedule: outcome === "failed" && (kind === "install" || kind === "wipe" || kind === "disktest") ? kind : null,
    },
  };
}

export function annulerSuiviDemo(tous: FicheAppareil[], action: string) {
  const a = trouver(tous, action);
  modifierDemo(a.id, () => ({ display_state: "pret", planned_system: null, last_operation: { ...a.last_operation!, outcome: "cancelled" } }));
  return { device_status: "discovered" };
}

export function cloturerSuiviDemo(tous: FicheAppareil[], action: string) {
  const a = trouver(tous, action);
  modifierDemo(a.id, () => ({ display_state: "inconnu", last_operation: { ...a.last_operation!, outcome: "closed" } }));
  return { device_status: "installing", outcome_unknown: true };
}

export function activiteDemo(tous: FicheAppareil[], { type, status, device, q, page }: RequeteActivite): ListeActivite {
  const cherche = q?.trim().toLowerCase() ?? "";
  const items: Activite[] = tous
    .flatMap((a) => {
      const derniere = a.last_operation;
      if (!derniere) return [];
      return [{
        source: derniere.kind === "inventory" ? "inventory" as const : "action" as const,
        id: derniere.id,
        kind: derniere.kind,
        outcome: derniere.outcome,
        device: { id: a.id, name: nomAppareil(a) },
        author: derniere.kind === "inventory" ? null : "admin",
        message: derniere.outcome === "failed" ? "Le miroir de téléchargement n’a pas répondu." : null,
        created_at: derniere.at,
        updated_at: derniere.at,
        ended_at: derniere.outcome === "pending" || derniere.outcome === "running" ? null : derniere.at,
      }];
    })
    .filter((o) => (!type || o.kind === type) && (!status || o.outcome === status) && (!device || o.device.id === device)
      && (!cherche || `${o.device.name} ${o.author ?? ""} ${o.message ?? ""}`.toLowerCase().includes(cherche)))
    .sort((a, b) => (b.updated_at ?? "").localeCompare(a.updated_at ?? ""));
  return { items: items.slice((page - 1) * 30, page * 30), page, has_more: items.length > page * 30 };
}

export const alerteDemo = (arrete: boolean): AlerteService | null =>
  arrete ? { kind: "silent", title: "Le service de traitement ne répond pas", text: "Sur le serveur, relancez le service pxe-tools-worker ; les tâches en attente reprendront d’elles-mêmes." } : null;

const ilYA = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const taches = (): DetailTache[] => [
  { id: "16", title: "Préparation d’un DVD Red Hat", status: "failed", message: "Red Hat a refusé le jeton.", progress: 0, updated_at: ilYA(20), started_at: ilYA(21), ended_at: ilYA(20), log: "Jeton refusé.\n", network: null, retryable: false, redhat_token: true, preset: null },
  { id: "15", title: "Synchronisation du modèle « Serveur sur mesure »", status: "needs_confirmation", message: "Le modèle a été modifié dans Git depuis la dernière synchronisation", progress: 0, updated_at: ilYA(35), started_at: ilYA(36), ended_at: ilYA(35), log: "Conflit détecté.\n", network: null, retryable: false, redhat_token: false, preset: "2" },
  { id: "14", title: "Mise à jour de la liste des systèmes", status: "success", message: null, progress: 100, updated_at: ilYA(50), started_at: ilYA(52), ended_at: ilYA(50), log: "Liste à jour.\n", network: null, retryable: false, redhat_token: false, preset: null },
  { id: "13", title: "Téléchargement de Debian 13.8", status: "failed", message: "Le miroir de téléchargement n’a pas répondu.", progress: 40, updated_at: ilYA(130), started_at: ilYA(140), ended_at: ilYA(130), log: "curl : délai dépassé\n", network: null, retryable: true, redhat_token: false, preset: null },
];

const relancees = new Set<string>();

const tacheDemo = (t: DetailTache): DetailTache =>
  relancees.has(t.id) ? { ...t, status: "pending", message: null, progress: 0, ended_at: null, log: "", retryable: false } : t;

export function tachesDemo({ filter, page }: RequeteTaches, arrete: boolean): ListeTaches {
  const items = taches().map(tacheDemo).filter((t) => !filter || t.status === filter)
    .map(({ id, title, status, message, progress, updated_at }) => ({ id, title, status, message, progress, updated_at }));
  return { items, page, has_more: false, worker: alerteDemo(arrete) };
}

export function detailTacheDemo(id: string): DetailTache {
  const tache = taches().find((t) => t.id === id);
  if (!tache) throw new ErreurApi(404, "Cette tâche n’existe pas.", "not_found");
  return tacheDemo(tache);
}

export const relancerDemo = (id: string) => void relancees.add(id);

export function accueilDemo(vide: boolean, arrete: boolean): Accueil {
  return {
    network: {
      preparation: null,
      active: true, ready: true, tone: "success", state: "Actif", summary: "Actif", role: "PXE avec DHCP externe", role_details: "Votre routeur garde ses réglages.",
      networks: [{ interface: "eth0", address: "192.0.2.10", subnet: "192.0.2.0/24", tone: "success", status: "En écoute" }],
    },
    worker: alerteDemo(arrete),
    setup: null,
    images: (vide ? SYSTEMES.slice(0, 1) : SYSTEMES).map(({ family, version }) => ({ family, name: famille(family).nom, version, arch: "amd64", tone: "success", status: "Disponible" })),
  };
}
