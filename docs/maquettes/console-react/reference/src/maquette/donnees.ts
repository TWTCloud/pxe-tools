/**
 * Données d'exemple. Tout est fictif : adresses 192.0.2.0/24, MAC 02:00:00:00:00:xx.
 * Les états et les étapes reprennent ceux du moteur (voir NOTES.md pour la correspondance).
 */
import almalinux from "./assets/logos/almalinux.svg";
import alpine from "./assets/logos/alpine-brandmark.svg";
import centos from "./assets/logos/centos.svg";
import debian from "./assets/logos/debian.svg";
import fedora from "./assets/logos/fedora.svg";
import proxmox from "./assets/logos/proxmox.svg";
import redhat from "./assets/logos/red-hat.svg";
import rocky from "./assets/logos/rocky.svg";
import ubuntu from "./assets/logos/ubuntu.svg";
import windows from "./assets/logos/windows-11.png";
import type { ReglagesModele } from "./recette.ts";

/* ------------------------------------------------------------------- Heures */

/** Les exemples sont écrits comme s'il était 10:14, puis décalés vers l'heure réelle. */
const REFERENCE = 10 * 60 + 14;

const decaler = (hhmm: string): Date => {
  const [h = 0, m = 0] = hhmm.split(":").map(Number);
  return new Date(Date.now() - (REFERENCE - (h * 60 + m)) * 60_000);
};

const heure = (hhmm: string): string => decaler(hhmm).toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });

const jour = (hhmm: string): string => {
  const memeJour = decaler(hhmm).toDateString() === new Date().toDateString();
  return `${memeJour ? "aujourd’hui" : "hier"} à ${heure(hhmm)}`;
};

/* ---------------------------------------------------------------- Systèmes */

export type Famille =
  | "debian"
  | "ubuntu"
  | "windows"
  | "proxmox"
  | "fedora"
  | "almalinux"
  | "rocky"
  | "centos"
  | "rhel"
  | "alpine";

export interface FamilleSysteme {
  id: Famille;
  nom: string;
  logo: string;
  /** Une phrase pour quelqu'un qui ne connaît pas ce système. */
  usage: string;
  editeur: string;
  /** Le moteur demande un micrologiciel UEFI pour tous les systèmes sauf Debian. */
  uefi: boolean;
}

export const FAMILLES: FamilleSysteme[] = [
  { id: "debian", nom: "Debian", logo: debian, usage: "Stable et polyvalent. Un bon premier choix pour un serveur.", editeur: "Projet Debian", uefi: false },
  { id: "ubuntu", nom: "Ubuntu Server", logo: ubuntu, usage: "Très documenté, mis à jour pendant cinq ans.", editeur: "Canonical", uefi: true },
  { id: "windows", nom: "Windows", logo: windows, usage: "Pour un poste de travail. Demande une licence Microsoft.", editeur: "Microsoft", uefi: true },
  { id: "proxmox", nom: "Proxmox VE", logo: proxmox, usage: "Pour faire tourner plusieurs machines virtuelles.", editeur: "Proxmox", uefi: true },
  { id: "fedora", nom: "Fedora Server", logo: fedora, usage: "Des logiciels récents, une nouvelle version tous les six mois.", editeur: "Projet Fedora", uefi: true },
  { id: "almalinux", nom: "AlmaLinux", logo: almalinux, usage: "Compatible Red Hat, gratuit, suivi pendant dix ans.", editeur: "AlmaLinux OS Foundation", uefi: true },
  { id: "rocky", nom: "Rocky Linux", logo: rocky, usage: "Compatible Red Hat, gratuit, suivi pendant dix ans.", editeur: "RESF", uefi: true },
  { id: "centos", nom: "CentOS Stream", logo: centos, usage: "La version de préparation de Red Hat Enterprise Linux.", editeur: "Projet CentOS", uefi: true },
  { id: "rhel", nom: "Red Hat Enterprise Linux", logo: redhat, usage: "Pour les entreprises. Demande un compte Red Hat.", editeur: "Red Hat", uefi: true },
];

export const LOGO_ALPINE = alpine;

export const famille = (id: Famille): FamilleSysteme =>
  FAMILLES.find((f) => f.id === id) ?? { id: "alpine", nom: "Alpine Linux", logo: alpine, usage: "", editeur: "Alpine", uefi: false };

