/**
 * Les appareils de la maquette, dits comme le moteur les sert.
 * Tout est fictif : adresses 192.0.2.0/24, MAC 02:00:00:00:00:xx.
 */
import { ErreurApi } from "../api/client.ts";
import type {
  AppareilListe, DisqueAppareil, EtatAppareil, Famille, FicheAppareil, HistoriqueAppareil, Inventaire, ListeAppareils, NouvelAppareil, Partition, RequeteListe,
} from "../api/types.ts";

/* ------------------------------------------------------------------- Heures */

/** Les exemples sont écrits comme s’il était 10:14, puis décalés vers l’heure réelle. */
const REFERENCE = 10 * 60 + 14;

const aujourdhui = (hhmm: string): string => {
  const [h = 0, m = 0] = hhmm.split(":").map(Number);
  return new Date(Date.now() - (REFERENCE - (h * 60 + m)) * 60_000).toISOString();
};

const hier = (hhmm: string): string => {
  const [h = 0, m = 0] = hhmm.split(":").map(Number);
  const date = new Date();
  date.setDate(date.getDate() - 1);
  date.setHours(h, m, 0, 0);
  return date.toISOString();
};

const le = (jour: string, hhmm = "09:00"): string => new Date(`${jour}T${hhmm}:00+01:00`).toISOString();

/* ------------------------------------------------------------------ Disques */

const go = (n: number) => n * 1e9;
const mo = (n: number) => n * 1e6;

type Morceau = [taille: number, fstype: string, label?: string];

const linux = (systeme: number): Morceau[] => [[mo(538), "vfat"], [systeme, "ext4"], [go(8), "swap"]];
const windows = (systeme: number): Morceau[] => [[mo(105), "vfat"], [systeme, "ntfs"], [mo(786), "ntfs", "Recovery"]];

function disque(chemin: string, taille: number, modele: string, serie: string, morceaux: Morceau[] = [], { heures = 4218, temperature = 34, remplaces = 0, tourne = false } = {}): DisqueAppareil {
  const nvme = chemin.includes("nvme");
  const partitions: Partition[] = morceaux.map(([size_bytes, fstype, label], i) => ({
    path: `${chemin}${nvme ? "p" : ""}${i + 1}`,
    number: i + 1,
    size_bytes,
    fstype,
    uuid: `0f3c-${serie.slice(-4)}-000${i + 1}`,
    partuuid: null,
    label: label ?? null,
  }));
  return {
    path: chemin,
    vendor: null,
    model: modele,
    serial: serie,
    firmware: nvme ? "EXA41" : "SC60",
    transport: nvme ? "nvme" : "sata",
    rotational: tourne,
    size_bytes: taille,
    identity: { kind: "serial", value: serie, status: "valid" },
    smart: { verdict: "passed", power_on_hours: heures, temperature_c: temperature, reallocated: remplaces, pending: 0, crc_errors: 0 },
    filesystem_status: "available",
    filesystem: { fstype: null, uuid: null, partuuid: null, label: null },
    partitions,
    mmc: null,
  };
}

/* ------------------------------------------------------------------ Relevés */

interface Releve {
  marque: string;
  modele: string;
  serie: string;
  processeur: string;
  coeurs: number | null;
  /** Capacités en Gio, une par barrette. */
  barrettes: number[];
  memoire: { type: string; debit: number };
  carte: string;
  graphique: [fabricant: string, modele: string];
  ports: [mac: string, branche: boolean][];
  disques: DisqueAppareil[];
  bios?: boolean;
  secureBoot?: boolean;
  tpm?: boolean;
}

