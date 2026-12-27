/**
 * Ce que contient un modèle Debian au-delà de l’essentiel : disques et cartes réseau.
 * Les refus reprennent ceux du moteur (`preset_import/validation.rs`, `preseed/partition.rs`), en plus clair.
 */

/* -------------------------------------------------------------------- Disques */

export type Format = "ext4" | "ext3" | "ext2" | "xfs" | "swap" | "efi" | "biosgrub" | "lvm-pv" | "raid-member";

export interface Volume {
  /** Identifiant d'une partition, ou nom d'un volume. */
  id: string;
  format: Format;
  montage: string;
  /** En Mo, comme le moteur. */
  taille: number;
  reste: boolean;
  reserve: string;
  options: string;
}

export interface DisqueRecette {
  chemin: string;
  effacement: "aucun" | "partial" | "full";
  serie: string;
  partitions: Volume[];
}

export interface Groupe { nom: string; supports: string[]; volumes: Volume[] }
export interface Grappe { nom: string; niveau: number; membres: string[]; secours: string[]; lvm: boolean }
export interface Recette { disques: DisqueRecette[]; groupes: Groupe[]; grappes: Grappe[] }

export const FORMATS: Record<Format, { nom: string; aide: string }> = {
  ext4: { nom: "Fichiers (ext4)", aide: "Le format habituel de Debian." },
  xfs: { nom: "Fichiers (XFS)", aide: "Adapté aux très gros fichiers." },
  ext3: { nom: "Fichiers (ext3)", aide: "Ancien format." },
  ext2: { nom: "Fichiers (ext2)", aide: "Ancien format, sans journal." },
  swap: { nom: "Mémoire d’échange", aide: "Prend le relais quand la mémoire vive est pleine." },
  efi: { nom: "Démarrage UEFI (EFI)", aide: "Demandée par les appareils récents. Montée sur /boot/efi." },
  biosgrub: { nom: "Démarrage BIOS", aide: "Pour les anciens appareils. Première du disque, 4 Mo au plus." },
  "lvm-pv": { nom: "Part d’un volume réuni (LVM)", aide: "Se partage ensuite en volumes, plus bas." },
  "raid-member": { nom: "Part d’un groupe RAID", aide: "RAID répartit les données sur plusieurs disques. Le groupe se règle plus bas." },
};

/** Les formats qui portent des fichiers : eux seuls ont un dossier, une réserve et des options. */
export const avecDossier = (f: Format) => ["ext4", "ext3", "ext2", "xfs", "efi"].includes(f);
export const NIVEAUX: Record<string, string> = {
  1: "RAID 1 : copie identique sur chaque disque", 0: "RAID 0 : disques additionnés, sans protection",
  5: "RAID 5 : supporte la perte d’un disque", 6: "RAID 6 : supporte la perte de deux disques", 10: "RAID 10 : copies additionnées",
};
const MINIMUM: Record<number, number> = { 0: 2, 1: 2, 5: 3, 6: 4, 10: 4 };

export const taille = (v: Pick<Volume, "taille" | "reste">): string =>
  v.reste ? "Tout l’espace restant" : v.taille >= 1000 ? `${(v.taille / 1000).toLocaleString("fr-FR", { maximumFractionDigits: 1 })} Go` : `${v.taille} Mo`;

export const volume = (v: Partial<Volume> & Pick<Volume, "id">): Volume => ({ format: "ext4", montage: "", taille: 0, reste: false, reserve: "", options: "", ...v });
const efi = volume({ id: "part1", format: "efi", montage: "/boot/efi", taille: 512 });
const boot = volume({ id: "part2", montage: "/boot", taille: 1000 });
const disque = (d: Partial<DisqueRecette> & Pick<DisqueRecette, "chemin" | "partitions">): DisqueRecette => ({ effacement: "aucun", serie: "", ...d });

