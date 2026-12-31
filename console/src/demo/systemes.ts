/** Les systèmes de la maquette : ce qui se télécharge ou se supprime ici ne dure que le temps de la page. */
import { ErreurApi } from "../api/client.ts";
import type { Catalogue, EtatCatalogue, EtatSysteme, MediaImporte, OffresMedias, Systeme, Systemes, SystemeService, UsagesSysteme } from "../api/types.ts";

const LIBRE = { allowed: true, reason: null };

const image = (id: string, distro: string, titre: string, version: string, state: EtatSysteme, autres: Partial<Systeme> = {}): Systeme => ({
  id, distro, title: `${titre} ${version}`, version, arch: "amd64", state, enabled: state !== "disabled", progress: null, error: null,
  size_bytes: 512 * 1024 * 1024, downloaded_at: state === "ready" || state === "disabled" ? "2026-12-20T08:00:00Z" : null,
  updated_at: "2026-12-20T08:00:00Z", iso_retained: null,
  actions: state === "pending" || state === "downloading" ? null : { enable: LIBRE, download: LIBRE, delete: LIBRE },
  ...autres,
});

let images: Systeme[] = [
  image("1", "debian", "Debian", "13.8", "ready"),
  image("2", "ubuntu", "Ubuntu Server", "26.04.1", "ready", { iso_retained: true }),
  image("3", "fedora", "Fedora Server", "43", "failed", { error: "Le miroir de téléchargement n’a pas répondu." }),
];
let medias: MediaImporte[] = [
  { key: "proxmox/9.2-1/amd64", family: "proxmox", title: "Proxmox VE 9.2-1", version: "9.2-1", arch: "amd64", editions: [], state: "ready", size_bytes: 3_400_000_000, delete: LIBRE },
  { key: `rhel9/${"a".repeat(64)}`, family: "rhel", title: "Red Hat Enterprise Linux 9.8", version: "9.8", arch: "amd64", editions: [], state: "ready", size_bytes: 14_470_000_000, delete: { allowed: false, reason: "Une installation en cours ou prévue utilise ce média (srv-sauvegarde). Attendez sa fin ou annulez-la." } },
  { key: `windows/${"b".repeat(64)}`, family: "windows", title: "Windows 11", version: null, arch: "amd64", editions: ["Windows 11 Famille", "Windows 11 Professionnel"], state: "ready", size_bytes: 6_900_000_000, delete: LIBRE },
];
let automatique: Catalogue["auto"] = { enabled: false, interval_hours: 168 };
let servicePresent = true;

export function systemeServiceDemo(): SystemeService {
  return {
    name: "Alpine", version: "3.22", state: servicePresent ? "ready" : "absent",
    progress: null, message: null, job: null, size_bytes: servicePresent ? 512 * 1024 * 1024 : 0,
    actions: { download: servicePresent ? null : LIBRE, delete: servicePresent ? LIBRE : null },
  };
}

export function preparerServiceDemo() {
  servicePresent = true;
}

export function retirerServiceDemo() {
  servicePresent = false;
}

export function bibliothequeDemo(vide: boolean): Systemes {
  const presentes = vide ? images.slice(0, 1) : images;
  return {
    images: presentes,
    media: vide ? [] : medias,
    preparations: [],
    service: { version: "3.22", state: "ready", job: null },
    active: presentes.some((i) => i.state === "pending" || i.state === "downloading"),
  };
}

export const usagesDemo = (id: string): UsagesSysteme =>
  id === "1"
    ? { models: [{ id: "serveur", name: "Serveur" }], devices: [] }
    : { models: [], devices: [] };

export const usagesMediaDemo = (cle: string): UsagesSysteme =>
  cle.startsWith("rhel9/")
    ? { models: [], devices: [{ id: "4", label: "srv-sauvegarde", reason: "Installation en cours ou prévue" }] }
    : { models: [], devices: [] };

export function retirerMediaDemo(cle: string) {
  medias = medias.filter((m) => m.key !== cle);
}

const changer = (id: string, change: (i: Systeme) => Systeme) => {
  images = images.map((i) => (i.id === id ? change(i) : i));
};

export const activerDemo = (id: string, enabled: boolean) => changer(id, (i) => ({ ...i, enabled, state: enabled ? "ready" : "disabled" }));
export const telechargerDemo = (id: string) => changer(id, (i) => ({ ...i, enabled: true, state: "pending", error: null, actions: null }));

export function supprimerSystemeDemo(id: string) {
  if (usagesDemo(id).models?.length) throw new ErreurApi(409, "Cette image est requise par des modèles d’installation. Modifiez les modèles avant de la supprimer.");
  images = images.filter((i) => i.id !== id);
}

const VERSIONS: [string, string, string, string | null, string[]][] = [
  ["debian", "Debian", "13 · trixie", "Stable", ["13.8", "13.7"]],
  ["ubuntu", "Ubuntu Server", "26.04 · resolute", null, ["26.04.1"]],
  ["proxmox", "Proxmox VE", "9", null, ["9.2-1"]],
  ["fedora", "Fedora Server", "43", null, ["43"]],
  ["almalinux", "AlmaLinux", "10", null, ["10.1"]],
  ["rocky", "Rocky Linux", "10", null, ["10.1"]],
  ["centos", "CentOS Stream", "10", null, ["10"]],
];

export function catalogueDemo(): Catalogue {
  return {
    families: VERSIONS.map(([code, title, serie, channel, versions]) => ({
      code,
      title,
      series: [{
        name: serie,
        channel,
        versions: versions.map((version, rang) => {
          const presente = images.find((i) => i.distro === code && i.version === version);
          const state: EtatCatalogue = !presente ? "available" : presente.state === "ready" ? "downloaded" : presente.state === "pending" ? "pending" : "failed";
          return { version, latest: rang === 0, archived: false, cells: [{ value: `${code}:${version}`, state }, null] };
        }),
      }],
    })),
    refresh: { running: false, failed: false },
    auto: automatique,
    proxmox_unavailable: false,
    pxe_ready: true,
  };
}

const LANGUES = [["fr-fr", "Français"], ["en-us", "Anglais (États-Unis)"], ["de-de", "Allemand"]] as const;

export const offresDemo = (): OffresMedias => ({
  redhat: ["9.9", "9.8"].flatMap((version) => ["amd64", "arm64"].map((arch) => ({
    key: `${version}-${arch}`, version, arch, size: arch === "amd64" ? "15 Go" : "13 Go",
    state: version === "9.8" && arch === "amd64" ? "downloaded" as const : "available" as const,
  }))),
  evaluation: {
    versions: ["2025", "2022"].map((version) => ({ version, state: "available" as const, languages: LANGUES.map(([code]) => code) })),
    languages: LANGUES.map(([code, label]) => ({ code, label })),
  },
  hosts: [],
});

export function choisirDemo(valeurs: string[]) {
  for (const valeur of valeurs) {
    const [distro, version] = valeur.split(":");
    const famille = VERSIONS.find(([code]) => code === distro);
    if (!distro || !version || !famille) continue;
    const id = `${distro}-${version}`;
    images = [...images.filter((i) => i.id !== id && !(i.distro === distro && i.version === version)), image(id, distro, famille[1], version, "pending")];
  }
}

export const automatiserDemo = (reglage: Catalogue["auto"]) => {
  automatique = reglage;
};
