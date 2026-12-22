/**
 * État de la maquette, en mémoire : recharger la page remet le parc d'exemple.
 * Aucun appel réseau. Les délais simulent ceux du moteur, en plus court.
 */
import { createKumoToastManager } from "@cloudflare/kumo";
import { useSyncExternalStore } from "react";
import {
  ACTIVITES, APPAREILS, ETAPES, IMAGES, INSTALLATIONS, MODELES, NOTIFICATIONS, famille,
  type Activite, type Appareil, type Image, type Installation, type Modele, type Notification,
} from "./donnees.ts";

export type Parc = "exemple" | "vide";
export type ChoixTheme = "systeme" | "clair" | "sombre";

export interface Demande {
  /** Ce que PXE Tools fera au prochain démarrage par le réseau. */
  libelle: string;
  explication: string;
}

interface EtatMaquette {
  parc: Parc;
  traitementArrete: boolean;
  theme: ChoixTheme;
  appareils: Appareil[];
  images: Image[];
  modeles: Modele[];
  installations: Record<string, Installation>;
  activites: Activite[];
  notifications: Notification[];
  demandes: Record<string, Demande>;
  /** Appareil qu'on fait apparaître depuis l'accueil vide. */
  rechercheOuverte: boolean;
}

const depart = (parc: Parc): Pick<EtatMaquette, "parc" | "appareils" | "images" | "installations" | "activites" | "notifications" | "demandes"> =>
  parc === "exemple"
    ? { parc, appareils: APPAREILS, images: IMAGES, installations: INSTALLATIONS, activites: ACTIVITES, notifications: NOTIFICATIONS, demandes: {} }
    : { parc, appareils: [], images: IMAGES.slice(0, 1), installations: {}, activites: [], notifications: [], demandes: {} };

let etat: EtatMaquette = {
  ...depart("exemple"),
  traitementArrete: false,
  theme: "systeme",
  modeles: MODELES,
  rechercheOuverte: false,
};

const abonnes = new Set<() => void>();

export function modifier(changement: Partial<EtatMaquette> | ((e: EtatMaquette) => Partial<EtatMaquette>)) {
  etat = { ...etat, ...(typeof changement === "function" ? changement(etat) : changement) };
  abonnes.forEach((prevenir) => prevenir());
}

export const lireEtat = () => etat;

export const useMaquette = (): EtatMaquette =>
  useSyncExternalStore(
    (prevenir) => {
      abonnes.add(prevenir);
      return () => abonnes.delete(prevenir);
    },
    () => etat,
  );

/* ------------------------------------------------------------------ Messages */

export const messages = createKumoToastManager();

export const annoncer = (titre: string, texte?: string, ton: "success" | "error" | "info" | "default" = "success") => {
  messages.add({ title: titre, ...(texte ? { description: texte } : {}), variant: ton, timeout: 5000 });
};

/* ---------------------------------------------------------------- Raccourcis */

export const nomAppareil = (a: Pick<Appareil, "nom" | "marque" | "modele" | "mac">): string =>
  a.nom ?? (a.modele ? `${a.marque} ${a.modele}` : a.mac);

export const nomImage = (i: Pick<Image, "famille" | "version">): string => `${famille(i.famille).nom} ${i.version}`;

/** « de Debian », « d’Ubuntu ». */
export const de = (nom: string): string => (/^[AEIOUYÉÈ]/i.test(nom) ? `d’${nom}` : `de ${nom}`);

export const trouverImage = (id: string | undefined) => etat.images.find((i) => i.id === id) ?? IMAGES.find((i) => i.id === id);

/* ---------------------------------------------------------------------- Parc */

export function changerParc(parc: Parc) {
  arreterMinuteurs();
  modifier(depart(parc));
}

export function majAppareil(id: string, changement: Partial<Appareil>) {
  modifier((e) => ({ appareils: e.appareils.map((a) => (a.id === id ? { ...a, ...changement } : a)) }));
}

export function faireApparaitre() {
  const nouveau = APPAREILS.find((a) => a.id === "02-00-00-00-00-07");
  if (!nouveau || etat.appareils.some((a) => a.id === nouveau.id)) return;
  modifier((e) => ({ appareils: [{ ...nouveau, etat: "inventaire", vu: "à l’instant" }, ...e.appareils] }));
  annoncer("Un appareil est apparu", "Lenovo ThinkCentre M720q. PXE Tools lit son matériel.", "info");
  minuter(() => {
    majAppareil(nouveau.id, { etat: "pret" });
    annoncer("L’appareil est prêt à installer", "Lenovo ThinkCentre M720q, 2 disques.");
  }, 2600);
}