/** Des points de départ que le moteur accepte tels quels : personne ne commence par une page vide. */
export const DEPARTS: Record<string, { nom: string; recette: Recette }> = {
  simple: {
    nom: "Un disque, partitions simples",
    recette: { grappes: [], groupes: [], disques: [disque({ chemin: "/dev/sda", partitions: [efi, boot, volume({ id: "part3", format: "swap", taille: 4000 }), volume({ id: "part4", montage: "/", reste: true })] })] },
  },
  lvm: {
    nom: "Un disque, volumes redimensionnables (LVM)",
    recette: {
      grappes: [], disques: [disque({ chemin: "/dev/sda", partitions: [efi, boot, volume({ id: "part3", format: "lvm-pv", reste: true })] })],
      groupes: [{ nom: "vg1", supports: ["part3"], volumes: [volume({ id: "racine", montage: "/", taille: 40000 }), volume({ id: "echange", format: "swap", taille: 4000 }), volume({ id: "donnees", montage: "/srv", reste: true })] }],
    },
  },
  plusieurs: {
    nom: "Deux disques réunis pour les données (LVM)",
    recette: {
      grappes: [],
      disques: [
        disque({ chemin: "/dev/sda", partitions: [efi, boot, volume({ id: "part3", format: "lvm-pv", reste: true })] }),
        disque({ chemin: "/dev/sdb", effacement: "partial", partitions: [volume({ id: "part4", format: "lvm-pv", reste: true })] }),
      ],
      groupes: [{ nom: "vg1", supports: ["part3", "part4"], volumes: [volume({ id: "racine", montage: "/", taille: 60000 }), volume({ id: "echange", format: "swap", taille: 8000 }), volume({ id: "donnees", montage: "/srv", reste: true })] }],
    },
  },
};

/** Les exemples, posés sur des disques connus et sur leur mode de démarrage. */
export function exemples(chemins: string[], bios: boolean): { nom: string; recette: Recette }[] {
  return Object.values(DEPARTS).flatMap(({ nom, recette }) => {
    if (recette.disques.length > chemins.length) return [];
    const disques = recette.disques.map((d, i) => ({
      ...d,
      chemin: chemins[i]!,
      partitions: d.partitions.map((p) => (bios && p.format === "efi" ? volume({ id: p.id, format: "biosgrub", taille: 1 }) : p)),
    }));
    return [{ nom, recette: { ...recette, disques } }];
  });
}

const CHEMIN = /^\/dev\/((sd|hd|vd|xvd)[a-z]+|mmcblk\d+|nvme\d+n\d+)$/;
const NOM = /^[a-z0-9_][a-z0-9_-]{0,126}$/i;
const double = (l: string[]) => l.find((x, i) => l.indexOf(x) !== i);
export const partitionsDe = (r: Recette) => r.disques.flatMap((d) => d.partitions);
export const libre = (pris: string[], prefixe: string) => { let i = 1; while (pris.includes(`${prefixe}${i}`)) i += 1; return `${prefixe}${i}`; };

