/**
 * Historiques et détails d'exemple des appareils, pour les onglets « Matériel », « Disques » et « Activité ».
 * Tout est fictif. Les libellés et les règles reprennent ceux du moteur.
 */
import type { Appareil, Disque, Image, Installation, Modele } from "./donnees.ts";
import type { Operation } from "./magasin.ts";

/* ----------------------------------------------------------- Démarrages réseau */

export interface Demarrage {
  quand: string;
  /** Le menu proposé par TWT Deploy à ce moment-là. */
  menu: string;
  /** Ce que l’appareil a lancé, s’il l’a signalé. */
  lancee: string | null;
}

export interface Evenement {
  quand: string;
  message: string;
}

const DEMARRAGES: Record<string, Demarrage[]> = {
  "atelier-03": [
    { quand: "aujourd’hui à 10:02", menu: "Démarrage sur le disque", lancee: "Démarrage sur le disque" },
    { quand: "hier à 14:40", menu: "Test des disques", lancee: "Test des disques" },
    { quand: "18 novembre à 11:00", menu: "Installation", lancee: "Installation" },
    { quand: "18 novembre à 10:41", menu: "Inventaire du matériel", lancee: "Inventaire du matériel" },
  ],
  "atelier-05": [
    { quand: "aujourd’hui à 09:21", menu: "Installation", lancee: "Installation" },
    { quand: "20 décembre à 16:30", menu: "Inventaire du matériel", lancee: null },
  ],
};

const JOURNAL: Record<string, Evenement[]> = {
  "atelier-03": [
    { quand: "hier à 14:42", message: "Test des disques terminé." },
    { quand: "hier à 14:40", message: "Test des disques demandé par admin." },
    { quand: "18 novembre à 11:20", message: "Installation de Debian 13.8 terminée." },
    { quand: "18 novembre à 11:00", message: "Installation programmée par admin." },
    { quand: "18 novembre à 10:43", message: "Inventaire reçu." },
  ],
  "atelier-05": [
    { quand: "aujourd’hui à 09:36", message: "Installation en échec : le miroir de téléchargement n’a pas répondu." },
    { quand: "aujourd’hui à 09:18", message: "Installation programmée par admin." },
    { quand: "20 décembre à 16:32", message: "Inventaire reçu." },
  ],
};

export const demarragesDe = (id: string) => DEMARRAGES[id] ?? [{ quand: "à l’ajout", menu: "Inventaire du matériel", lancee: "Inventaire du matériel" }];
export const journalDe = (id: string) => JOURNAL[id] ?? [{ quand: "à l’ajout", message: "Inventaire reçu." }];

/* -------------------------------------------------------------------- Disques */

export type Note = "A" | "B" | "C" | "D" | "?";

export interface TestPasse {
  quand: string;
  test: string;
  note: Note;
  constats: string[];
}

/** Le conseil donné d’après la dernière note. */
export const CONSEILS: Record<Note, string> = {
  A: "Données de production avec sauvegarde.",
  B: "Stockage redondant, ou données sauvegardées ailleurs.",
  C: "Données jetables uniquement.",
  D: "Disque à remplacer.",
  "?": "Test incomplet. Relancez un test avant de décider.",
};

const TESTS: Record<string, TestPasse[]> = {
  "EX-4000-04": [
    { quand: "hier à 14:40", test: "Test SMART court", note: "C", constats: ["Plus de huit secteurs réalloués, stables pendant le test", "Plus de cinq ans de fonctionnement"] },
    { quand: "3 octobre", test: "Lecture de la surface", note: "B", constats: ["Secteurs réalloués, stables pendant le test"] },
  ],
  "EX-4000-03": [{ quand: "hier à 14:40", test: "Test SMART court", note: "B", constats: ["Autodiagnostic seul, sans lecture ni écriture complète"] }],
  "EX-512-03": [{ quand: "hier à 14:40", test: "Test SMART court", note: "B", constats: ["Autodiagnostic seul, sans lecture ni écriture complète"] }],
};

export const testsDe = (serie: string) => TESTS[serie] ?? [];

export interface DetailDisque {
  transport: string;
  rotatif: boolean;
  microprogramme: string;
  identite: string;
  wwid: string;
  smart: "Réussi" | "Échec" | "Indisponible";
  secteursEnAttente: number;
  erreursCrc: number;
  partitions: { nom: string; format: string; libelle: string; uuid: string }[];
}