export type EtatImage = "attente" | "telechargement" | "preparation" | "prete" | "desactivee" | "suppression" | "manquant" | "echec";

export interface Image {
  id: string;
  famille: Famille;
  version: string;
  precision?: string;
  architecture: string;
  taille: string;
  etat: EtatImage;
  progres?: number;
  ajoutee: string;
  utilisations: number;
  /** Ce que dit le serveur d’un échec ou d’une préparation. */
  erreur?: string;
  /** Les éditions trouvées dans un fichier Windows. */
  editions?: string[];
  /** La tâche du serveur qui s’en occupe. */
  tache?: number;
}

export const IMAGES: Image[] = [
  { id: "debian-13", famille: "debian", version: "13.8", precision: "Trixie", architecture: "Intel / AMD 64 bits", taille: "820 Mo", etat: "prete", ajoutee: "il y a 3 semaines", utilisations: 14 },
  { id: "ubuntu-26", famille: "ubuntu", version: "26.04.1 LTS", architecture: "Intel / AMD 64 bits", taille: "3,1 Go", etat: "prete", ajoutee: "il y a 5 jours", utilisations: 3 },
  { id: "windows-11", famille: "windows", version: "11 25H2", precision: "Professionnel, français", architecture: "Intel / AMD 64 bits", taille: "7,2 Go", etat: "prete", ajoutee: "il y a 2 mois", utilisations: 6, editions: ["Windows 11 Famille", "Windows 11 Professionnel", "Windows 11 Éducation"] },
  { id: "proxmox-9", famille: "proxmox", version: "9.2-1", architecture: "Intel / AMD 64 bits", taille: "1,7 Go", etat: "telechargement", progres: 64, ajoutee: "à l’instant", utilisations: 1, tache: 48 },
];

/** La taille n’est connue avant le téléchargement que pour Red Hat. */
export interface VersionCatalogue {
  version: string;
  precision?: string;
  taille?: string;
  /** Téléchargée par PXE Tools, même si le reste de la famille demande un fichier. */
  libre?: boolean;
  /** Retirée des téléchargements courants par son éditeur : rangée à part. */
  archive?: boolean;
}

export interface EntreeCatalogue {
  famille: Famille;
  recommandee: VersionCatalogue;
  autres: (VersionCatalogue & { precision: string })[];
  /** Ce que la personne doit fournir elle-même avant l'ajout. */
  besoin?: "iso-microsoft" | "compte-redhat";
}

export const CATALOGUE: EntreeCatalogue[] = [
  { famille: "debian", recommandee: { version: "13.8", precision: "Trixie" }, autres: [{ version: "12.15", precision: "Bookworm, version précédente" }, { version: "14", precision: "Forky, version de test" }, { version: "sid", precision: "Version instable, change chaque jour" }, { version: "13.7", precision: "Trixie", archive: true }, { version: "12.14", precision: "Bookworm", archive: true }, { version: "11.11", precision: "Bullseye", archive: true }] },
  { famille: "ubuntu", recommandee: { version: "26.04.1 LTS" }, autres: [{ version: "24.04.5 LTS", precision: "Version précédente" }, { version: "22.04.5 LTS", precision: "Ancienne version" }, { version: "25.10", precision: "Questing", archive: true }] },
  { famille: "windows", recommandee: { version: "11 25H2" }, autres: [{ version: "Server 2025", precision: "Évaluation de 180 jours", libre: true }, { version: "Server 2022", precision: "Évaluation de 180 jours", libre: true }], besoin: "iso-microsoft" },
  { famille: "proxmox", recommandee: { version: "9.2-1" }, autres: [] },
  { famille: "fedora", recommandee: { version: "44" }, autres: [{ version: "43", precision: "Version précédente" }] },
  { famille: "almalinux", recommandee: { version: "10" }, autres: [{ version: "9", precision: "Version précédente" }] },
  { famille: "rocky", recommandee: { version: "10" }, autres: [{ version: "9", precision: "Version précédente" }] },
  { famille: "centos", recommandee: { version: "10" }, autres: [{ version: "9", precision: "Version précédente" }] },
  { famille: "rhel", recommandee: { version: "9.9", taille: "15,1 Go" }, autres: [{ version: "9.8", precision: "Version précédente", taille: "14,5 Go" }], besoin: "compte-redhat" },
];