/** Ce qui empêche d'enregistrer. Le moteur ne donne que le premier refus ; l'écran les donne tous. */
export function refusRecette(r: Recette, disquesConnus?: string[], appareil = "l’appareil de référence"): string[] {
  const refus: string[] = [];
  const chemins = r.disques.map((d) => d.chemin);
  if (r.disques.length === 0) refus.push("Ajoutez au moins un disque.");
  for (const d of r.disques) {
    if (!CHEMIN.test(d.chemin)) refus.push(`« ${d.chemin || "Disque sans chemin"} » n’est pas un disque entier. Exemple : /dev/sda`);
    else if (disquesConnus && disquesConnus.length > 0 && !disquesConnus.includes(d.chemin)) refus.push(`${d.chemin} n’existe pas sur ${appareil}.`);
    if (d.partitions.length === 0) refus.push(`${d.chemin} n’a aucune partition.`);
    if (d.partitions.filter((p) => p.reste).length > 1) refus.push(`Sur ${d.chemin}, une seule partition peut prendre l’espace restant.`);
    d.partitions.forEach((p, i) => { if (p.format === "biosgrub" && (i > 0 || p.reste || p.taille > 4)) refus.push("La partition de démarrage BIOS doit être la première du disque et faire 4 Mo au plus."); });
  }
  if (double(chemins)) refus.push(`${double(chemins)} est présent deux fois.`);
  const parts = partitionsDe(r);
  const idDouble = double(parts.map((p) => p.id));
  if (idDouble) refus.push(`Deux partitions portent l’identifiant « ${idDouble} ».`);
  const tous = [...parts, ...r.groupes.flatMap((g) => g.volumes)];
  for (const v of tous) {
    if (!v.reste && v.taille <= 0) refus.push(`Donnez une taille à « ${v.id} ».`);
    if (avecDossier(v.format) && !v.montage.startsWith("/")) refus.push(`Donnez un dossier à « ${v.id} ». Exemple : /srv`);
  }
  // En RAID, chaque disque a sa partition EFI : le moteur les tient à jour toutes.
  const montageDouble = double(tous.filter((v) => avecDossier(v.format) && v.montage && !(v.format === "efi" && r.grappes.length > 0)).map((v) => v.montage));
  if (montageDouble) refus.push(`Le dossier ${montageDouble} est utilisé deux fois.`);
  // En RAID, les grappes hors volume réuni portent / — ou /boot quand la racine est dans un volume réuni.
  const miroirs = r.grappes.filter((g) => !g.lvm).length;
  if (r.grappes.length === 0 && !parts.some((p) => p.montage === "/boot")) refus.push("Il manque une partition pour /boot, directement sur un disque.");
  if (!tous.some((v) => v.montage === "/") && !(miroirs > 0 && r.groupes.length === 0)) refus.push("Il manque la racine du système, montée sur /.");
  if (r.grappes.length > 0) refus.push(...refusRaid(r, miroirs));
  for (const g of r.groupes) {
    if (g.supports.length === 0) refus.push(`Le volume réuni « ${g.nom} » n’utilise aucune partition.`);
    if (g.volumes.filter((v) => v.reste).length > 1) refus.push(`Dans « ${g.nom} », un seul volume peut prendre l’espace restant.`);
  }
  const reunies = [...parts.filter((p) => p.format === "lvm-pv").map((p) => p.id), ...r.grappes.filter((g) => g.lvm).map((g) => g.nom)];
  const servies = r.groupes.flatMap((g) => g.supports);
  for (const p of reunies) if (!servies.includes(p)) refus.push(`« ${p} » n’appartient à aucun volume réuni.`);
  if (double(servies)) refus.push(`« ${double(servies)} » appartient à deux volumes réunis.`);
  const enRaid = r.grappes.flatMap((g) => [...g.membres, ...g.secours]);
  for (const g of r.grappes) if (g.membres.length < (MINIMUM[g.niveau] ?? 2)) refus.push(`« ${g.nom} » demande au moins ${MINIMUM[g.niveau] ?? 2} parts.`);
  for (const p of parts) if (p.format === "raid-member" && !enRaid.includes(p.id)) refus.push(`« ${p.id} » n’appartient à aucun groupe RAID.`);
  if (double(enRaid)) refus.push(`« ${double(enRaid)} » sert deux fois dans les groupes RAID.`);
  return [...new Set(refus)];
}

