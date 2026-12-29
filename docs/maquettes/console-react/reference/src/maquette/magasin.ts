/**
 * État de la maquette, en mémoire : recharger la page remet le parc d'exemple.
 * Aucun appel réseau. Les délais simulent ceux du moteur, en plus court.
 */
import { createKumoToastManager } from "@cloudflare/kumo";
import { useSyncExternalStore } from "react";
import {
  ACTIVITES, APPAREILS, IMAGES, INSTALLATIONS, MODELES, NOTIFICATIONS, etapesDe, famille, etapeEffacement,
  type Activite, type Appareil, type Etat, type Image, type Installation, type Issue, type Modele, type Notification,
} from "./donnees.ts";
import { IMAGE_WINDOWS_SERVEUR, INSTALLATION_PASSEE, MODELES_ANCIENS, MODELES_SUR_MESURE, MODELE_HISTORIQUE, MODELE_WINDOWS_SERVEUR, OPERATIONS_EXEMPLE, TRANSFERTS } from "./exemples.ts";

export type Parc = "exemple" | "vide";
export type ChoixTheme = "systeme" | "clair" | "sombre";

/** Où en est une demande de redémarrage ou d’arrêt. La console ne reçoit jamais de confirmation de l’appareil. */
export type PhaseDemande = "file" | "envoi" | "envoyee" | "agent" | "echec";

export interface Demande {
  /** Ce que TWT Deploy fera au prochain démarrage par le réseau. */
  libelle: string;
  explication: string;
  phase?: PhaseDemande;
}

export const PHASES_DEMANDE: Record<PhaseDemande, string> = {
  file: "La commande attend le service de traitement.",
  envoi: "Le serveur contacte l’appareil.",
  agent: "L’appareil recevra l’instruction à son prochain contact.",
  echec: "Elle n’a pas pu être transmise à l’appareil.",
  envoyee: "Commande envoyée. La console ne reçoit pas de confirmation de l’appareil : sans réaction, faites-le à la main.",
};

/** Des situations que la maquette ne montre que sur demande, avec `?montrer=…` dans l’adresse. */
export type Montrer = "dhcp" | "ansible" | "sur-mesure" | "modele-ancien" | "windows-serveur" | "changement" | "effacement" | "test" | "test-echec" | "test-attente" | "tache-lente" | "reseau-partiel" | "alpine" | "commande-echec"
  | "transferts" | "service-echec" | "proxmox-port" | "modeles-nombreux" | "modele-historique" | "git-conflit" | "playbook-attente"
  | "arrivee" | "arrivee-echec" | "reseau-coupe" | "port-occupe" | "console-proxy";

/** Un effacement ou un test de disques. L’installation a son propre suivi. */
export interface Operation {
  type: "effacement" | "test";
  issue: Issue;
  demandee: string;
  /** Ce que fera l’appareil ensuite, en clair. */
  apres: string;
  disques: { id: string; mode: string; progres?: number; passe?: number; blocs?: number; restant?: string }[];
  /** Étape en cours ; les précédentes sont terminées. */
  etape: number;
  heures: string[];
  dernierSignal?: string;
  journal: string[];
  /** Ce que le moteur signale quand l’opération s’arrête. */
  cause?: string;
}

export const ETAPES_OPERATION: Record<Operation["type"], string[]> = {
  effacement: ["Démarrage de l’appareil", "Préparation de l’effacement", "Lancement du programme d’effacement", "Effacement des disques", "Disques effacés", "Effacement terminé, extinction de l’appareil"],
  test: ["Démarrage de l’appareil", "Préparation des tests", "Tests des disques", "Tests terminés", "Résultats disponibles"],
};
/** L’étape pendant laquelle les disques sont lus ou écrits. */
const ETAPE_LONGUE: Record<Operation["type"], number> = { effacement: 3, test: 2 };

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
  montrer: Montrer[];
  operations: Record<string, Operation>;
}

