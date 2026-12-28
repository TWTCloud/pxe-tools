/** Ce que la console déduit d’un relevé : le moteur donne les partitions et les compteurs SMART, pas leur sens. */
import type { DisqueAppareil, HistoriqueAppareil, Inventaire, Partition } from "./api/types.ts";

const nombre = (valeur: number) => (valeur >= 10 ? Math.round(valeur) : Math.round(valeur * 10) / 10).toLocaleString("fr-FR");

/** Unités décimales, comme sur les boîtes des disques. */
export function taille(octets: number | null): string {
  if (octets === null) return "–";
  const [diviseur, unite] = octets >= 1e12 ? [1e12, "To"] : octets >= 1e9 ? [1e9, "Go"] : [1e6, "Mo"];
  return `${nombre(octets / diviseur)} ${unite}`;
}

/** La somme des barrettes dit ce qui est installé ; sans elles, ce que le noyau voit. */
export function memoireMio({ memory_bytes, memory_modules }: Pick<Inventaire, "memory_bytes" | "memory_modules">): number {
  return memory_modules.reduce((total, b) => total + (b.size_mb ?? 0), 0) || (memory_bytes ?? 0) / 2 ** 20;
}

export function memoire(inventaire: Pick<Inventaire, "memory_bytes" | "memory_modules">): string | undefined {
  const gio = memoireMio(inventaire) / 1024;
  return gio ? `${nombre(gio)} Go` : undefined;
}

export function typeDisque({ transport, rotational, mmc }: DisqueAppareil): string {
  if (transport === "mmc") return mmc?.type === "SD" ? "Carte SD" : "Mémoire eMMC";
  if (transport === "nvme") return "SSD NVMe";
  if (transport === "usb") return "Disque USB";
  if (rotational) return "Disque dur";
  if (rotational === null) return "Disque";
  return transport === "sata" || transport === "ata" ? "SSD SATA" : "SSD";
}

export interface Sante {
  etat: "bonne" | "surveiller" | "remplacer" | "inconnue";
  libelle: string;
  conseil?: string;
}

export function santeDisque({ smart: { verdict, reallocated, pending } }: DisqueAppareil): Sante {
  if (verdict === "failed")
    return { etat: "remplacer", libelle: "À remplacer", conseil: "Le disque annonce lui-même une panne. Copiez vos fichiers et remplacez-le." };
  if (reallocated)
    return { etat: "surveiller", libelle: "À surveiller", conseil: `Le disque a déjà remplacé ${reallocated} ${reallocated > 1 ? "zones défectueuses" : "zone défectueuse"}. Il fonctionne encore : gardez une copie de vos fichiers et prévoyez son remplacement.` };
  if (pending)
    return { etat: "surveiller", libelle: "À surveiller", conseil: `${pending} ${pending > 1 ? "zones du disque n’ont" : "zone du disque n’a"} pas pu être relue${pending > 1 ? "s" : ""}. Gardez une copie de vos fichiers et testez le disque.` };
  return verdict === "passed" ? { etat: "bonne", libelle: "En bonne santé" } : { etat: "inconnue", libelle: "Santé inconnue" };
}

const LINUX = ["ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs"];
const AUTRES: Record<string, string> = {
  swap: "Mémoire d’échange",
  crypto_LUKS: "Partition chiffrée (LUKS)",
  BitLocker: "Partition chiffrée (BitLocker)",
  LVM2_member: "Volume LVM",
  linux_raid_member: "Grappe RAID",
};

/** Les partitions, ou le système de fichiers posé sur le disque entier. */
export function volumes(d: DisqueAppareil): Partition[] {
  if (d.partitions.length || !d.filesystem.fstype) return d.partitions;
  return [{ path: d.path, number: null, size_bytes: d.size_bytes, ...d.filesystem }];
}