/* ----------------------------------------------------------------- Modèles */

export interface Modele {
  id: string;
  nom: string;
  famille: Famille;
  version: string;
  /** Vide pour Windows : le compte se crée au moment d’installer. */
  compte: string;
  resume: string;
  modifie: string;
  utilisations: number;
  /**
   * Un modèle « sur mesure » décide lui-même des disques et des partitions, et peut effacer d’autres disques
   * avant d’installer. L’assistant l’affiche, il ne le modifie pas.
   */
  surMesure?: { disques: number; resume: string; preEffacement: boolean; reseau: string[] };
  /** Une fois modifiés dans la maquette ; sinon ceux d’exemple (`recette.ts`). */
  reglages?: ReglagesModele;
  /** Données d’avant migration : lisibles, plus modifiables. */
  historique?: boolean;
}

export const MODELES: Modele[] = [
  { id: "standard", nom: "Serveur standard", famille: "debian", version: "Debian 13", compte: "atelier", resume: "Disque entier, adresse automatique (DHCP), accès SSH.", modifie: "il y a 3 semaines", utilisations: 11 },
  { id: "stockage", nom: "Serveur de fichiers", famille: "debian", version: "Debian 13", compte: "atelier", resume: "Système sur le premier disque, les autres disques restent intacts.", modifie: "il y a 2 mois", utilisations: 3 },
  { id: "poste", nom: "Poste de bureau", famille: "windows", version: "Windows 11", compte: "", resume: "Windows 11 Professionnel.", modifie: "il y a 2 mois", utilisations: 6 },
];

/* --------------------------------------------------------------- Appareils */

export type Etat =
  | "attendu"
  | "inventaire"
  | "pret"
  | "programmee"
  | "installation"
  | "installe"
  | "echec"
  | "effacement"
  | "diagnostic"
  | "inconnu"
  | "aInventorier";

export interface Partition {
  nom: string;
  contenu: string;
  taille: string;
}

export interface Disque {
  id: string;
  chemin: string;
  type: string;
  taille: string;
  modele: string;
  serie: string;
  sante: "bonne" | "a-surveiller";
  heures: string;
  temperature: string;
  secteurs: number;
  /** Résumé lisible de ce que l'inventaire a trouvé, ou null si le disque est vide. */
  contenu: string | null;
  partitions: Partition[];
  systeme?: boolean;
}

export interface Appareil {
  id: string;
  nom: string | null;
  marque: string;
  modele: string;
  mac: string;
  ip: string | null;
  etat: Etat;
  precision?: string;
  vu: string;
  vuExact: string;
  ajoute: string;
  micrologiciel: "UEFI" | "BIOS";
  secureBoot: boolean;
  tpm: string;
  processeur: string;
  coeurs: string;
  memoire: string;
  barrettes: string[];
  carteMere: string;
  serie: string;
  reseau: { nom: string; modele: string; mac: string; debit: string; branche: boolean }[];
  graphique: string;
  disques: Disque[];
  image?: string;
  modeleId?: string;
  installeLe?: string;
  note?: string;
  secours?: boolean;
  /** Le petit système de PXE Tools est allumé et attend une instruction : minutes avant qu’il éteigne la machine. */
  attente?: number;
  /** L’attente est passée : la machine s’est éteinte. */
  eteint?: boolean;
  /** Ce que fait l’appareil quand il passe par le réseau et que rien n’est prévu. */
  demarrageLocal?: "auto" | "manuel" | "desactive";
  /** Adresse réservée par PXE Tools, quand c’est lui qui les distribue. */
  reservation?: string;
}

const partitionsLinux = (total: string): Partition[] => [
  { nom: "Partition 1", contenu: "Démarrage (EFI)", taille: "538 Mo" },
  { nom: "Partition 2", contenu: "Système Linux (ext4)", taille: total },
  { nom: "Partition 3", contenu: "Mémoire d’échange", taille: "8 Go" },
];

const partitionsWindows = (total: string): Partition[] => [
  { nom: "Partition 1", contenu: "Démarrage (EFI)", taille: "105 Mo" },
  { nom: "Partition 2", contenu: "Windows (NTFS)", taille: total },
  { nom: "Partition 3", contenu: "Récupération Windows", taille: "786 Mo" },
];