const depart = (parc: Parc): Pick<EtatMaquette, "parc" | "appareils" | "images" | "installations" | "activites" | "notifications" | "demandes" | "operations" | "montrer"> =>
  parc === "exemple"
    ? { parc, appareils: APPAREILS, images: IMAGES, installations: INSTALLATIONS, activites: ACTIVITES, notifications: NOTIFICATIONS, demandes: {}, operations: {}, montrer: [] }
    : { parc, appareils: [], images: IMAGES.slice(0, 1), installations: {}, activites: [], notifications: [], demandes: {}, operations: {}, montrer: [] };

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

/** Ce que l’appareil fait sur le réseau, quand on le sait : il n’existe pas de signal « en ligne ». */
export const presence = (a: Appareil): string | undefined =>
  a.secours ? "Mode récupération" : a.attente !== undefined ? `Allumé, attend une instruction, s’éteint dans ${a.attente}\u00a0min` : a.eteint ? "Éteint après l’attente" : undefined;

export const nomImage = (i: Pick<Image, "famille" | "version">): string => `${famille(i.famille).nom} ${i.version}`;

/** « de Debian », « d’Ubuntu ». */
export const de = (nom: string): string => (/^[AEIOUYÉÈ]/i.test(nom) ? `d’${nom}` : `de ${nom}`);

export const trouverImage = (id: string | undefined) => etat.images.find((i) => i.id === id) ?? IMAGES.find((i) => i.id === id);

/* ---------------------------------------------------------------------- Parc */

export function changerParc(parc: Parc) {
  arreter(minuteurs);
  arreter(simulations);
  tests.clear();
  const montrer = etat.montrer;
  modifier(depart(parc));
  if (parc === "exemple") montrerSituations(montrer);
}

export function majAppareil(id: string, changement: Partial<Appareil>) {
  modifier((e) => ({ appareils: e.appareils.map((a) => (a.id === id ? { ...a, ...changement } : a)) }));
}