function releve(r: Releve, ip: string | null, recu: string): Inventaire {
  const amd = r.processeur.startsWith("AMD");
  const xeon = r.processeur.includes("Xeon");
  const serveur = r.ports.length > 1;
  return {
    received_at: recu,
    vendor: r.marque,
    product: r.modele,
    serial: r.serie,
    board_vendor: r.marque,
    board_name: r.carte,
    firmware: {
      boot_mode: r.bios ? "BIOS" : "UEFI",
      bios_vendor: r.marque === "Dell" ? "Dell Inc." : r.marque,
      bios_version: "1.18.2",
      secure_boot: r.secureBoot ?? true,
      tpm_present: r.tpm ?? true,
      tpm_version: r.tpm === false ? null : "2.0",
      kernel: "6.12.63",
    },
    cpu: {
      model: r.processeur || null,
      arch: "x86_64",
      cores: r.coeurs,
      sockets: 1,
      current_mhz: xeon ? 2800 : 2500,
      max_mhz: xeon ? 4500 : 4800,
      virtualization: amd ? "svm" : "vmx",
    },
    memory_bytes: r.barrettes.reduce((total, gio) => total + gio, 0) * 2 ** 30 || null,
    memory_modules: r.barrettes.map((gio, i) => ({
      locator: `DIMM ${i + 1}`,
      size_mb: gio * 1024,
      type: r.memoire.type,
      speed_mts: r.memoire.debit,
      configured_speed_mts: r.memoire.debit,
      form_factor: "DIMM",
      manufacturer: "Exemple",
      part_number: "M-EXEMPLE",
      serial: null,
    })),
    interfaces: r.ports.map(([mac, branche], i) => ({
      name: `eno${i + 1}`,
      type: "ethernet",
      mac,
      ipv4: branche && ip && i === 0 ? [`${ip}/24`] : [],
      ipv6: [],
      driver: serveur ? "tg3" : "e1000e",
      pci_vendor_id: serveur ? "0x14e4" : "0x8086",
      pci_device_id: serveur ? "0x165f" : "0x15bb",
      speed_mbps: branche ? 1000 : null,
      link: branche ? "up" : "down",
      mtu: 1500,
    })),
    gpus: [{ slot: null, vendor: r.graphique[0], model: r.graphique[1] }],
    display_connectors: ["VGA-1", "DP-1"].map((connector) => ({ connector, status: "disconnected", first_mode: null, modes_count: 0, edid_bytes: null })),
    usb_devices: [
      { class: "09", vid: "1d6b", pid: "0002", vendor_name: null, product_name: "Concentrateur", serial: null, speed_mbps: 480 },
      { class: "03", vid: "0000", pid: "0001", vendor_name: null, product_name: "Clavier", serial: null, speed_mbps: 12 },
    ],
    disks: r.disques,
  };
}

/* ---------------------------------------------------------------- Appareils */

const MODELES = {
  standard: { id: "standard", name: "Serveur standard", description: "Disque entier, adresse automatique (DHCP), accès SSH." },
  stockage: { id: "stockage", name: "Serveur de fichiers", description: "Système sur le premier disque, les autres disques restent intacts." },
  poste: { id: "poste", name: "Poste de bureau", description: "Windows 11 Professionnel." },
};

const systeme = (family: Famille, version: string, installed_at: string | null) => ({ family, version, installed_at });
const debian = (installe: string | null) => systeme("debian", "13.8", installe);