const disque = (d: Partial<Disque> & Pick<Disque, "id" | "chemin" | "taille" | "modele" | "serie">): Disque => ({
  type: "SSD NVMe",
  sante: "bonne",
  heures: "4 218 h",
  temperature: "34 °C",
  secteurs: 0,
  contenu: null,
  partitions: [],
  ...d,
});

const carte = (mac: string, debit = "1 Gbit/s") => [
  { nom: "Port réseau intégré", modele: "Intel I219-LM", mac, debit, branche: true },
];

export const APPAREILS: Appareil[] = [
  {
    id: "atelier-01", nom: "atelier-01", marque: "Dell", modele: "OptiPlex 7010", mac: "02:00:00:00:00:01", ip: "192.0.2.21",
    etat: "installe", vu: "il y a 2 h", vuExact: jour("08:14"), ajoute: "3 novembre 2026",
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "Intel Core i5-13500", coeurs: "14 cœurs, 20 fils", memoire: "16 Go",
    barrettes: ["8 Go DDR4 3200", "8 Go DDR4 3200"], carteMere: "Dell 0WCD3", serie: "EXEMPLE01", reseau: carte("02:00:00:00:00:01"), graphique: "Intel UHD 770",
    disques: [disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "512 Go", modele: "Samsung PM9A1", serie: "EX-512-01", contenu: "Debian 13", partitions: partitionsLinux("503 Go"), systeme: true })],
    image: "debian-13", modeleId: "standard", installeLe: "12 décembre 2026 à 10:42", demarrageLocal: "auto",
  },
  {
    id: "atelier-02", nom: "atelier-02", marque: "HP", modele: "EliteDesk 800 G6", mac: "02:00:00:00:00:02", ip: "192.0.2.22",
    etat: "installe", vu: "hier à 17:30", vuExact: "hier à 17:30", ajoute: "3 novembre 2026",
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "Intel Core i5-10500", coeurs: "6 cœurs, 12 fils", memoire: "16 Go",
    barrettes: ["16 Go DDR4 2666"], carteMere: "HP 870C", serie: "EXEMPLE02", reseau: carte("02:00:00:00:00:02"), graphique: "Intel UHD 630",
    disques: [disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "256 Go", modele: "WD SN740", serie: "EX-256-02", contenu: "Windows 11", partitions: partitionsWindows("237 Go"), systeme: true })],
    image: "windows-11", modeleId: "poste", installeLe: "4 décembre 2026 à 15:08",
  },
  {
    id: "atelier-03", nom: "atelier-03", marque: "Dell", modele: "PowerEdge T150", mac: "02:00:00:00:00:03", ip: "192.0.2.23",
    etat: "installe", vu: "il y a 12 min", vuExact: jour("10:02"), ajoute: "18 novembre 2026",
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "Intel Xeon E-2314", coeurs: "4 cœurs, 4 fils", memoire: "32 Go",
    barrettes: ["16 Go DDR4 ECC 3200", "16 Go DDR4 ECC 3200"], carteMere: "Dell 0V52N7", serie: "EXEMPLE03",
    reseau: [
      { nom: "Port réseau 1", modele: "Broadcom BCM5720", mac: "02:00:00:00:00:03", debit: "1 Gbit/s", branche: true },
      { nom: "Port réseau 2", modele: "Broadcom BCM5720", mac: "02:00:00:00:00:13", debit: "Non branché", branche: false },
    ],
    graphique: "Matrox G200",
    disques: [
      disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "512 Go", modele: "Samsung PM9A1", serie: "EX-512-03", contenu: "Debian 13", partitions: partitionsLinux("503 Go"), systeme: true }),
      disque({ id: "sda", chemin: "/dev/sda", type: "Disque dur", taille: "4 To", modele: "Seagate IronWolf", serie: "EX-4000-03", heures: "21 640 h", temperature: "38 °C", secteurs: 0, contenu: "Fichiers Linux", partitions: [{ nom: "Partition 1", contenu: "Fichiers « donnees » (ext4)", taille: "4 To" }] }),
      disque({ id: "sdb", chemin: "/dev/sdb", type: "Disque dur", taille: "4 To", modele: "Seagate IronWolf", serie: "EX-4000-04", heures: "31 902 h", temperature: "41 °C", secteurs: 12, sante: "a-surveiller", contenu: null, partitions: [] }),
    ],
    image: "debian-13", modeleId: "stockage", installeLe: "18 novembre 2026 à 11:20", note: "Baie du fond, deuxième étagère. Sert de serveur de fichiers.",
  },
  {
    id: "atelier-04", nom: "atelier-04", marque: "Lenovo", modele: "ThinkCentre M75q", mac: "02:00:00:00:00:04", ip: "192.0.2.24",
    etat: "installation", vu: "il y a 1 min", vuExact: jour("10:13"), ajoute: "20 décembre 2026",
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "AMD Ryzen 5 PRO 5650GE", coeurs: "6 cœurs, 12 fils", memoire: "16 Go",
    barrettes: ["8 Go DDR4 3200", "8 Go DDR4 3200"], carteMere: "Lenovo 32A1", serie: "EXEMPLE04", reseau: carte("02:00:00:00:00:04"), graphique: "AMD Radeon Graphics",
    disques: [disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "512 Go", modele: "Kioxia BG5", serie: "EX-512-04", contenu: null })],
    image: "ubuntu-26",
  },
  {
    id: "atelier-05", nom: "atelier-05", marque: "HP", modele: "ProDesk 600 G5", mac: "02:00:00:00:00:05", ip: "192.0.2.25",
    etat: "echec", vu: "il y a 38 min", vuExact: jour("09:36"), ajoute: "20 décembre 2026",
    micrologiciel: "UEFI", secureBoot: false, tpm: "2.0", processeur: "Intel Core i5-9500", coeurs: "6 cœurs, 6 fils", memoire: "8 Go",
    barrettes: ["8 Go DDR4 2666"], carteMere: "HP 8594", serie: "EXEMPLE05", reseau: carte("02:00:00:00:00:05"), graphique: "Intel UHD 630",
    disques: [disque({ id: "sda", chemin: "/dev/sda", type: "SSD SATA", taille: "240 Go", modele: "Crucial BX500", serie: "EX-240-05", contenu: "Installation interrompue", partitions: [{ nom: "Partition 1", contenu: "Démarrage (EFI)", taille: "538 Mo" }, { nom: "Partition 2", contenu: "Système Linux incomplet (ext4)", taille: "231 Go" }] })],
    image: "debian-13", modeleId: "standard",
  },
  {
    id: "atelier-06", nom: "atelier-06", marque: "Dell", modele: "OptiPlex 7010", mac: "02:00:00:00:00:06", ip: "192.0.2.26",
    etat: "programmee", vu: "il y a 25 min", vuExact: jour("09:49"), ajoute: "21 décembre 2026",
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "Intel Core i5-13500", coeurs: "14 cœurs, 20 fils", memoire: "16 Go",
    barrettes: ["8 Go DDR4 3200", "8 Go DDR4 3200"], carteMere: "Dell 0WCD3", serie: "EXEMPLE06", reseau: carte("02:00:00:00:00:06"), graphique: "Intel UHD 770",
    disques: [disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "512 Go", modele: "Samsung PM9A1", serie: "EX-512-06", contenu: "Windows 11", partitions: partitionsWindows("511 Go") })],
    image: "debian-13", modeleId: "standard",
  },
  {
    id: "02-00-00-00-00-07", nom: null, marque: "Lenovo", modele: "ThinkCentre M720q", mac: "02:00:00:00:00:07", ip: "192.0.2.27",
    etat: "pret", vu: "il y a 4 min", vuExact: jour("10:10"), ajoute: jour("10:06"),
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "Intel Core i5-8400T", coeurs: "6 cœurs, 6 fils", memoire: "16 Go", attente: 42,
    barrettes: ["8 Go DDR4 2666", "8 Go DDR4 2666"], carteMere: "Lenovo 3136", serie: "EXEMPLE07", reseau: carte("02:00:00:00:00:07"), graphique: "Intel UHD 630",
    disques: [
      disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "512 Go", modele: "Samsung PM981", serie: "EX-512-07", contenu: "Windows 11", partitions: partitionsWindows("511 Go") }),
      disque({ id: "sda", chemin: "/dev/sda", type: "Disque dur", taille: "1 To", modele: "Toshiba MQ04", serie: "EX-1000-07", heures: "12 377 h", temperature: "36 °C", contenu: "Fichiers Windows", partitions: [{ nom: "Partition 1", contenu: "Fichiers « Archives » (NTFS)", taille: "1 To" }] }),
    ],
  },
  {
    id: "02-00-00-00-00-08", nom: null, marque: "HP", modele: "ProDesk 600 G5", mac: "02:00:00:00:00:08", ip: "192.0.2.28",
    etat: "pret", vu: "il y a 31 min", vuExact: jour("09:43"), ajoute: jour("09:40"),
    micrologiciel: "BIOS", secureBoot: false, tpm: "Absent", processeur: "Intel Core i3-9100", coeurs: "4 cœurs, 4 fils", memoire: "8 Go",
    barrettes: ["8 Go DDR4 2400"], carteMere: "HP 8594", serie: "EXEMPLE08", reseau: carte("02:00:00:00:00:08"), graphique: "Intel UHD 630",
    disques: [disque({ id: "sda", chemin: "/dev/sda", type: "SSD SATA", taille: "240 Go", modele: "Kingston A400", serie: "EX-240-08" })],
  },
  {
    id: "atelier-09", nom: "atelier-09", marque: "Dell", modele: "Latitude 5420", mac: "02:00:00:00:00:09", ip: "192.0.2.29",
    etat: "pret", precision: "Disques effacés", eteint: true, vu: "hier à 16:02", vuExact: "hier à 16:02", ajoute: "24 novembre 2026",
    micrologiciel: "UEFI", secureBoot: true, tpm: "2.0", processeur: "Intel Core i5-1145G7", coeurs: "4 cœurs, 8 fils", memoire: "16 Go",
    barrettes: ["16 Go DDR4 3200"], carteMere: "Dell 0M5VPF", serie: "EXEMPLE09", reseau: carte("02:00:00:00:00:09"), graphique: "Intel Iris Xe",
    disques: [disque({ id: "nvme0n1", chemin: "/dev/nvme0n1", taille: "256 Go", modele: "Micron 2450", serie: "EX-256-09" })],
  },
  {
    id: "labo-01", nom: "labo-01", marque: "Supermicro", modele: "SYS-5019C", mac: "02:00:00:00:00:0a", ip: "192.0.2.30",
    etat: "inventaire", vu: "à l’instant", vuExact: jour("10:14"), ajoute: jour("10:13"),
    micrologiciel: "UEFI", secureBoot: false, tpm: "2.0", processeur: "En cours de lecture", coeurs: "", memoire: "En cours de lecture",
    barrettes: [], carteMere: "Supermicro X11SCL", serie: "EXEMPLE10", reseau: carte("02:00:00:00:00:0a"), graphique: "ASPEED AST2500",
    disques: [],
  },
  {
    id: "labo-02", nom: "labo-02", marque: "", modele: "", mac: "02:00:00:00:00:0b", ip: null,
    etat: "attendu", vu: "jamais", vuExact: "Cet appareil n’a pas encore démarré par le réseau", ajoute: "hier à 11:20",
    micrologiciel: "UEFI", secureBoot: false, tpm: "", processeur: "", coeurs: "", memoire: "",
    barrettes: [], carteMere: "", serie: "", reseau: [], graphique: "",
    disques: [],
  },
];