export function faireApparaitre() {
  const nouveau = APPAREILS.find((a) => a.id === "02-00-00-00-00-07");
  if (!nouveau || etat.appareils.some((a) => a.id === nouveau.id)) return;
  modifier((e) => ({ appareils: [{ ...nouveau, etat: "inventaire", vu: "à l’instant" }, ...e.appareils] }));
  annoncer("Un appareil est apparu", "Lenovo ThinkCentre M720q. TWT Deploy lit son matériel.", "info");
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

const phaser = (id: string, phase: PhaseDemande) =>
  modifier((e) => (e.demandes[id] ? { demandes: { ...e.demandes, [id]: { ...e.demandes[id], phase } } } : {}));

/** Une commande passe par le service de traitement : s’il est arrêté, elle reste en file. */
export function commander(id: string, libelle: string, explication: string) {
  const attend = etat.appareils.find((a) => a.id === id)?.attente !== undefined;
  demander(id, { libelle, explication, phase: attend ? "agent" : "file" });
  if (attend || etat.traitementArrete) return;
  minuter(() => phaser(id, "envoi"), 1500);
  minuter(() => phaser(id, "envoyee"), 3500);
}

/* ------------------------------------------------------- Situations à montrer */

export function montrerSituations(liste: Montrer[]) {
  const nouvelles = liste.filter((m) => !etat.montrer.includes(m));
  if (nouvelles.length === 0) return;
  modifier((e) => {
    let { appareils, images, modeles, installations, operations, activites, demandes } = e;
    for (const m of nouvelles) {
      if (m === "dhcp") appareils = appareils.map((a) => (a.id === "atelier-01" ? { ...a, reservation: a.ip ?? "" } : a));
      if (m === "sur-mesure") modeles = [...modeles, ...MODELES_SUR_MESURE];
      if (m === "modele-ancien") modeles = [...modeles, ...MODELES_ANCIENS];
      if (m === "ansible") installations = { ...installations, "atelier-01": INSTALLATION_PASSEE };
      if (m === "effacement" || m === "test" || m === "test-echec" || m === "test-attente") {
        const exemple = OPERATIONS_EXEMPLE[m];
        operations = { ...operations, "atelier-03": exemple };
        const etatVoulu: Etat = exemple.issue === "echec" ? "echec" : exemple.type === "effacement" ? "effacement" : "diagnostic";
        appareils = appareils.map((a) => (a.id === "atelier-03" ? { ...a, etat: etatVoulu } : a));
        activites = [{ id: `op-${m}`, type: exemple.type === "effacement" ? "Effacement" : "Test de disque", titre: exemple.type === "effacement" ? "Effacement de 2 disques" : "Test de 3 disques", appareil: "atelier-03", issue: exemple.issue, quand: "il y a 12 min", exact: exemple.demandee }, ...activites];
      }
      if (m === "commande-echec") demandes = { ...demandes, "atelier-03": { libelle: "Échec de la commande de redémarrage", explication: "", phase: "echec" } };
      if (m === "transferts") images = [...TRANSFERTS, ...images.map((i): Image => (i.id === "ubuntu-26" ? { ...i, etat: "manquant" } : i))];
      if (m === "proxmox-port") images = images.map((i): Image => (i.id === "proxmox-9" ? { ...i, etat: "echec", erreur: "Il a été préparé pour l’ancienne adresse de la console. Préparez-le de nouveau." } : i));
      if (m === "modele-historique") modeles = [...modeles, MODELE_HISTORIQUE];
      if (m === "modeles-nombreux") modeles = [...modeles, ...Array.from({ length: 61 }, (_, n): Modele => ({ ...MODELES[0]!, id: `salle-${n + 1}`, nom: `Salle ${String(n + 1).padStart(2, "0")}`, modifie: "il y a 1 mois" }))];
      if (m === "windows-serveur") {
        images = [...images, IMAGE_WINDOWS_SERVEUR];
        modeles = [...modeles, MODELE_WINDOWS_SERVEUR];
      }
    }
    return { montrer: [...e.montrer, ...nouvelles], appareils, images, modeles, installations, operations, activites, demandes };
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
  const windows = choix.imageId.startsWith("windows");
  const expire = new Date(Date.now() + 3_600_000).toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
  const installation: Installation = { ...choix, ...(avant ? { avant } : {}), ...(windows ? { expire } : {}), phase: "attente", etape: -1, heures: [], demandee: `aujourd’hui à ${heure()}` };
  const image = trouverImage(choix.imageId);
  modifier((e) => ({
    installations: { ...e.installations, [id]: installation },
    // Le nom saisi pour Windows est celui de l’ordinateur dans Windows : la fiche garde le sien.
    appareils: e.appareils.map((a) => (a.id === id ? { ...a, ...(windows ? {} : { nom: choix.nom }), etat: "programmee", image: choix.imageId, ...(choix.modeleId ? { modeleId: choix.modeleId } : {}) } : a)),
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

/** Une minuterie par appareil : annuler un test ne doit pas laisser l’ancienne terminer le suivant. */
const tests = new Map<string, number>();

/** L’appareil après destruction de ces disques : ils sont vides, plus aucun système n’est noté installé. */
function videDe(a: Appareil, disques: string[]): Appareil {
  const { installeLe: _installe, image: _image, modeleId: _modele, ...reste } = a;
  return { ...reste, disques: a.disques.map((d) => (disques.includes(d.id) ? { ...d, contenu: null, partitions: [], systeme: false } : d)) };
}

const enEtat = (id: string, attendu: Etat) => etat.appareils.find((a) => a.id === id)?.etat === attendu;

const majOperation = (id: string, changement: (o: Operation) => Partial<Operation>) =>
  modifier((e) => {
    const o = e.operations[id];
    return o ? { operations: { ...e.operations, [id]: { ...o, ...changement(o) } } } : {};
  });

const issueOperation = (id: string, issue: Issue) => {
  const type = etat.operations[id]?.type === "effacement" ? "Effacement" : "Test de disque";
  modifier((e) => {
    const cible = e.activites.find((a) => a.appareil === id && a.type === type && (a.issue === "attente" || a.issue === "encours"));
    return { activites: e.activites.map((a) => (a === cible ? { ...a, issue } : a)) };
  });
  majOperation(id, () => ({ issue }));
};

const APRES: Record<string, string> = {
  redemarrer: "Redémarrer l’appareil", eteindre: "Éteindre l’appareil", attendre: "Attendre une instruction",
};

/** L’appareil attend déjà : l’opération part tout de suite. Sinon, à son prochain démarrage par le réseau. */
function lancer(id: string, type: Operation["type"], choix: Record<string, string>, apres: string, titre: string, ecrit: boolean) {
  const avant = etat.appareils.find((a) => a.id === id);
  const attendait = avant?.attente !== undefined;
  // La règle du moteur pour « Automatique » : l’écran de suivi annonce ce qui se passera vraiment.
  const ensuite = apres !== "auto" ? apres : attendait ? "attendre" : !ecrit && avant?.etat === "installe" ? "redemarrer" : "eteindre";
  const operation: Operation = {
    type, issue: "attente", demandee: `aujourd’hui à ${heure()}`, apres: APRES[ensuite] ?? ensuite, etape: 0, heures: [], journal: [],
    disques: Object.entries(choix).map(([disqueId, mode]) => ({ id: disqueId, mode })),
  };
  modifier((e) => ({
    operations: { ...e.operations, [id]: operation },
    appareils: e.appareils.map((a) => (a.id === id ? { ...a, etat: type === "effacement" ? "effacement" : "diagnostic" } : a)),
    activites: [{ id: `d-${Date.now()}`, type: type === "effacement" ? "Effacement" : "Test de disque", titre, appareil: id, issue: "attente", quand: "à l’instant", exact: `aujourd’hui à ${heure()}` }, ...e.activites],
  }));
  demander(id, null);

  let tour = 0;
  const avancer = () => {
    if (!enEtat(id, type === "effacement" ? "effacement" : "diagnostic")) return;
    tour += 1;
    if (tour === 1) {
      issueOperation(id, "encours");
      // Un test qui écrit détruit les données dès qu’il commence.
      if (ecrit) majAppareil(id, videDe(etat.appareils.find((a) => a.id === id)!, Object.keys(choix)));
    }
    const progres = Math.min(100, tour * 12);
    majOperation(id, (o) => ({
      etape: ETAPE_LONGUE[type], heures: Array.from({ length: ETAPE_LONGUE[type] }, () => heure()), dernierSignal: "à l’instant",
      disques: o.disques.map((d) => ({ ...d, progres, ...(type === "test" ? { passe: 1, blocs: 0, restant: `${Math.max(1, 9 - tour)} min` } : {}) })),
      journal: [...o.journal, `[${heure()}] ${type === "effacement" ? "Effacement" : "Lecture"} : ${progres} %`],
    }));
    if (progres < 100) {
      tests.set(id, minuter(avancer, 900));
      return;
    }
    tests.delete(id);
    issueOperation(id, "reussie");
    majOperation(id, () => ({ etape: ETAPES_OPERATION[type].length, heures: ETAPES_OPERATION[type].map(() => heure()) }));
    if (type === "effacement") {
      modifier((e) => ({ appareils: e.appareils.map((a) => (a.id === id ? { ...videDe(a, Object.keys(choix)), etat: "pret", precision: "Disques effacés" } : a)) }));
      annoncer("Effacement terminé", "Les disques choisis sont vides.");
    } else {
      majAppareil(id, { etat: "pret" });
      annoncer("Test terminé", "Les résultats sont dans l’onglet Disques.");
    }
  };
  window.clearTimeout(tests.get(id));
  tests.set(id, minuter(avancer, attendait ? 300 : 2500));
}

export const effacer = (id: string, choix: Record<string, string>, apres: string, titre: string) => lancer(id, "effacement", choix, apres, titre, false);

/** `ecrit` : un test en écriture, qui détruit les données des disques choisis. */
export const tester = (id: string, choix: Record<string, string>, apres: string, titre: string, ecrit = false) => lancer(id, "test", choix, apres, titre, ecrit);

function interrompre(id: string) {
  window.clearTimeout(tests.get(id));
  tests.delete(id);
}

export function annulerTest(id: string) {
  interrompre(id);
  issueOperation(id, "annulee");
  majAppareil(id, { etat: "pret" });
}

/** Clôturer n’arrête rien sur l’appareil : TWT Deploy cesse seulement d’attendre. */
export function cloturerOperation(id: string) {
  interrompre(id);
  issueOperation(id, "cloturee");
  majAppareil(id, { etat: "inconnu" });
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