export function declarerAppareil(mac: string, nom: string) {
  const id = nom || mac.replaceAll(":", "-");
  const modele = APPAREILS.find((a) => a.id === "labo-02");
  if (!modele) return;
  modifier((e) => ({ appareils: [...e.appareils, { ...modele, id, nom: nom || null, mac, ajoute: "à l’instant" }] }));
}

export function supprimerAppareils(ids: string[]) {
  modifier((e) => ({
    appareils: e.appareils.filter((a) => !ids.includes(a.id)),
    activites: e.activites.filter((a) => !a.appareil || !ids.includes(a.appareil)),
  }));
}

/* ------------------------------------------------------------------ Demandes */

export function demander(id: string, demande: Demande | null) {
  modifier((e) => {
    const demandes = { ...e.demandes };
    if (demande) demandes[id] = demande;
    else delete demandes[id];
    return { demandes };
  });
}

/* ------------------------------------------------------------- Installations */

const minuteurs = new Set<number>();

function minuter(action: () => void, delai: number) {
  const minuteur = window.setTimeout(() => {
    minuteurs.delete(minuteur);
    action();
  }, delai);
  minuteurs.add(minuteur);
}

function arreterMinuteurs() {
  minuteurs.forEach((m) => window.clearTimeout(m));
  minuteurs.clear();
}

const heure = () => new Date().toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });

const majInstallation = (id: string, changement: Partial<Installation>) =>
  modifier((e) => {
    const installation = e.installations[id];
    return installation ? { installations: { ...e.installations, [id]: { ...installation, ...changement } } } : {};
  });

export function programmer(id: string, choix: Pick<Installation, "imageId" | "modeleId" | "disqueId" | "nom" | "reseau" | "compte">) {
  const installation: Installation = { ...choix, phase: "attente", etape: -1, heures: [], demandee: `aujourd’hui à ${heure()}` };
  const image = trouverImage(choix.imageId);
  modifier((e) => ({
    installations: { ...e.installations, [id]: installation },
    appareils: e.appareils.map((a) => (a.id === id ? { ...a, nom: choix.nom, etat: "programmee", image: choix.imageId, ...(choix.modeleId ? { modeleId: choix.modeleId } : {}) } : a)),
    activites: [
      { id: `s-${Date.now()}`, type: "Installation", titre: `Installation ${de(image ? nomImage(image) : "système")}`, appareil: id, issue: "attente", quand: "à l’instant", exact: `aujourd’hui à ${heure()}` },
      ...e.activites,
    ],
  }));
}

const issueActivite = (id: string, issue: Activite["issue"], detail?: string) =>
  modifier((e) => {
    const cible = e.activites.find((a) => a.appareil === id && a.type === "Installation" && (a.issue === "attente" || a.issue === "encours"));
    return { activites: e.activites.map((a) => (a === cible ? { ...a, issue, ...(detail ? { detail } : {}) } : a)) };
  });

export function annulerInstallation(id: string) {
  issueActivite(id, "annulee", "Annulée avant le démarrage de l’appareil. Rien n’a été modifié.");
  modifier((e) => {
    const installations = { ...e.installations };
    delete installations[id];
    return { installations };
  });
  majAppareil(id, { etat: "pret" });
}

/** Simule l'appareil qui démarre par le réseau, puis avance d'étape en étape. */
export function demarrerSimulation(id: string, fin: "reussite" | "echec" = "reussite") {
  arreterMinuteurs();
  const installation = etat.installations[id];
  if (!installation) return;
  const debut = Math.max(installation.etape, 0);
  majAppareil(id, { etat: "installation", vu: "à l’instant" });
  majInstallation(id, { phase: "encours", etape: debut, heures: installation.heures.slice(0, debut), dernierSignal: "à l’instant" });
  issueActivite(id, "encours");
  avancer(id, fin);
}

