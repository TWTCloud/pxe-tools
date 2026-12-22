/**
 * Données de la maquette que la coquille affiche ; chaque écran complète les siennes.
 * Tout est fictif : adresses 192.0.2.0/24, MAC 02:00:00:00:00:xx.
 */
import type { AppareilResume, EtatAppareil, Moi, Notification, SystemeResume } from "../api/types.ts";

export const MOI: Moi = { username: "admin", admin: true, sign_in: { external: false }, version: "0.1.0 bêta 49" };

type Ligne = [id: string, hostname: string | null, vendor: string, model: string, octet: string, ip: number | null, etat: EtatAppareil, serie: string];

const LIGNES: Ligne[] = [
  ["atelier-01", "atelier-01", "Dell", "OptiPlex 7010", "01", 21, "installe", "EXEMPLE01"],
  ["atelier-02", "atelier-02", "HP", "EliteDesk 800 G6", "02", 22, "installe", "EXEMPLE02"],
  ["atelier-03", "atelier-03", "Dell", "PowerEdge T150", "03", 23, "installe", "EXEMPLE03"],
  ["atelier-04", "atelier-04", "Lenovo", "ThinkCentre M75q", "04", 24, "installation", "EXEMPLE04"],
  ["atelier-05", "atelier-05", "HP", "ProDesk 600 G5", "05", 25, "echec", "EXEMPLE05"],
  ["atelier-06", "atelier-06", "Dell", "OptiPlex 7010", "06", 26, "programmee", "EXEMPLE06"],
  ["02-00-00-00-00-07", null, "Lenovo", "ThinkCentre M720q", "07", 27, "pret", "EXEMPLE07"],
  ["02-00-00-00-00-08", null, "HP", "ProDesk 600 G5", "08", 28, "pret", "EXEMPLE08"],
  ["atelier-09", "atelier-09", "Dell", "Latitude 5420", "09", 29, "pret", "EXEMPLE09"],
  ["labo-01", "labo-01", "Supermicro", "SYS-5019C", "0a", 30, "inventaire", "EXEMPLE10"],
  ["labo-02", "labo-02", "", "", "0b", null, "attendu", ""],
];

export const APPAREILS: AppareilResume[] = LIGNES.map(([id, hostname, vendor, model, octet, ip, etat, serie]) => ({
  id,
  hostname,
  vendor,
  model,
  serial: serie,
  mac: `02:00:00:00:00:${octet}`,
  ip: ip === null ? null : `192.0.2.${ip}`,
  display_state: etat,
}));

export const SYSTEMES: SystemeResume[] = [
  { id: "debian-13", family: "debian", version: "13.8" },
  { id: "ubuntu-26", family: "ubuntu", version: "26.04.1 LTS" },
  { id: "windows-11", family: "windows", version: "11 25H2" },
  { id: "proxmox-9", family: "proxmox", version: "9.2-1" },
];

const ilYA = (minutes: number) => Math.floor(Date.now() / 1000) - minutes * 60;

export const notifications = (): Notification[] => [
  { key: "n1", title: "L’installation d’atelier-05 a échoué", detail: "Le miroir de téléchargement n’a pas répondu.", href: "#/appareils/atelier-05/suivi", tone: "error", at: ilYA(38) },
  { key: "n2", title: "Un nouvel appareil est apparu", detail: "Lenovo ThinkCentre M720q, prêt à installer.", href: "#/appareils/02-00-00-00-00-07", tone: "info", at: ilYA(4) },
  { key: "n3", title: "atelier-01 est installé", detail: "Debian 13.8, en 18 minutes.", href: "#/appareils/atelier-01", tone: "success", at: Date.parse("2026-12-12T10:42:00+01:00") / 1000 },
];
