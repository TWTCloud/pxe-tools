/**
 * État de la maquette, en mémoire : recharger la page remet le parc d'exemple.
 * Aucun appel réseau. Les délais simulent ceux du moteur, en plus court.
 */
import { createKumoToastManager } from "@cloudflare/kumo";
import { useSyncExternalStore } from "react";
import {
  ACTIVITES, APPAREILS, IMAGES, INSTALLATIONS, MODELES, NOTIFICATIONS, etapesDe, famille, etapeEffacement,
  type Activite, type Appareil, type Etat, type Image, type Installation, type Modele, type Notification,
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
  arreter(minuteurs);
  arreter(simulations);
  tests.clear();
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
/** À part : relancer une simulation d’installation ne doit pas figer le reste. */
const simulations = new Set<number>();

function minuter(action: () => void, delai: number, groupe = minuteurs) {
  const minuteur = window.setTimeout(() => {
    groupe.delete(minuteur);
    action();
  }, delai);
  groupe.add(minuteur);
  return minuteur;
}

function arreter(groupe: Set<number>) {
  groupe.forEach((m) => window.clearTimeout(m));
  groupe.clear();
}

const heure = () => new Date().toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });

const majInstallation = (id: string, changement: Partial<Installation>) =>
  modifier((e) => {
    const installation = e.installations[id];
    return installation ? { installations: { ...e.installations, [id]: { ...installation, ...changement } } } : {};
  });

export function programmer(id: string, choix: Pick<Installation, "imageId" | "modeleId" | "disqueId" | "nom" | "reseau" | "compte">) {
  // Le serveur n’a qu’une affectation Windows : la nouvelle remplace l’ancienne.
  if (choix.imageId.startsWith("windows"))
    for (const [autre, i] of Object.entries(etat.installations))
      if (autre !== id && i.imageId.startsWith("windows") && i.phase === "attente") annulerInstallation(autre, "Remplacée par une autre installation Windows.");
  const appareil = etat.appareils.find((a) => a.id === id);
  const avant = appareil && { etat: appareil.etat, nom: appareil.nom, image: appareil.image, modeleId: appareil.modeleId };
  const installation: Installation = { ...choix, ...(avant ? { avant } : {}), phase: "attente", etape: -1, heures: [], demandee: `aujourd’hui à ${heure()}` };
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

export function annulerInstallation(id: string, detail = "Annulée avant le démarrage de l’appareil. Rien n’a été modifié.") {
  const avant = etat.installations[id]?.avant;
  issueActivite(id, "annulee", detail);
  modifier((e) => {
    const installations = { ...e.installations };
    delete installations[id];
    return {
      installations,
      appareils: e.appareils.map((a) => {
        if (a.id !== id) return a;
        if (!avant) return { ...a, etat: "pret" };
        const { image: _image, modeleId: _modele, ...reste } = a;
        return { ...reste, etat: avant.etat, nom: avant.nom, ...(avant.image ? { image: avant.image } : {}), ...(avant.modeleId ? { modeleId: avant.modeleId } : {}) };
      }),
    };
  });
}

/** Simule l'appareil qui démarre par le réseau, puis avance d'étape en étape. */
export function demarrerSimulation(id: string, fin: "reussite" | "echec" = "reussite") {
  arreter(simulations);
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
    const etapes = etapesDe(installation.imageId);
    if (fin === "echec" && installation.etape >= etapeEffacement(installation.imageId)) {
      echouer(id);
      return;
    }
    const suivante = installation.etape + 1;
    const heures = [...installation.heures, heure()];
    if (suivante >= etapes.length - 1) {
      majInstallation(id, { phase: "reussie", etape: etapes.length - 1, heures: [...heures, heure()] });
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
  }, 1500, simulations);
}

export function echouer(id: string) {
  arreter(simulations);
  const modele = INSTALLATIONS["atelier-05"]?.signalement;
  const rupture = etapeEffacement(etat.installations[id]?.imageId);
  majInstallation(id, { phase: "echec", etape: rupture, heures: Array.from({ length: rupture }, heure), dernierSignal: heure(), ...(modele ? { signalement: modele } : {}) });
  majAppareil(id, { etat: "echec" });
  issueActivite(id, "echec", modele?.message);
  annoncer(`L’installation ${de(etat.installations[id]?.nom || "l’appareil")} a échoué`, "Ouvrez le suivi pour savoir quoi faire.", "error");
}