/** Ce que le générateur du moteur (`preseed/partition.rs`) exige en plus d’une recette RAID. */
function refusRaid(r: Recette, miroirs: number): string[] {
  const refus: string[] = [];
  const demarre = (p: Volume | undefined) => p?.format === "efi" || p?.format === "biosgrub";
  if (partitionsDe(r).some((p) => !demarre(p) && p.format !== "raid-member")) refus.push("Avec RAID, les disques ne portent que la partition de démarrage et des parts RAID.");
  if (r.disques.some((d) => !demarre(d.partitions[0]))) refus.push("Avec RAID, chaque disque commence par une partition de démarrage, UEFI (EFI) ou BIOS.");
  if (r.disques.some((d) => d.partitions.filter(demarre).length > 1)) refus.push("Avec RAID, une seule partition de démarrage par disque.");
  if (partitionsDe(r).some((p) => p.format === "efi" && (p.montage !== "/boot/efi" || p.options.trim() !== ""))) refus.push("Avec RAID, la partition de démarrage UEFI se monte sur /boot/efi, sans option.");
  if (new Set(r.disques.map((d) => JSON.stringify(d.partitions.map((p) => [p.format, p.reste || p.taille])))).size > 1) refus.push("Avec RAID, partitionnez tous les disques à l’identique.");
  if (r.groupes.length === 0) {
    if (miroirs > 1) refus.push("Sans volume réuni, un seul groupe RAID : il porte la racine /.");
  } else {
    if (r.grappes.length !== 2 || miroirs !== 1 || r.groupes.length !== 1 || r.groupes[0]!.supports.length !== 1) refus.push("Avec LVM, il faut deux groupes RAID : un pour /boot, un pour l’unique volume réuni.");
    if (r.groupes.some((g) => g.volumes.some((v) => v.montage === "/boot"))) refus.push("/boot est porté par un groupe RAID, pas par un volume.");
  }
  const disqueDe = new Map(r.disques.flatMap((d) => d.partitions.map((p) => [p.id, d.chemin] as const)));
  for (const g of r.grappes) {
    const prises = [...g.membres, ...g.secours];
    if (new Set(prises.map((id) => disqueDe.get(id))).size < prises.length) refus.push(`« ${g.nom} » doit prendre chacune de ses parts sur un disque différent.`);
    if (g.niveau === 0 && g.secours.length > 0) refus.push(`« ${g.nom} » : le RAID 0 n’a pas de disque de secours.`);
  }
  return refus;
}

/* ----------------------------------------------------------------- Capacités */

export interface Bilan { texte: string; depasse: boolean }

/** Membres porteurs de données d’une grappe, par niveau. */
const PORTEURS: Record<number, (membres: number) => number> = { 0: (n) => n, 1: () => 1, 5: (n) => n - 1, 6: (n) => n - 2, 10: (n) => Math.floor(n / 2) };
const somme = (l: number[]) => l.reduce((total, x) => total + x, 0);
const mo = (x: number) => taille({ taille: x, reste: false });

/**
 * La place prise et laissée, disque par disque, grappe par grappe, volume réuni par volume réuni. `capacites` est en Mo.
 * Une estimation pendant la saisie : le moteur reste seul juge. Nul tant qu’une capacité manque.
 */
export function bilans(r: Recette, capacites: Record<string, number>): { disques: (Bilan | null)[]; grappes: (Bilan | null)[]; groupes: (Bilan | null)[] } {
  const tailles = new Map<string, number | undefined>();
  const connues = (ids: string[]) => {
    const valeurs = ids.map((id) => tailles.get(id));
    return ids.length > 0 && valeurs.every((v) => v !== undefined) ? (valeurs as number[]) : null;
  };
  const disques = r.disques.map((d) => {
    const capacite = capacites[d.chemin];
    // La table de partitions et l’alignement prennent un peu de place.
    const marge = d.partitions.some((p) => p.format === "efi" || p.format === "biosgrub") ? 2 : 1;
    const libre = capacite === undefined ? undefined : capacite - marge - somme(d.partitions.map((p) => (p.reste ? 0 : p.taille)));
    for (const p of d.partitions) tailles.set(p.id, !p.reste ? p.taille : libre === undefined ? undefined : Math.max(0, libre));
    if (capacite === undefined || libre === undefined) return null;
    if (libre < 0) return { texte: `Partitions trop grandes de ${mo(-libre)} pour ce disque de ${mo(capacite)}.`, depasse: true };
    return { texte: `Disque de ${mo(capacite)} : ${mo(libre)} ${d.partitions.some((p) => p.reste) ? "pour l’espace restant" : "non attribués"}.`, depasse: false };
  });
  const grappes = r.grappes.map((g) => {
    const minimum = MINIMUM[g.niveau] ?? 2;
    const membres = g.membres.length >= minimum ? connues(g.membres) : null;
    const utile = membres ? Math.min(...membres) * (PORTEURS[g.niveau] ?? (() => 1))(membres.length) : undefined;
    tailles.set(g.nom, utile);
    if (g.membres.length < minimum) return { texte: `${g.membres.length} part(s) : ce niveau en demande au moins ${minimum}.`, depasse: true };
    return utile === undefined ? null : { texte: `Capacité utile estimée : ${mo(utile)}.`, depasse: false };
  });
  const groupes = r.groupes.map((g) => {
    const supports = connues(g.supports);
    if (!supports) return null;
    const capacite = somme(supports);
    // Un volume « espace restant » ne réserve que son minimum.
    const libre = capacite - somme(g.volumes.map((v) => v.taille));
    return libre < 0
      ? { texte: `Volumes trop grands de ${mo(-libre)} pour ce groupe de ${mo(capacite)}.`, depasse: true }
      : { texte: `${mo(libre)} libres sur ${mo(capacite)}.`, depasse: false };
  });
  return { disques, grappes, groupes };
}