/* ------------------------------------------------------------ Installations */

/** Les neuf points de passage du moteur (checkpoints.json), dits simplement. */
export const ETAPES = [
  { titre: "Démarrage de l’appareil", aide: "L’appareil s’allume et appelle PXE Tools par le réseau." },
  { titre: "Préparation de l’installation", aide: "PXE Tools lui envoie les réglages que vous avez choisis." },
  { titre: "Lancement de l’installateur", aide: "L’installateur du système démarre sur l’appareil." },
  { titre: "Installation du système", aide: "Le disque est effacé, puis le système est copié. C’est l’étape la plus longue." },
  { titre: "Finalisation de l’installation", aide: "Le compte et les derniers réglages sont enregistrés." },
  { titre: "Redémarrage de l’appareil", aide: "L’installation est terminée. L’appareil redémarre seul." },
  { titre: "Démarrage du système installé", aide: "L’appareil démarre cette fois depuis son propre disque." },
  { titre: "Configuration de l’appareil", aide: "Les réglages demandés après l’installation sont appliqués." },
  { titre: "Appareil prêt", aide: "Vous pouvez l’utiliser." },
] as const;

/** Windows ne signale que trois points : média servi, image appliquée, premier démarrage. */
export const ETAPES_WINDOWS = [
  { titre: "Démarrage par le réseau", aide: "L’appareil reçoit le programme d’installation de Windows." },
  { titre: "Copie de Windows", aide: "Windows est copié sur le disque, puis l’appareil redémarre." },
  { titre: "Premier démarrage", aide: "L’appareil démarre depuis son disque." },
] as const;