export function cloturer(id: string) {
  arreter(simulations);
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

/* --------------------------------------------------------- Effacement et test */

/** Une minuterie de test par appareil : annuler un test ne doit pas laisser l’ancienne terminer le suivant. */
const tests = new Map<string, number>();

const journaliser = (id: string, type: "Effacement" | "Test de disque", titre: string) => {
  const ligne: Activite = { id: `d-${Date.now()}`, type, titre, appareil: id, issue: "encours", quand: "à l’instant", exact: `aujourd’hui à ${heure()}` };
  modifier((e) => ({ activites: [ligne, ...e.activites] }));
  return (issue: Activite["issue"]) => modifier((e) => ({ activites: e.activites.map((a) => (a.id === ligne.id ? { ...a, issue } : a)) }));
};

/** L’appareil après destruction de ces disques : ils sont vides, plus aucun système n’est noté installé. */
function videDe(a: Appareil, disques: string[]): Appareil {
  const { installeLe: _installe, image: _image, modeleId: _modele, ...reste } = a;
  return { ...reste, disques: a.disques.map((d) => (disques.includes(d.id) ? { ...d, contenu: null, partitions: [], systeme: false } : d)) };
}

const enEtat = (id: string, attendu: Etat) => etat.appareils.find((a) => a.id === id)?.etat === attendu;

export function effacer(id: string, disques: string[], titre: string) {
  majAppareil(id, { etat: "effacement" });
  demander(id, null);
  const finir = journaliser(id, "Effacement", titre);
  minuter(() => {
    if (!enEtat(id, "effacement")) return;
    modifier((e) => ({ appareils: e.appareils.map((a) => (a.id === id ? { ...videDe(a, disques), etat: "pret", precision: "Disques effacés" } : a)) }));
    finir("reussie");
    annoncer("Effacement terminé", "Les disques choisis sont vides.");
  }, 8000);
}

/** `ecrits` : les disques qu’un test en écriture détruit dès qu’il commence. */
export function tester(id: string, titre: string, ecrits: string[] = []) {
  modifier((e) => ({ appareils: e.appareils.map((a) => (a.id === id ? { ...(ecrits.length ? videDe(a, ecrits) : a), etat: "diagnostic" } : a)) }));
  demander(id, null);
  const finir = journaliser(id, "Test de disque", titre);
  window.clearTimeout(tests.get(id));
  tests.set(id, minuter(() => {
    tests.delete(id);
    if (!enEtat(id, "diagnostic")) return;
    majAppareil(id, { etat: "pret" });
    finir("reussie");
    annoncer("Test terminé", "Le résultat est dans l’activité.");
  }, 8000));
}

export function annulerTest(id: string) {
  window.clearTimeout(tests.get(id));
  tests.delete(id);
  majAppareil(id, { etat: "pret" });
  modifier((e) => ({ activites: e.activites.map((a) => (a.appareil === id && a.type === "Test de disque" && a.issue === "encours" ? { ...a, issue: "annulee" } : a)) }));
}

/* -------------------------------------------------------------------- Images */

export function telecharger(image: Image) {
  modifier((e) => ({ images: [...e.images.filter((i) => i.id !== image.id), { ...image, etat: "attente" }] }));
  minuter(() => {
    modifier((e) => ({ images: e.images.map((i) => (i.id === image.id && i.etat === "attente" ? { ...i, etat: "telechargement" } : i)) }));
    progresser(image.id);
  }, 1500);
}

/** La suppression passe par une tâche du serveur : elle n’est pas immédiate. */
export function supprimerImage(id: string) {
  modifier((e) => ({ images: e.images.map((i) => (i.id === id ? { ...i, etat: "suppression" } : i)) }));
  minuter(() => modifier((e) => ({ images: e.images.filter((i) => i.id !== id) })), 2500);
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