/** Recettes que le moteur enregistre, puis refuse au moment de préparer l'installation. */
export function refusInstallation(r: Recette): string[] {
  const refus: string[] = [];
  const parts = partitionsDe(r);
  // En RAID, le moteur juge la recette à l’enregistrement avec le générateur lui-même.
  if (r.grappes.length === 0 && r.disques.length > 1 && (r.groupes.length === 0 || r.disques.slice(1).some((d) => d.partitions.some((p) => p.format !== "lvm-pv")))) refus.push("Avec plusieurs disques, tout ce qui suit le premier doit servir à un volume réuni (LVM).");
  if (parts.some((p) => p.format === "efi") && parts.some((p) => p.format === "biosgrub")) refus.push("Choisissez un seul démarrage : UEFI ou BIOS.");
  if (parts.some((p) => p.format === "efi" && p.reste)) refus.push("La partition de démarrage UEFI demande une taille fixe.");
  if (r.groupes.some((g) => g.volumes.length === 0)) refus.push("Un volume réuni est vide : ajoutez-y au moins un volume.");
  if ([...parts, ...r.groupes.flatMap((g) => g.volumes)].some((v) => avecDossier(v.format) && !/^\/[a-z0-9/_.-]*$/i.test(v.montage))) refus.push("Un dossier contient un caractère refusé. Lettres sans accent, chiffres, points et tirets seulement.");
  if (r.groupes.some((g) => !NOM.test(g.nom) || g.volumes.some((v) => !NOM.test(v.id)))) refus.push("Un nom de volume contient un caractère refusé.");
  return refus;
}

/* --------------------------------------------------------------------- Réseau */

export interface CarteReseau {
  mac: string;
  mode: "dhcp" | "static" | "disabled";
  ip: string; prefixe: string; passerelle: string; dns: string;
  vlan: string;
  /** Nom du groupe de cartes réunies, vide si la carte reste seule. */
  groupe: string;
  porteuse: boolean;
  repartition: string;
  /** Désignée par son rang dans l’inventaire ; l’écran ne propose pas ce choix mais le conserve. */
  parRang?: boolean;
}

export const carteReseau = (c: Partial<CarteReseau> = {}): CarteReseau => ({ mac: "", mode: "dhcp", ip: "", prefixe: "24", passerelle: "", dns: "", vlan: "", groupe: "", porteuse: false, repartition: "active-backup", ...c });