/** La série qu’un modèle Debian ou Windows doit partager avec l’image ; les autres familles acceptent toute version. */
export const serieImage = (i: Pick<Image, "famille" | "version">): string | null =>
  i.famille === "debian" ? `Debian ${i.version.split(".")[0]}` : i.famille === "windows" ? (i.version.startsWith("Server") ? `Windows ${i.version}` : "Windows 11") : null;

/** L’étape à partir de laquelle le disque est effacé. */
export const etapeEffacement = (imageId: string | undefined) => (etapesDe(imageId).length > 3 ? 3 : 1);

export const etapesDe = (imageId: string | undefined) => (imageId?.startsWith("windows") ? ETAPES_WINDOWS : ETAPES);

export type Phase = "attente" | "encours" | "reussie" | "echec" | "close";

export interface Installation {
  phase: Phase;
  /** Étape en cours, de 0 à 8. En attente de démarrage : -1. */
  etape: number;
  heures: string[];
  imageId: string;
  modeleId: string | null;
  disqueId: string;
  nom: string;
  reseau: string;
  compte: string;
  demandee: string;
  /** Rendu à l’appareil si on annule avant le démarrage. « Prêt » par défaut. */
  /** Ce que l’annulation rend à l’appareil. */
  avant?: { etat: Etat; nom: string | null; image: string | undefined; modeleId: string | undefined };
  dernierSignal?: string;
  signalement?: { message: string; explication: string };
  /** Windows seulement : heure à laquelle l’affectation tombe si l’appareil n’a pas démarré. */
  expire?: string;
  /** Étapes qu’aucun message n’est venu confirmer, bien que la suite ait eu lieu. */
  muettes?: number[];
  /** Étapes que le serveur suppose terminées (il lance la configuration sans nouvelles de l’appareil). */
  supposees?: number[];
}