export function detailDisque(d: Disque): DetailDisque {
  const nvme = d.chemin.includes("nvme");
  const linux = d.contenu?.startsWith("Debian") || d.contenu === "Fichiers Linux";
  return {
    transport: nvme ? "NVMe" : "SATA",
    rotatif: d.type === "Disque dur",
    microprogramme: nvme ? "EXA41" : "SC60",
    identite: "Numéro de série vérifié",
    wwid: `${nvme ? "eui" : "naa"}.0000000000${d.serie.replaceAll("-", "").toLowerCase()}`,
    smart: "Réussi",
    secteursEnAttente: 0,
    erreursCrc: 0,
    partitions: d.partitions.map((p, i) => ({
      nom: `${d.chemin}${nvme ? "p" : ""}${i + 1}`,
      format: /EFI/.test(p.contenu) ? "vfat" : /échange/.test(p.contenu) ? "swap" : /NTFS|Windows/.test(p.contenu) ? "ntfs" : linux ? "ext4" : "ext4",
      libelle: p.contenu.match(/«\s(.+)\s»/)?.[1] ?? "–",
      uuid: `0f3c-${d.serie.slice(-4)}-000${i + 1}`,
    })),
  };
}

/* ------------------------------------------------------------------ Matériel */

export interface Bloc {
  titre: string;
  lignes: { libelle: string; valeur: string }[];
}

/** Tout ce que le relevé contient en plus des trois cartes simples. */
export function detailMateriel(a: Appareil): Bloc[] {
  const xeon = a.processeur.includes("Xeon");
  const blocs: Bloc[] = [
    {
      titre: "Micrologiciel et noyau",
      lignes: [
        { libelle: "Fabricant", valeur: a.marque === "Dell" ? "Dell Inc." : a.marque },
        { libelle: "Version", valeur: "1.18.2" },
        { libelle: "Noyau du relevé", valeur: "6.12.63" },
      ],
    },
    {
      titre: "Processeur",
      lignes: [
        { libelle: "Architecture", valeur: "x86_64" },
        { libelle: "Sockets", valeur: "1" },
        { libelle: "Fréquence relevée", valeur: xeon ? "2 800 MHz" : "2 500 MHz" },
        { libelle: "Fréquence maximale", valeur: xeon ? "4 500 MHz" : "4 800 MHz" },
        { libelle: "Virtualisation", valeur: "VT-x" },
      ],
    },
    ...a.barrettes.map((b, i) => ({
      titre: `Barrette ${i + 1}`,
      lignes: [
        { libelle: "Emplacement", valeur: `DIMM ${i + 1}` },
        { libelle: "Capacité et type", valeur: b },
        { libelle: "Fabricant", valeur: "Exemple" },
        { libelle: "Référence", valeur: "M-EXEMPLE-16" },
      ],
    })),
    ...a.reseau.map((r, i) => ({
      titre: `Interface ${r.nom.toLowerCase()}`,
      lignes: [
        { libelle: "Nom", valeur: `eno${i + 1}` },
        { libelle: "Adresse IPv4", valeur: r.branche ? (a.ip ?? "–") : "–" },
        { libelle: "Pilote", valeur: /Broadcom/.test(r.modele) ? "tg3" : "e1000e" },
        { libelle: "MTU", valeur: "1500" },
      ],
    })),
    {
      titre: "Sorties vidéo",
      lignes: [
        { libelle: "VGA-1", valeur: "Non branchée" },
        { libelle: "DP-1", valeur: "Non branchée" },
      ],
    },
    {
      titre: "USB",
      lignes: [
        { libelle: "Concentrateur", valeur: "1d6b:0002, 480 Mbit/s" },
        { libelle: "Clavier", valeur: "0000:0001, 12 Mbit/s" },
      ],
    },
  ];
  return blocs;
}

/* -------------------------------------------- Situations de la maquette (M2) */

/** Ajoutés quand la maquette montre les modèles « sur mesure ». */
export const MODELES_SUR_MESURE: Modele[] = [
  {
    id: "plusieurs-disques", nom: "Serveur à plusieurs disques", famille: "debian", version: "Debian 13", compte: "atelier",
    resume: "Système sur le premier disque, les autres réunis en un seul volume de données.", modifie: "il y a 1 mois", utilisations: 2,
    surMesure: {
      disques: 2,
      resume: "Système sur le premier disque, les autres réunis en un seul volume (LVM).",
      preEffacement: true,
      reseau: ["Port réseau 1 : adresse fixe 192.0.2.40/24, passerelle 192.0.2.1", "Port réseau 2 : désactivé"],
    },
  },
];