export const REPARTITIONS: Record<string, string> = {
  "active-backup": "Une carte de secours (conseillé)", "802.3ad": "Débit partagé, avec un commutateur LACP (802.3ad)", "balance-rr": "À tour de rôle (balance-rr)",
  "balance-xor": "Selon le destinataire (balance-xor)", broadcast: "Envoi sur toutes les cartes (broadcast)", "balance-tlb": "Envoi équilibré (balance-tlb)", "balance-alb": "Envoi et réception équilibrés (balance-alb)",
};

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;
const MAC = /^([0-9a-f]{2}:){5}[0-9a-f]{2}$/;
const nombre = (ip: string) => ip.split(".").reduce((n, o) => n * 256 + Number(o), 0);

/** La carte qui porte la route par défaut : la principale, ou celle qui porte l’adresse de son groupe. */
export const porteLaRoute = (c: Pick<CarteReseau, "groupe" | "porteuse">, principale: boolean, groupePrincipal: string) =>
  principale || (c.porteuse && c.groupe !== "" && c.groupe === groupePrincipal);

/** Une adresse fixe est complète ou refusée : le moteur veut le DNS, et la passerelle sur la carte qui porte la route par défaut. */
export function refusAdresse(c: Pick<CarteReseau, "ip" | "prefixe" | "passerelle" | "dns">, route: boolean): Partial<Record<"ip" | "prefixe" | "passerelle" | "dns", string>> {
  const p = Number(c.prefixe);
  const prefixeOk = /^\d+$/.test(c.prefixe) && p >= 1 && p <= 32;
  const bloc = 2 ** (32 - p);
  const dns = c.dns.split(/[\s,]+/).filter(Boolean);
  return {
    ...(IPV4.test(c.ip) ? {} : { ip: "Exemple : 192.0.2.40" }),
    ...(prefixeOk ? {} : { prefixe: "De 1 à 32." }),
    ...(!route && c.passerelle === "" ? {} : !IPV4.test(c.passerelle) ? { passerelle: "Exemple : 192.0.2.1" } : c.passerelle === c.ip ? { passerelle: "Différente de l’adresse de l’appareil." }
      : prefixeOk && IPV4.test(c.ip) && Math.floor(nombre(c.ip) / bloc) !== Math.floor(nombre(c.passerelle) / bloc) ? { passerelle: "Elle doit être dans le même réseau que l’adresse." } : {}),
    ...(dns.length > 0 && dns.every((d) => IPV4.test(d)) ? {} : { dns: "Au moins une adresse. Exemple : 192.0.2.1" }),
  };
}

/** La carte du démarrage PXE de l’appareil de référence : nulle si elle est inconnue, `undefined` sans le droit de lire l’inventaire. */
export type Demarrage = string | null | undefined;

/** Un VLAN se pose sur toute carte seule, sauf sur la principale quand c’est aussi celle du démarrage PXE. */
export function refusVlan(c: Pick<CarteReseau, "mac" | "vlan" | "groupe">, principale: boolean, demarrage: Demarrage): string | null {
  if (!c.vlan) return null;
  if (c.groupe) return "une carte réunie ne porte pas de réseau virtuel (VLAN).";
  if (!(/^\d+$/.test(c.vlan) && Number(c.vlan) >= 1 && Number(c.vlan) <= 4094)) return "le numéro de VLAN va de 1 à 4094.";
  // Sans adresse MAC, la principale est celle qui a démarré par le réseau.
  if (principale && (!c.mac || c.mac === demarrage)) return "la carte de démarrage PXE ne porte pas de réseau virtuel (VLAN) quand elle est la carte principale.";
  if (principale && demarrage === null) return "pour un réseau virtuel (VLAN) sur la carte principale, choisissez un appareil de référence dont la carte de démarrage PXE est connue.";
  return null;
}

/** Ce que la fenêtre d’une carte enregistre : une carte réunie n’a pas de VLAN, et seule la porteuse du groupe a une adresse. */
export const appliquerCarte = (c: CarteReseau): CarteReseau =>
  ({ ...c, vlan: c.groupe ? "" : c.vlan, mode: c.groupe && !c.porteuse && c.mode === "static" ? "dhcp" : c.mode });

