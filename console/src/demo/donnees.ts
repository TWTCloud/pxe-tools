/**
 * Données de la maquette que la coquille affiche ; chaque écran complète les siennes.
 * Tout est fictif : adresses 192.0.2.0/24, MAC 02:00:00:00:00:xx.
 */
import type { Moi, Notification, SystemeResume } from "../api/types.ts";

export const MOI: Moi = {
  id: 1,
  username: "admin",
  admin: true,
  permissions: [
    "devices.read", "devices.write", "devices.delete", "devices.power", "deployments.write", "disks.diagnose", "disks.wipe", "ansible.run", "remote_hosts.read", "remote_hosts.write", "activity.read", "applications.read", "applications.write", "applications.access",
    "activity.close", "jobs.read", "presets.read", "presets.write", "images.read", "images.write", "settings.read", "settings.write", "logs.read",
  ],
  sections: ["overview", "devices", "activity", "jobs", "images", "presets", "settings", "network", "ipxe", "ansible", "console", "certificates", "updates", "accounts", "profile"],
  sign_in: { external: false },
  version: "0.1.0 bêta 49",
  source: "https://github.com/TWTCloud/twt-deploy",
};

export const SYSTEMES: SystemeResume[] = [
  { id: "debian-13", family: "debian", version: "13.8" },
  { id: "ubuntu-26", family: "ubuntu", version: "26.04.1 LTS" },
  { id: "windows-11", family: "windows", version: "11 25H2" },
  { id: "proxmox-9", family: "proxmox", version: "9.2-1" },
];

const ilYA = (minutes: number) => Math.floor(Date.now() / 1000) - minutes * 60;

export const notifications = (): Notification[] => [
  { key: "n1", title: "L’installation d’atelier-05 a échoué", detail: "Le miroir de téléchargement n’a pas répondu.", href: "/admin/inventaire/atelier-05", app: "/appareils/atelier-05/suivi", tone: "error", at: ilYA(38) },
  { key: "n2", title: "Un nouvel appareil est apparu", detail: "Lenovo ThinkCentre M720q, prêt à installer.", href: "/admin/inventaire/02-00-00-00-00-07", app: "/appareils/02-00-00-00-00-07", tone: "info", at: ilYA(4) },
  { key: "n3", title: "atelier-01 est installé", detail: "Debian 13.8, en 18 minutes.", href: "/admin/inventaire/atelier-01", app: "/appareils/atelier-01", tone: "success", at: Date.parse("2026-12-12T10:42:00+01:00") / 1000 },
];