/** Ajouté quand la maquette montre un modèle dont la version de Debian n’a plus d’image. */
export const MODELES_ANCIENS: Modele[] = [
  { id: "ancien", nom: "Ancien serveur web", famille: "debian", version: "Debian 12", compte: "atelier", resume: "Disque entier, adresse automatique (DHCP).", modifie: "il y a 8 mois", utilisations: 1 },
];

export const IMAGE_WINDOWS_SERVEUR: Image = {
  id: "windows-serveur", famille: "windows", version: "Server 2025", precision: "Standard", architecture: "Intel / AMD 64 bits",
  taille: "5,9 Go", etat: "prete", ajoutee: "il y a 1 mois", utilisations: 1, editions: ["Windows Server 2025 Standard", "Windows Server 2025 Datacenter"],
};

export const MODELE_WINDOWS_SERVEUR: Modele = {
  id: "serveur-windows", nom: "Serveur Windows", famille: "windows", version: "Windows Server 2025", compte: "",
  resume: "Windows Server 2025 Standard.", modifie: "il y a 1 mois", utilisations: 1,
};

/** Un modèle d’avant migration : le moteur le garde en lecture seule. */
export const MODELE_HISTORIQUE: Modele = {
  id: "historique", nom: "Serveur de 2024", famille: "debian", version: "Debian 12", compte: "atelier", resume: "Créé avec une ancienne version de TWT Deploy.", modifie: "il y a 2 ans", utilisations: 2, historique: true,
};

/** Ce que la page « Systèmes » montre quand tout ne se passe pas bien. */
export const TRANSFERTS: Image[] = [
  { id: "rocky-10", famille: "rocky", version: "10", architecture: "Intel / AMD 64 bits", taille: "", etat: "attente", ajoutee: "à l’instant", utilisations: 0 },
  { id: "windows-import", famille: "windows", version: "Server 2025", precision: "Évaluation, français", architecture: "Intel / AMD 64 bits", taille: "", etat: "preparation", erreur: "Vérification du fichier, puis extraction des éditions.", ajoutee: "à l’instant", utilisations: 0 },
  { id: "fedora-44", famille: "fedora", version: "44", architecture: "ARM 64 bits", taille: "", etat: "echec", erreur: "L’empreinte du fichier reçu ne correspond pas à celle de l’éditeur.", ajoutee: "hier", utilisations: 0 },
  { id: "rhel-9.9", famille: "rhel", version: "9.9", architecture: "Intel / AMD 64 bits", taille: "", etat: "echec", erreur: "Red Hat a refusé le jeton d’accès. Faites une nouvelle demande avec un jeton valable.", ajoutee: "hier", utilisations: 0 },
];

/* --------------------------------------------------------- Opérations en cours */

/** Une installation terminée, avec une étape que l’appareil n’a pas signalée et une que le serveur suppose. */
export const INSTALLATION_PASSEE: Installation = {
  phase: "reussie", etape: 8, heures: ["10:24", "10:25", "", "10:27", "10:37", "10:40", "10:42", "10:47", "10:48"],
  muettes: [2], supposees: [6], imageId: "debian-13", modeleId: "standard", disqueId: "nvme0n1", nom: "atelier-01",
  reseau: "Automatique (DHCP)", compte: "atelier", demandee: "12 décembre à 10:21", dernierSignal: "12 décembre à 10:48",
};

const journalEffacement = [
  "[10:03:11] Disque /dev/sda (mode=full) : 3815447 MB",
  "[10:03:12]   full (/dev/sda) : 0 / 3815447 MB (0%)",
  "[10:14:02]   full (/dev/sda) : 1602487 / 3815447 MB (42%)",
  "[10:14:02] Disque /dev/sdb (mode=partial) : terminé",
];