const estLinux = (p: Partition) => LINUX.includes(p.fstype ?? "");
const estEfi = (p: Partition) => p.fstype === "vfat" && ((p.size_bytes ?? 0) < 2e9 || /efi/i.test(p.label ?? ""));

/** Estimation : de quoi démarrer (EFI ou échange) à côté d’une partition Linux ou Windows. */
export function disqueSysteme(d: DisqueAppareil): boolean {
  const v = volumes(d);
  return v.some((p) => estLinux(p) || p.fstype === "ntfs") && v.some((p) => estEfi(p) || p.fstype === "swap");
}

function contenuPartition(p: Partition, systeme: boolean, lu: boolean): string {
  if (estEfi(p)) return "Démarrage (EFI)";
  if (p.fstype === "ntfs" && (/recovery|récup|winre/i.test(p.label ?? "") || (p.size_bytes ?? 0) < 2e9)) return "Récupération Windows";
  if (estLinux(p) || p.fstype === "ntfs") {
    const format = p.fstype === "ntfs" ? "NTFS" : p.fstype;
    if (systeme) return p.fstype === "ntfs" ? "Windows (NTFS)" : `Système Linux (${format})`;
    return p.label ? `Fichiers « ${p.label} » (${format})` : `Fichiers (${format})`;
  }
  if (!p.fstype) return lu ? "Partition sans système de fichiers" : "Contenu non lu";
  return AUTRES[p.fstype] ?? `Partition ${p.fstype}`;
}

export function lignesPartitions(d: DisqueAppareil) {
  const systeme = disqueSysteme(d);
  return volumes(d).map((p, rang) => ({
    nom: p.path ?? `Partition ${p.number ?? rang + 1}`,
    contenu: contenuPartition(p, systeme, d.filesystem_status === "available"),
    taille: taille(p.size_bytes),
    format: p.fstype,
    libelle: p.label,
    uuid: p.uuid,
  }));
}

/** En deux mots, pour le schéma ; `null` : le disque est vide. */
export function contenuDisque(d: DisqueAppareil): string | null {
  const v = volumes(d);
  if (!v.length) return d.filesystem_status === "available" ? null : "Non lu";
  const systeme = disqueSysteme(d);
  if (v.some((p) => p.fstype === "ntfs")) return systeme ? "Windows" : "Fichiers Windows";
  if (v.some(estLinux)) return systeme ? "Linux" : "Fichiers Linux";
  return d.filesystem_status !== "available" && v.every((p) => !p.fstype) ? "Non lu" : "Autres données";
}

/** Ce que le schéma écrit sur un disque. `installe` : le nom du système d’un appareil installé, sinon rien n’est sûr. */
export function resumeDisque(d: DisqueAppareil, disques: DisqueAppareil[], installe: string | null): { contenu: string; systeme: boolean } {
  const systeme = installe !== null && disqueSysteme(d);
  const contenu = systeme && disques.filter(disqueSysteme).length === 1 ? installe : (contenuDisque(d) ?? "Vide");
  return { contenu, systeme };
}

type TestDisque = HistoriqueAppareil["disk_history"][number]["tests"][number];

export const SANS_IDENTIFIANT = "sans identifiant, seul disque de l’appareil";

/** L’identité à montrer pour un disque nommé par le moteur : jamais la taille qui en tient lieu. */
export const identiteDite = (cible: { path: string; serial: string }, disques: DisqueAppareil[]): string =>
  disques.find((d) => d.path === cible.path)?.identity.kind === "single" ? SANS_IDENTIFIANT : cible.serial;

/** Les tests d’un disque. Le moteur les range sous son identité en majuscules ; le relevé garde sa casse. */
export function testsDe({ disk_history }: HistoriqueAppareil, d: DisqueAppareil): TestDisque[] {
  const serie = (d.identity.kind === "single" ? null : (d.identity.value ?? d.serial))?.trim().toUpperCase();
  return disk_history.find((h) => h.serial === serie)?.tests ?? [];
}