export function refusCartes(cartes: CarteReseau[], principale: number, demarrage?: Demarrage): string[] {
  const refus: string[] = [];
  const nom = (c: CarteReseau, i: number) => c.mac || `Carte ${i + 1}`;
  cartes.forEach((c, i) => {
    const role = i === principale;
    if (c.mac && !MAC.test(c.mac)) refus.push(`${nom(c, i)} : adresse MAC incorrecte. Exemple : 02:00:00:00:00:01`);
    if (!c.mac && (c.groupe || (!role && c.mode !== "disabled"))) refus.push(`${nom(c, i)} : indiquez son adresse MAC.`);
    if (role && c.mode === "disabled") refus.push("La carte principale ne peut pas être désactivée.");
    if (c.mode === "static" && Object.keys(refusAdresse(c, porteLaRoute(c, role, cartes[principale]?.groupe ?? ""))).length > 0) refus.push(`${nom(c, i)} : adresse fixe incomplète.`);
    const vlan = refusVlan(c, role, demarrage);
    if (vlan) refus.push(`${nom(c, i)} : ${vlan}`);
    if (c.groupe && !/^[a-z][a-z0-9_-]{0,14}$/i.test(c.groupe)) refus.push(`« ${c.groupe} » : 15 caractères au plus, en commençant par une lettre.`);
  });
  const macDouble = double(cartes.map((c) => c.mac).filter(Boolean));
  if (macDouble) refus.push(`${macDouble} est présente deux fois.`);
  for (const g of new Set(cartes.map((c) => c.groupe).filter(Boolean))) {
    const membres = cartes.filter((c) => c.groupe === g);
    if (membres.length < 2) refus.push(`« ${g} » demande au moins deux cartes.`);
    if (membres.filter((c) => c.porteuse).length !== 1) refus.push(`Dans « ${g} », une carte, et une seule, porte l’adresse.`);
    else if (membres.some((c) => c.porteuse && c.mode === "disabled")) refus.push(`Dans « ${g} », la carte qui porte l’adresse est désactivée.`);
  }
  return refus;
}

/* ------------------------------------------------------------- Formats du moteur */

type Brut = Record<string, any>;

export type Plan = "partition_recipe" | "network_plan" | "disk_constraints" | "wipe_plan";

/** Vide : rien de réglé. Une erreur si le texte n’est pas un objet JSON. */
export function lirePlan(texte: string): Brut | null {
  const net = texte.trim();
  if (!net || net === "null" || net === "[]") return null;
  const lu: unknown = JSON.parse(net);
  if (!lu || typeof lu !== "object" || Array.isArray(lu)) throw new Error("Le plan doit être un objet JSON.");
  return lu as Brut;
}

const ecrirePlan = (plan: object | null): string => (plan ? JSON.stringify(plan, null, 2) : "");
const liste = (x: unknown): Brut[] => (Array.isArray(x) ? x.filter((y) => y && typeof y === "object") : []);
const textes = (x: unknown): string[] => (Array.isArray(x) ? x.map(String) : []);
const mots = (x: string): string[] => x.split(/[\s,]+/).filter(Boolean);

const lireVolume = (v: Brut, id: unknown): Volume => volume({
  id: String(id ?? ""), format: v.fs in FORMATS ? (v.fs as Format) : "ext4", montage: String(v.mount ?? ""), taille: Number(v.size_mb) || 0, reste: Boolean(v.fill),
  reserve: v.reserved_pct == null ? "" : String(v.reserved_pct), options: textes(v.mount_options).join(" "),
});

const volumeJson = (v: Volume) => ({
  fs: v.format, ...(v.montage ? { mount: v.montage } : {}), ...(v.reste ? { fill: true } : { size_mb: v.taille }),
  ...(v.reserve ? { reserved_pct: Number(v.reserve) } : {}), ...(v.options ? { mount_options: mots(v.options) } : {}),
});