export const INSTALLATIONS: Record<string, Installation> = {
  "atelier-04": {
    phase: "encours", etape: 3, heures: [heure("10:03"), heure("10:04"), heure("10:06")], imageId: "ubuntu-26", modeleId: null, disqueId: "nvme0n1", nom: "atelier-04",
    reseau: "Automatique (DHCP)", compte: "atelier", demandee: jour("10:01"), dernierSignal: "il y a 1 min",
  },
  "atelier-05": {
    phase: "echec", etape: 3, heures: [heure("09:21"), heure("09:22"), heure("09:24")], imageId: "debian-13", modeleId: "standard", disqueId: "sda", nom: "atelier-05",
    reseau: "Automatique (DHCP)", compte: "atelier", demandee: jour("09:18"), dernierSignal: heure("09:36"),
    signalement: {
      message: "Le miroir de téléchargement n’a pas répondu.",
      explication: "L’installateur devait télécharger des paquets sur Internet, et le serveur qui les fournit n’a pas répondu. L’appareil n’a pas accès à Internet, ou ce serveur est momentanément indisponible.",
    },
  },
  "atelier-06": {
    phase: "attente", etape: -1, heures: [], imageId: "debian-13", modeleId: "standard", disqueId: "nvme0n1", nom: "atelier-06",
    reseau: "Automatique (DHCP)", compte: "atelier", demandee: jour("09:52"),
  },
};

/* ----------------------------------------------------------------- Activité */

export type TypeActivite = "Installation" | "Inventaire" | "Effacement" | "Test de disque" | "Image" | "Serveur";
export type Issue = "attente" | "encours" | "reussie" | "echec" | "annulee" | "cloturee";

export interface Activite {
  id: string;
  type: TypeActivite;
  titre: string;
  appareil?: string;
  issue: Issue;
  quand: string;
  exact: string;
  duree?: string;
  /** Le dernier message reçu. */
  detail?: string;
  /** Qui l’a demandée. Absent pour ce que PXE Tools fait de lui-même. */
  auteur?: string;
}