function avancer(id: string, fin: "reussite" | "echec") {
  minuter(() => {
    const installation = etat.installations[id];
    if (!installation || installation.phase !== "encours") return;
    if (fin === "echec" && installation.etape >= 3) {
      echouer(id);
      return;
    }
    const suivante = installation.etape + 1;
    const heures = [...installation.heures, heure()];
    if (suivante >= ETAPES.length - 1) {
      majInstallation(id, { phase: "reussie", etape: ETAPES.length - 1, heures: [...heures, heure()] });
      const appareil = etat.appareils.find((a) => a.id === id);
      const image = trouverImage(installation.imageId);
      majAppareil(id, {
        etat: "installe",
        installeLe: `aujourd’hui à ${heure()}`,
        disques: (appareil?.disques ?? []).map((d) => (d.id === installation.disqueId ? { ...d, contenu: image ? nomImage(image) : null, systeme: true } : { ...d, systeme: false })),
      });
      issueActivite(id, "reussie");
      annoncer(`${installation.nom} est prêt`, image ? `${nomImage(image)} est installé.` : undefined);
      return;
    }
    majInstallation(id, { etape: suivante, heures, dernierSignal: "à l’instant" });
    avancer(id, fin);
  }, 1500);
}

export function echouer(id: string) {
  arreterMinuteurs();
  const modele = INSTALLATIONS["atelier-05"]?.signalement;
  majInstallation(id, { phase: "echec", etape: 3, heures: [heure(), heure(), heure()], dernierSignal: heure(), ...(modele ? { signalement: modele } : {}) });
  majAppareil(id, { etat: "echec" });
  issueActivite(id, "echec", modele?.message);
  annoncer(`L’installation ${de(etat.installations[id]?.nom || "l’appareil")} a échoué`, "Ouvrez le suivi pour savoir quoi faire.", "error");
}

export function cloturer(id: string) {
  arreterMinuteurs();
  majInstallation(id, { phase: "close" });
  majAppareil(id, { etat: "inconnu" });
  issueActivite(id, "cloturee", "Le résultat n’a pas été reçu.");
}

export function trancher(id: string, etatConstate: "installe" | "pret") {
  majAppareil(id, etatConstate === "installe" ? { etat: "installe", installeLe: `aujourd’hui à ${heure()}` } : { etat: "pret" });
  modifier((e) => {
    const installations = { ...e.installations };
    delete installations[id];
    return { installations };
  });
}

export function refaireInventaire(id: string) {
  majAppareil(id, { etat: "inventaire", vu: "à l’instant" });
  modifier((e) => {
    const installations = { ...e.installations };
    delete installations[id];
    return { installations };
  });
  minuter(() => {
    majAppareil(id, { etat: "pret" });
    annoncer("Inventaire terminé", "L’appareil est prêt à installer.");
  }, 3000);
}

/* -------------------------------------------------------------------- Images */

export function telecharger(image: Image) {
  modifier((e) => ({ images: [...e.images.filter((i) => i.id !== image.id), image] }));
  progresser(image.id);
}

/** Le téléchargement déjà commencé dans le parc d'exemple avance d'un point par seconde. */
window.setInterval(() => {
  const enCours = etat.images.find((i) => i.id === "proxmox-9" && i.etat === "telechargement");
  if (!enCours) return;
  const progres = (enCours.progres ?? 0) + 1;
  const { progres: _ancien, ...reste } = enCours;
  modifier((e) => ({ images: e.images.map((i) => (i.id !== enCours.id ? i : progres >= 100 ? { ...reste, etat: "prete" } : { ...i, progres })) }));
  if (progres >= 100) annoncer(`${nomImage(enCours)} est prêt`, "Vous pouvez l’installer sur un appareil.");
}, 1000);

function progresser(id: string) {
  minuter(() => {
    const image = etat.images.find((i) => i.id === id);
    if (!image || image.etat !== "telechargement") return;
    const progres = Math.min(100, (image.progres ?? 0) + 7);
    const fini = progres >= 100;
    modifier((e) => ({
      images: e.images.map((i) => {
        if (i.id !== id) return i;
        const { progres: _ancien, ...reste } = i;
        return fini ? { ...reste, etat: "prete", ajoutee: "à l’instant" } : { ...i, progres };
      }),
    }));
    if (fini) annoncer(`${nomImage(image)} est prêt`, "Vous pouvez l’installer sur un appareil.");
    else progresser(id);
  }, 450);
}