const ACTION = { allowed: true, reason: null };
const ACCES = { account: "admin", root_login: false, ssh_keys: ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif admin@atelier.invalid"] };

interface Exemple {
  n: number;
  nom: string | null;
  etat: EtatAppareil;
  ip: boolean;
  vu: string | null;
  ajoute: string;
  releve?: Releve;
  operation?: [kind: NonNullable<AppareilListe["last_operation"]>["kind"], outcome: NonNullable<AppareilListe["last_operation"]>["outcome"], at: string];
  plus?: Partial<FicheAppareil>;
}

function fiche({ n, nom, etat, ip, vu, ajoute, releve: r, operation, plus }: Exemple): FicheAppareil {
  const mac = `02:00:00:00:00:${n.toString(16).padStart(2, "0")}`;
  const adresse = ip ? `192.0.2.${20 + n}` : null;
  return {
    id: nom ?? mac.replaceAll(":", "-"),
    number: n,
    hostname: nom,
    mac,
    ip: adresse,
    vendor: r?.marque ?? "",
    model: r?.modele ?? "",
    serial: r?.serie ?? "",
    display_state: etat,
    presence: null,
    last_boot_at: vu,
    created_at: ajoute,
    system: null,
    last_operation: operation ? { id: `op-${n}`, kind: operation[0], outcome: operation[1], at: operation[2] } : null,
    domain: null,
    architecture: r ? "amd64" : null,
    notes: null,
    boot_mode: "http",
    local_boot_source: etat === "installe" ? "pxe" : "none",
    planned_system: null,
    preset: null,
    inventory: r && vu ? releve(r, adresse, vu) : null,
    access: plus?.preset && plus.preset !== MODELES.poste ? ACCES : null,
    boot_hint: etat === "installe" ? "Repéré au dernier inventaire : /dev/nvme0n1p2 (système Linux)." : null,
    pending_request: null,
    actions: {
      install: ACTION, cancel_install: ACTION, reboot: ACTION, shutdown: ACTION, rediscover: ACTION, rescue: ACTION, rescue_exit: ACTION,
      identify: plus?.presence?.kind === "waiting" ? ACTION : { allowed: false, reason: "Cet appareil n’attend pas en découverte : démarrez-le par le réseau." },
      disktest: ACTION, cancel_disktest: ACTION, wipe: ACTION, remove_reservation: ACTION, correct_status: ACTION, delete: ACTION,
      save_model: plus?.system?.family === "debian" ? ACTION : { allowed: false, reason: "Aucune installation Debian de cet appareil à enregistrer." },
    },
    blockers: [],
    reservation: null,
    ansible: etat === "installe"
      ? { auto_deploy: false, redeploy: { allowed: true, reason: null }, retry: { allowed: false, reason: "Aucune phase Ansible en échec." } }
      : null,
    ...plus,
  };
}

const DDR4 = (debit: number) => ({ type: "DDR4", debit });

function parc(): FicheAppareil[] {
  const port = (n: number, branche = true): [string, boolean] => [`02:00:00:00:00:${n.toString(16).padStart(2, "0")}`, branche];
  return [
    fiche({
      n: 1, nom: "atelier-01", etat: "installe", ip: true, vu: aujourdhui("08:14"), ajoute: le("2026-11-03"),
      operation: ["install", "success", le("2026-12-12", "10:42")],
      releve: { marque: "Dell", modele: "OptiPlex 7010", serie: "EXEMPLE01", processeur: "Intel Core i5-13500", coeurs: 14, barrettes: [8, 8], memoire: DDR4(3200), carte: "0WCD3", graphique: ["Intel", "UHD 770"], ports: [port(1)], disques: [disque("/dev/nvme0n1", go(512), "Samsung PM9A1", "EX-512-01", linux(go(503)))] },
      plus: { system: debian(le("2026-12-12", "10:42")), preset: MODELES.standard },
    }),
    fiche({
      n: 2, nom: "atelier-02", etat: "installe", ip: true, vu: hier("17:30"), ajoute: le("2026-11-03"),
      operation: ["install", "success", le("2026-12-04", "15:08")],
      releve: { marque: "HP", modele: "EliteDesk 800 G6", serie: "EXEMPLE02", processeur: "Intel Core i5-10500", coeurs: 6, barrettes: [16], memoire: DDR4(2666), carte: "870C", graphique: ["Intel", "UHD 630"], ports: [port(2)], disques: [disque("/dev/nvme0n1", go(256), "WD SN740", "EX-256-02", windows(go(237)))] },
      plus: { system: systeme("windows", "11 25H2", le("2026-12-04", "15:08")), preset: MODELES.poste },
    }),
    fiche({
      n: 3, nom: "atelier-03", etat: "installe", ip: true, vu: aujourdhui("10:02"), ajoute: le("2026-11-18"),
      operation: ["disktest", "success", hier("14:40")],
      releve: {
        marque: "Dell", modele: "PowerEdge T150", serie: "EXEMPLE03", processeur: "Intel Xeon E-2314", coeurs: 4, barrettes: [16, 16], memoire: { type: "DDR4 ECC", debit: 3200 }, carte: "0V52N7", graphique: ["Matrox", "G200"],
        ports: [port(3), port(19, false)],
        disques: [
          disque("/dev/nvme0n1", go(512), "Samsung PM9A1", "EX-512-03", linux(go(503))),
          disque("/dev/sda", go(4000), "Seagate IronWolf", "EX-4000-03", [[go(4000), "ext4", "donnees"]], { heures: 21640, temperature: 38, tourne: true }),
          disque("/dev/sdb", go(4000), "Seagate IronWolf", "EX-4000-04", [], { heures: 31902, temperature: 41, remplaces: 12, tourne: true }),
        ],
      },
      plus: { system: debian(le("2026-11-18", "11:20")), preset: MODELES.stockage, notes: "Baie du fond, deuxième étagère. Sert de serveur de fichiers." },
    }),
    fiche({
      n: 4, nom: "atelier-04", etat: "installation", ip: true, vu: aujourdhui("10:13"), ajoute: le("2026-12-20"),
      operation: ["install", "running", aujourdhui("10:03")],
      releve: { marque: "Lenovo", modele: "ThinkCentre M75q", serie: "EXEMPLE04", processeur: "AMD Ryzen 5 PRO 5650GE", coeurs: 6, barrettes: [8, 8], memoire: DDR4(3200), carte: "32A1", graphique: ["AMD", "Radeon Graphics"], ports: [port(4)], disques: [disque("/dev/nvme0n1", go(512), "Kioxia BG5", "EX-512-04")] },
      plus: { planned_system: systeme("ubuntu", "26.04.1 LTS", null) },
    }),
    fiche({
      n: 5, nom: "atelier-05", etat: "echec", ip: true, vu: aujourdhui("09:36"), ajoute: le("2026-12-20"),
      operation: ["install", "failed", aujourdhui("09:36")],
      releve: { marque: "HP", modele: "ProDesk 600 G5", serie: "EXEMPLE05", processeur: "Intel Core i5-9500", coeurs: 6, barrettes: [8], memoire: DDR4(2666), carte: "8594", graphique: ["Intel", "UHD 630"], ports: [port(5)], secureBoot: false, disques: [disque("/dev/sda", go(240), "Crucial BX500", "EX-240-05", [[mo(538), "vfat"], [go(231), "ext4"]])] },
      plus: { planned_system: debian(null), preset: MODELES.standard },
    }),
    fiche({
      n: 6, nom: "atelier-06", etat: "programmee", ip: true, vu: aujourdhui("09:49"), ajoute: le("2026-12-21"),
      operation: ["install", "pending", aujourdhui("09:52")],
      releve: { marque: "Dell", modele: "OptiPlex 7010", serie: "EXEMPLE06", processeur: "Intel Core i5-13500", coeurs: 14, barrettes: [8, 8], memoire: DDR4(3200), carte: "0WCD3", graphique: ["Intel", "UHD 770"], ports: [port(6)], disques: [disque("/dev/nvme0n1", go(512), "Samsung PM9A1", "EX-512-06", windows(go(511)))] },
      plus: { planned_system: debian(null), preset: MODELES.standard },
    }),
    fiche({
      n: 7, nom: null, etat: "pret", ip: true, vu: aujourdhui("10:10"), ajoute: aujourdhui("10:06"),
      operation: ["inventory", "success", aujourdhui("10:10")],
      releve: {
        marque: "Lenovo", modele: "ThinkCentre M720q", serie: "EXEMPLE07", processeur: "Intel Core i5-8400T", coeurs: 6, barrettes: [8, 8], memoire: DDR4(2666), carte: "3136", graphique: ["Intel", "UHD 630"], ports: [port(7)],
        disques: [
          disque("/dev/nvme0n1", go(512), "Samsung PM981", "EX-512-07", windows(go(511))),
          disque("/dev/sda", go(1000), "Toshiba MQ04", "EX-1000-07", [[go(1000), "ntfs", "Archives"]], { heures: 12377, temperature: 36, tourne: true }),
        ],
      },
      plus: { presence: { kind: "waiting", until: new Date(Date.now() + 42 * 60_000).toISOString() } },
    }),
    fiche({
      n: 8, nom: null, etat: "pret", ip: true, vu: aujourdhui("09:43"), ajoute: aujourdhui("09:40"),
      releve: { marque: "HP", modele: "ProDesk 600 G5", serie: "EXEMPLE08", processeur: "Intel Core i3-9100", coeurs: 4, barrettes: [8], memoire: DDR4(2400), carte: "8594", graphique: ["Intel", "UHD 630"], ports: [port(8)], bios: true, secureBoot: false, tpm: false, disques: [disque("/dev/sda", go(240), "Kingston A400", "EX-240-08")] },
    }),
    fiche({
      n: 9, nom: "atelier-09", etat: "pret", ip: true, vu: hier("16:02"), ajoute: le("2026-11-24"),
      operation: ["wipe", "success", hier("16:02")],
      releve: { marque: "Dell", modele: "Latitude 5420", serie: "EXEMPLE09", processeur: "Intel Core i5-1145G7", coeurs: 4, barrettes: [16], memoire: DDR4(3200), carte: "0M5VPF", graphique: ["Intel", "Iris Xe"], ports: [port(9)], disques: [disque("/dev/nvme0n1", go(256), "Micron 2450", "EX-256-09")] },
      plus: { presence: { kind: "offline" } },
    }),
    fiche({
      n: 10, nom: "labo-01", etat: "inventaire", ip: true, vu: aujourdhui("10:14"), ajoute: aujourdhui("10:13"),
      operation: ["inventory", "running", aujourdhui("10:14")],
      releve: { marque: "Supermicro", modele: "SYS-5019C", serie: "EXEMPLE10", processeur: "", coeurs: null, barrettes: [], memoire: DDR4(3200), carte: "X11SCL", graphique: ["ASPEED", "AST2500"], ports: [port(10)], secureBoot: false, disques: [] },
    }),
    fiche({ n: 11, nom: "labo-02", etat: "attendu", ip: false, vu: null, ajoute: hier("11:20") }),
  ];
}

const APPAREILS = parc();
/** Ceux qu’on déclare pendant la démonstration ; ils restent quand on change de parc. */
const DECLARES: FicheAppareil[] = [];

export const appareilsDemo = (vide: boolean): FicheAppareil[] => [...(vide ? [] : APPAREILS), ...DECLARES];

/* -------------------------------------------------------------------- Liste */

const PRIORITE: EtatAppareil[] = ["echec", "inconnu", "aInventorier", "programmee", "installation", "inventaire", "effacement", "diagnostic", "pret", "attendu", "installe"];

const GROUPES: Record<NonNullable<RequeteListe["group"]>, EtatAppareil[]> = {
  ready: ["pret"],
  attention: ["echec", "inconnu", "aInventorier", "programmee"],
  running: ["installation", "inventaire", "effacement", "diagnostic"],
  installed: ["installe"],
  failed: ["echec"],
};

const simplifier = (t: string) => t.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");

export function listeDemo(tous: FicheAppareil[], { q, group, state, sort, page, per_page }: RequeteListe): ListeAppareils {
  const cherche = simplifier(q?.trim() ?? "");
  const [, diese, chiffres] = /^(#?)(\d+)$/.exec(cherche) ?? [];
  const porte = (a: FicheAppareil) => a.number === Number(chiffres);
  const retenus = tous
    .filter((a) => (!group || GROUPES[group].includes(a.display_state)) && (!state || a.display_state === state))
    .filter((a) => !cherche || porte(a) || (!diese && [a.hostname, a.mac, a.ip, `${a.vendor} ${a.model}`, a.serial].some((champ) => simplifier(champ ?? "").includes(cherche))))
    .sort((a, b) =>
      Number(porte(b)) - Number(porte(a)) ||
      (sort === "seen" ? Date.parse(b.last_boot_at ?? "1970-01-01") - Date.parse(a.last_boot_at ?? "1970-01-01")
        : sort === "state" ? PRIORITE.indexOf(a.display_state) - PRIORITE.indexOf(b.display_state)
        : sort === "recent" ? Date.parse(b.created_at) - Date.parse(a.created_at)
          : (a.hostname ?? a.mac).localeCompare(b.hostname ?? b.mac, "fr")),
    );
  const compte = (etats: EtatAppareil[]) => tous.filter((a) => etats.includes(a.display_state)).length;
  const derniere = Math.max(1, Math.ceil(retenus.length / per_page));
  const rang = Math.min(page, derniere);
  return {
    devices: retenus.slice((rang - 1) * per_page, rang * per_page),
    total: retenus.length,
    page: rang,
    per_page,
    counts: { all: tous.length, ready: compte(GROUPES.ready), attention: compte(GROUPES.attention), running: compte(GROUPES.running), installed: compte(GROUPES.installed), failed: compte(GROUPES.failed) },
  };
}

export function declarerDemo(tous: FicheAppareil[], { mac, hostname }: NouvelAppareil): { id: string } {
  if (tous.some((a) => a.mac === mac)) throw new ErreurApi(409, "Cet appareil est déjà dans la liste.", "taken", "mac");
  const ajoute = fiche({ n: 0, nom: hostname ?? null, etat: "attendu", ip: false, vu: null, ajoute: new Date().toISOString() });
  const id = hostname ?? mac.replaceAll(":", "-");
  DECLARES.push({ ...ajoute, id, mac, number: Math.max(0, ...tous.map((a) => a.number)) + 1 });
  return { id };
}

/* ----------------------------------------------------------------- Écritures */

/** La démonstration change ses exemples sur place : les écrans les relisent ensuite. */
export function modifierDemo(id: string, changement: (appareil: FicheAppareil) => Partial<FicheAppareil>) {
  const appareil = [...APPAREILS, ...DECLARES].find((a) => a.id === id);
  if (!appareil) throw new ErreurApi(404, "Cet appareil n’existe pas.", "not_found");
  Object.assign(appareil, changement(appareil));
}

export function supprimerDemo(ids: string[]): number {
  let retires = 0;
  for (const liste of [APPAREILS, DECLARES])
    for (let i = liste.length - 1; i >= 0; i -= 1)
      if (ids.includes(liste[i]!.id)) {
        liste.splice(i, 1);
        retires += 1;
      }
  return retires;
}

/** Un test ou un effacement demandé : l’appareil passe dans l’état correspondant. */
export function operationDemo(id: string, kind: "wipe" | "disktest"): string {
  const action = `op-${kind}-${Date.now()}`;
  modifierDemo(id, () => ({
    display_state: kind === "wipe" ? "effacement" : "diagnostic",
    last_operation: { id: action, kind, outcome: "pending", at: new Date().toISOString() },
  }));
  return action;
}

/* --------------------------------------------------------------- Historique */

type Demarrage = [quand: string, menu: string, lance: string | null];
type Test = [mode: string, grade: "A" | "B" | "C" | "D", raisons: string[], quand: string];

const demarrages = (liste: Demarrage[]): NonNullable<HistoriqueAppareil["boots"]> =>
  liste.map(([served_at, default_menu, selected_menu]) => ({ served_at, client_ip: null, default_menu, selected_menu, selected_at: selected_menu ? served_at : null }));

const journal = (liste: [string, string][]) => liste.map(([at, message]) => ({ at, level: "info", message }));

const installation = (n: number, status: string, debut: string, fin: string | null) => ({ id: `inst-${n}`, action_id: `op-${n}`, status, ansible_status: null, started_at: debut, ended_at: fin });

const disques = (serial: string, path: string, tests: Test[]) => ({
  serial,
  path,
  tests: tests.map(([mode, grade, reasons, at], i) => ({ id: `${serial}-${i}`, at, mode, grade, reasons, slowdowns_measured: null })),
});

export function historiqueDemo(appareil: FicheAppareil): HistoriqueAppareil {
  if (appareil.id === "atelier-03") {
    const court = "Autodiagnostic seul, sans lecture ni écriture complète";
    return {
      boots: demarrages([[aujourdhui("10:02"), "local", "local"], [hier("14:40"), "disktest", "disktest"], [le("2026-11-18", "11:00"), "install", "install"], [le("2026-11-18", "10:41"), "discovery", "discovery"]]),
      events: journal([[hier("14:42"), "Test des disques terminé."], [hier("14:40"), "Test des disques demandé par admin."], [le("2026-11-18", "11:20"), "Installation de Debian 13.8 terminée."], [le("2026-11-18", "11:00"), "Installation programmée par admin."], [le("2026-11-18", "10:43"), "Inventaire reçu."]]),
      installations: [installation(3, "success", le("2026-11-18", "10:59"), le("2026-11-18", "11:20"))],
      disk_history: [
        disques("EX-4000-04", "/dev/sdb", [
          ["smart_short", "C", ["Plus de huit secteurs réalloués, stables pendant le test", "Plus de cinq ans de fonctionnement"], hier("14:40")],
          ["badblocks_quick_ro", "B", ["Secteurs réalloués, stables pendant le test"], le("2026-10-03", "15:00")],
        ]),
        disques("EX-4000-03", "/dev/sda", [["smart_short", "B", [court], hier("14:40")]]),
        disques("EX-512-03", "/dev/nvme0n1", [["smart_short", "B", [court], hier("14:40")]]),
      ],
    };
  }
  if (appareil.id === "atelier-05")
    return {
      boots: demarrages([[aujourdhui("09:21"), "install", "install"], [le("2026-12-20", "16:30"), "discovery", null]]),
      events: journal([[aujourdhui("09:36"), "Installation en échec : le miroir de téléchargement n’a pas répondu."], [aujourdhui("09:18"), "Installation programmée par admin."], [le("2026-12-20", "16:32"), "Inventaire reçu."]]),
      installations: [installation(5, "failed", aujourdhui("09:21"), aujourdhui("09:36"))],
      disk_history: [],
    };
  const connu = appareil.last_boot_at;
  return {
    boots: connu ? demarrages([[appareil.created_at, "discovery", "discovery"]]) : [],
    events: connu ? journal([[appareil.created_at, "Inventaire reçu."]]) : [],
    installations: appareil.system?.installed_at ? [installation(1, "success", appareil.system.installed_at, appareil.system.installed_at)] : [],
    disk_history: [],
  };
}