export function lireRecette(recette: string, contraintes: string, effacement: string): Recette | null {
  const plan = lirePlan(recette);
  if (!plan) return null;
  const series = lirePlan(contraintes) ?? {};
  const modes = lirePlan(effacement) ?? {};
  return {
    disques: liste(plan.disks).map((d) => {
      const chemin = String(d.path ?? "");
      const mode = modes[chemin];
      return disque({
        chemin, serie: String(series[chemin] ?? ""), effacement: mode === "partial" || mode === "full" ? mode : "aucun",
        partitions: liste(d.partitions).map((p) => lireVolume(p, p.id)),
      });
    }),
    groupes: liste(plan.vgs).map((g) => ({ nom: String(g.name ?? ""), supports: textes(g.pvs), volumes: liste(plan.logical_volumes).filter((v) => v.vg === g.name).map((v) => lireVolume(v, v.name)) })),
    grappes: liste(plan.raid_arrays).map((g) => ({ nom: String(g.name ?? ""), niveau: Number(g.level), membres: textes(g.members), secours: textes(g.spares), lvm: Boolean(g.is_pv) })),
  };
}

export function ecrireRecette(r: Recette): Record<"partition_recipe" | "disk_constraints" | "wipe_plan", string> {
  const objet = (paires: [string, string][]) => (paires.length > 0 ? Object.fromEntries(paires) : null);
  return {
    partition_recipe: ecrirePlan({
      target_disks: r.disques.map((d) => d.chemin),
      disks: r.disques.map((d) => ({ path: d.chemin, partitions: d.partitions.map((p) => ({ id: p.id, ...volumeJson(p) })) })),
      raid_arrays: r.grappes.map((g) => ({ name: g.nom, level: g.niveau, members: g.membres, spares: g.secours, is_pv: g.lvm })),
      vgs: r.groupes.map((g) => ({ name: g.nom, pvs: g.supports })),
      logical_volumes: r.groupes.flatMap((g) => g.volumes.map((v) => ({ vg: g.nom, name: v.id, ...volumeJson(v) }))),
    }),
    disk_constraints: ecrirePlan(objet(r.disques.filter((d) => d.serie).map((d) => [d.chemin, d.serie]))),
    wipe_plan: ecrirePlan(objet(r.disques.filter((d) => d.effacement !== "aucun").map((d) => [d.chemin, d.effacement]))),
  };
}

export function lireReseau(texte: string): { cartes: CarteReseau[]; principale: number } {
  const plan = lirePlan(texte) ?? {};
  return {
    principale: Number(plan.primary) || 0,
    cartes: liste(plan.interfaces).map((c) => carteReseau({
      mac: String(c.match?.mac ?? "").toLowerCase(), mode: ["static", "disabled"].includes(c.mode) ? c.mode : "dhcp", ip: String(c.static?.ip ?? ""), prefixe: String(c.static?.cidr ?? "24"),
      passerelle: String(c.static?.gateway ?? ""), dns: textes(c.static?.dns).join(" "), vlan: c.vlan?.id ? String(c.vlan.id) : "", groupe: String(c.bond?.name ?? ""), porteuse: c.bond?.role === "master",
      repartition: String(c.bond?.mode ?? "active-backup"), ...(c.match_by === "index" ? { parRang: true } : {}),
    })),
  };
}

export function ecrireReseau(cartes: CarteReseau[], principale: number): string {
  if (cartes.length === 0) return "";
  return ecrirePlan({
    primary: principale,
    interfaces: cartes.map((c, index) => ({
      index, match_by: c.parRang ? "index" : c.mac ? "mac" : "primary", mode: c.mode, ...(c.mac ? { match: { mac: c.mac } } : {}),
      ...(c.mode === "static" ? { static: { ip: c.ip, cidr: Number(c.prefixe), gateway: c.passerelle, dns: mots(c.dns) } } : {}),
      ...(c.vlan ? { vlan: { id: Number(c.vlan) } } : {}),
      ...(c.groupe ? { bond: { name: c.groupe, role: c.porteuse ? "master" : "slave", ...(c.porteuse ? { mode: c.repartition } : {}) } } : {}),
    })),
  });
}