export const OPERATIONS_EXEMPLE: Record<"effacement" | "test" | "test-echec" | "test-attente", Operation> = {
  effacement: {
    type: "effacement", issue: "encours", demandee: "aujourd’hui à 10:02", apres: "Éteindre l’appareil",
    disques: [{ id: "sda", mode: "Complet : tout le disque", progres: 42 }, { id: "sdb", mode: "Rapide : début et fin du disque", progres: 100 }],
    etape: 3, heures: ["10:03", "10:03", "10:03"], dernierSignal: "il y a 8 s", journal: journalEffacement,
  },
  test: {
    type: "test", issue: "encours", demandee: "aujourd’hui à 10:02", apres: "Redémarrer l’appareil",
    disques: [
      { id: "nvme0n1", mode: "Court (SMART)", progres: 100, passe: 1 },
      { id: "sda", mode: "Lecture de la surface", progres: 37, passe: 1, blocs: 0, restant: "3\u00a0h\u00a050" },
      { id: "sdb", mode: "Lecture de la surface" },
    ],
    etape: 2, heures: ["10:03", "10:04"], dernierSignal: "il y a 8 s",
    journal: ["[10:04:30] /dev/nvme0n1 : test SMART court terminé", "[10:05:02] /dev/sda : lecture de la surface, passe 1", "[10:14:00] /dev/sda : 37 %, 0 bloc défectueux"],
  },
  "test-echec": {
    type: "test", issue: "echec", demandee: "aujourd’hui à 09:20", apres: "Redémarrer l’appareil",
    disques: [
      { id: "sda", mode: "Lecture de la surface", progres: 100, passe: 1, blocs: 0 },
      { id: "sdb", mode: "Lecture de la surface", progres: 61, passe: 1, blocs: 24 },
    ],
    etape: 2, heures: ["09:21", "09:22"], dernierSignal: "09:58",
    cause: "Le test s’est arrêté à l’étape « Tests des disques ».",
    journal: ["[09:22:10] /dev/sda : terminé, 0 bloc défectueux", "[09:58:41] /dev/sdb : erreur de lecture à 61 %", "[09:58:41] Tests des disques incomplets ou indéterminés"],
  },
  "test-attente": {
    type: "test", issue: "attente", demandee: "aujourd’hui à 10:13", apres: "Redémarrer l’appareil",
    disques: [{ id: "sda", mode: "Long (SMART)" }, { id: "sdb", mode: "Long (SMART)" }],
    etape: 0, heures: [], journal: [],
  },
};

/* ------------------------------------------------------------ Tâches du serveur */

export interface Tache {
  numero: number;
  libelle: string;
  etat: "attente" | "encours" | "reussie" | "echec" | "confirmation";
  message: string;
  quand: string;
  debut: string;
  fin?: string;
  progression?: number;
  journal: string[];
  /** Le serveur sait la relancer telle quelle. */
  relancable?: boolean;
  /** La page où poursuivre. */
  suite?: { libelle: string; vers: string };
}

export const TACHES: Tache[] = [
  {
    numero: 48, libelle: "Téléchargement des systèmes d’exploitation", etat: "encours", message: "Proxmox VE 9.2-1 : 64\u00a0%.", quand: "il y a 6 min",
    debut: "aujourd’hui à 10:08", progression: 64, journal: ["Téléchargement de l’image Proxmox VE 9.2-1", "1,1 Go reçus sur 1,7 Go"],
    suite: { libelle: "Voir les images", vers: "/systemes" },
  },
  {
    numero: 47, libelle: "Application du réseau PXE", etat: "reussie", message: "Le serveur a terminé l’application de la configuration PXE.", quand: "hier à 18:12",
    debut: "hier à 18:11", fin: "hier à 18:12", progression: 100, journal: ["Configuration écrite pour l’interface de démarrage", "Service réseau relancé et vérifié"],
    suite: { libelle: "Revenir aux réglages réseau", vers: "/reglages/demarrage-reseau" },
  },
  {
    numero: 46, libelle: "Redémarrage à distance", etat: "echec", message: "L’appareil n’a pas répondu.", quand: "hier à 17:45",
    debut: "hier à 17:44", fin: "hier à 17:45", journal: ["Connexion à 192.0.2.22 impossible", "Paquet de réveil envoyé, sans réponse"], relancable: true,
  },
  {
    numero: 45, libelle: "Publication du modèle dans Git", etat: "confirmation", message: "Le modèle « Serveur standard » a changé dans le dépôt depuis la dernière synchronisation.", quand: "hier à 11:30",
    debut: "hier à 11:30", journal: ["Version distante plus récente que la version connue"], suite: { libelle: "Choisir la version du modèle", vers: "/systemes/modeles/standard?montrer=git-conflit" },
  },
  {
    numero: 44, libelle: "Mise à jour de la liste des systèmes", etat: "reussie", message: "Catalogue à jour.", quand: "hier à 04:00",
    debut: "hier à 04:00", fin: "hier à 04:01", progression: 100, journal: ["Liste des versions relue", "9 familles de systèmes"],
  },
  {
    numero: 43, libelle: "Préparation d’un média", etat: "reussie", message: "Image prête pour PXE.", quand: "il y a 2 mois",
    debut: "4 octobre à 09:02", fin: "4 octobre à 09:19", progression: 100, journal: ["Empreinte SHA-256 vérifiée", "Image d’installation extraite"],
  },
];