export const ACTIVITES: Activite[] = [
  { id: "a1", type: "Installation", titre: "Installation d’Ubuntu Server 26.04.1 LTS", appareil: "atelier-04", issue: "encours", quand: "il y a 11 min", exact: jour("10:03"), detail: "Étape 4 sur 9 : installation du système.", auteur: "admin" },
  { id: "a2", type: "Image", titre: "Téléchargement de Proxmox VE 9.2-1", issue: "encours", quand: "il y a 6 min", exact: jour("10:08"), detail: "64 %." },
  { id: "a3", type: "Inventaire", titre: "Inventaire du matériel", appareil: "labo-01", issue: "encours", quand: "à l’instant", exact: jour("10:13") },
  { id: "a4", type: "Installation", titre: "Installation de Debian 13.8", appareil: "atelier-06", issue: "attente", quand: "il y a 22 min", exact: jour("09:52"), detail: "Commencera au prochain démarrage de l’appareil par le réseau.", auteur: "admin" },
  { id: "a5", type: "Inventaire", titre: "Inventaire du matériel", appareil: "02-00-00-00-00-07", issue: "reussie", quand: "il y a 4 min", exact: jour("10:10"), duree: "2 min" },
  { id: "a6", type: "Installation", titre: "Installation de Debian 13.8", appareil: "atelier-05", issue: "echec", quand: "il y a 38 min", exact: jour("09:36"), duree: "15 min", detail: "Le miroir de téléchargement n’a pas répondu.", auteur: "admin" },
  { id: "a7", type: "Effacement", titre: "Effacement complet d’un disque de 256 Go", appareil: "atelier-09", issue: "reussie", quand: "hier à 16:02", exact: "hier à 16:02", duree: "24 min", auteur: "admin" },
  { id: "a8", type: "Test de disque", titre: "Test court du disque de 4 To", appareil: "atelier-03", issue: "reussie", quand: "hier à 14:40", exact: "hier à 14:40", duree: "2 min", detail: "12 secteurs défectueux remplacés : disque à surveiller.", auteur: "admin" },
  { id: "a9", type: "Serveur", titre: "Actualisation du catalogue des systèmes", issue: "reussie", quand: "hier à 04:00", exact: "hier à 04:00", duree: "1 min" },
  { id: "a10", type: "Installation", titre: "Installation de Debian 13.8", appareil: "atelier-01", issue: "reussie", quand: "12 décembre", exact: "12 décembre 2026 à 10:42", duree: "18 min", auteur: "admin" },
  { id: "a11", type: "Installation", titre: "Installation de Windows 11", appareil: "atelier-02", issue: "reussie", quand: "4 décembre", exact: "4 décembre 2026 à 15:08", duree: "41 min", auteur: "admin" },
  { id: "a12", type: "Installation", titre: "Installation de Fedora Server 44", appareil: "atelier-09", issue: "annulee", quand: "24 novembre", exact: "24 novembre 2026 à 09:12", detail: "Annulée avant le démarrage de l’appareil. Rien n’a été modifié.", auteur: "admin" },
  { id: "a13", type: "Installation", titre: "Installation de Debian 13.8", appareil: "atelier-03", issue: "reussie", quand: "18 novembre", exact: "18 novembre 2026 à 11:20", duree: "21 min", auteur: "admin" },
];

/* ------------------------------------------------------------ Notifications */

export interface Notification {
  id: string;
  titre: string;
  texte: string;
  quand: string;
  lue: boolean;
  ton: "echec" | "reussite" | "info";
  lien: string;
}

export const NOTIFICATIONS: Notification[] = [
  { id: "n1", titre: "L’installation d’atelier-05 a échoué", texte: "Le miroir de téléchargement n’a pas répondu.", quand: "il y a 38 min", lue: false, ton: "echec", lien: "/appareils/atelier-05/suivi" },
  { id: "n2", titre: "Un nouvel appareil est apparu", texte: "Lenovo ThinkCentre M720q, prêt à installer.", quand: "il y a 4 min", lue: false, ton: "info", lien: "/appareils/02-00-00-00-00-07" },
  { id: "n3", titre: "atelier-01 est installé", texte: "Debian 13.8, en 18 minutes.", quand: "12 décembre", lue: true, ton: "reussite", lien: "/appareils/atelier-01" },
];
