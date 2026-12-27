/** Ce qui vient d’arriver : un message à l’écran, ou une alerte du navigateur quand l’onglet est caché. */
import type { Notification as Avis } from "./api/types.ts";
import marque from "./assets/marque.svg";
import { messages } from "./messages.ts";
import { aller } from "./route.ts";

const RECENT = 10 * 60;
const AU_PLUS = 3;
const RETENUES = 200;

/** Chaque événement s’annonce une fois. Sans rien de retenu, c’est la première visite : on note, sans annoncer. */
export function trier(avis: Avis[], connues: string[] | null, maintenant: number): { nouvelles: Avis[]; connues: string[] } {
  const deja = new Set(connues);
  return {
    nouvelles: connues ? avis.filter((a) => !deja.has(a.key) && (a.at === null || maintenant - a.at < RECENT)) : [],
    connues: [...new Set([...deja, ...avis.map((a) => a.key)])].slice(-RETENUES),
  };
}

export type Message = Pick<Avis, "title" | "detail" | "tone"> & { app?: string };

/** Au-delà de trois, un seul message les résume. */
export function resumer(nouvelles: Avis[]): Message[] {
  if (nouvelles.length <= AU_PLUS) return nouvelles;
  const echecs = nouvelles.filter((n) => n.tone === "error").length;
  return [{ title: `${nouvelles.length} nouvelles notifications`, detail: echecs ? `Dont ${echecs} en échec.` : "Le détail est dans le menu Notifications.", tone: echecs ? "error" : "info" }];
}

export function afficher(nouvelles: Avis[]) {
  // Le dernier ajouté s’affiche devant : le plus récent, premier de la liste, part en dernier.
  for (const { title, detail, tone, app } of [...resumer(nouvelles)].reverse())
    messages.add({ title, description: detail, variant: tone, timeout: tone === "error" ? 10_000 : 6000, ...(app ? { actions: [{ children: "Ouvrir", onClick: () => aller(app) }] } : {}) });
}

const cleAnnoncees = (compte: string) => `pxe-console-notifications-annoncees:${compte}`;
const cleAlertes = (compte: string) => `pxe-console-notifications-alertes:${compte}`;

// Si le navigateur refuse le stockage, la page s’en souvient jusqu’à sa fermeture.
const memoire = new Map<string, string[]>();

export function retenir(compte: string, avis: Avis[]): Avis[] {
  const cle = cleAnnoncees(compte);
  let connues = memoire.get(cle) ?? null;
  try {
    // Un autre onglet a pu les annoncer entre-temps.
    const gardees: unknown = JSON.parse(localStorage.getItem(cle) ?? "null");
    if (Array.isArray(gardees)) connues = gardees as string[];
  } catch {
    /* On garde la mémoire de la page. */
  }
  const tri = trier(avis, connues, Date.now() / 1000);
  memoire.set(cle, tri.connues);
  try {
    localStorage.setItem(cle, JSON.stringify(tri.connues));
  } catch {
    /* Idem. */
  }
  return tri.nouvelles;
}

/** Les navigateurs n’offrent ces alertes qu’à une page sûre. */
export const alertesPossibles = () => typeof Notification === "function" && window.isSecureContext;
export const alertesBloquees = () => Notification.permission === "denied";

export function alertesActives(compte: string): boolean {
  try {
    return alertesPossibles() && Notification.permission === "granted" && localStorage.getItem(cleAlertes(compte)) === "1";
  } catch {
    return false;
  }
}

export async function reglerAlertes(compte: string, actives: boolean) {
  if (actives && (await Notification.requestPermission()) !== "granted") return;
  try {
    if (actives) localStorage.setItem(cleAlertes(compte), "1");
    else localStorage.removeItem(cleAlertes(compte));
  } catch {
    /* Le choix ne sera pas gardé. */
  }
}

export function alerter(nouvelles: Avis[]) {
  for (const { key, title, detail, app } of nouvelles) {
    try {
      new Notification(title, { body: detail, tag: key, icon: marque }).addEventListener("click", () => {
        window.focus();
        aller(app);
      });
    } catch {
      /* Android n’accepte ces alertes que d’un service worker. */
    }
  }
}
