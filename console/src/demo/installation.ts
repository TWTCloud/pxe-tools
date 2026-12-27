/** Les choix d’installation de la maquette, dits comme le moteur les sert. */
import type { FicheAppareil, OptionsInstallation, VerificationGroupee } from "../api/types.ts";

export const MODELES = [
  { id: "standard", name: "Serveur standard", series: "trixie", version: "", account: "admin", hostname_pattern: "", root_login: false },
  { id: "stockage", name: "Serveur de fichiers", series: "trixie", version: "", account: "admin", hostname_pattern: "", root_login: false },
];

/** Quelques réglages fins : le serveur en sert beaucoup plus. */
const REGLAGES_FINS: OptionsInstallation["debian"]["settings"] = [
  {
    id: "timezone",
    title: "Fuseau et horloge",
    fields: [
      { key: "opt_timezone", label: "Fuseau horaire", type: "text", value: "", help: "Exemple : Europe/Paris", choices: [] },
      { key: "opt_ntp", label: "Synchroniser l’heure", type: "choice", value: "", help: "", choices: [{ value: "", label: "Utiliser le modèle" }, { value: "true", label: "Oui" }, { value: "false", label: "Non" }] },
    ],
  },
  { id: "packages", title: "Paquets", fields: [{ key: "opt_pkgsel_include", label: "Paquets à ajouter", type: "text", value: "", help: "Exemple : vim curl", choices: [] }] },
];

const disques = (a: FicheAppareil): string[] =>
  (a.inventory?.disks ?? []).flatMap((d) => (d.identity.status === "valid" && d.identity.value ? [`${d.path}:${d.identity.value}`] : []));

export function optionsDemo(a: FicheAppareil): OptionsInstallation {
  const uefi = a.inventory?.firmware.boot_mode === "UEFI";
  return {
    debian: {
      images: [{ id: "debian-13", version: "13.8", series: "trixie" }],
      models: MODELES,
      // Un appareil déjà installé se réinstalle comme la dernière fois.
      saved: a.display_state === "installe"
        ? { model: "Serveur standard", series: "trixie", account: "admin", root_login: false, image: "debian-13", disk: disques(a)[0] ?? null }
        : null,
      domain: null,
      settings: REGLAGES_FINS,
    },
    linux: uefi ? { images: [{ id: "ubuntu-24.04", family: "ubuntu", version: "24.04" }, { id: "proxmox-9", family: "proxmox", version: "9.0" }], models: [] } : null,
    windows: uefi
      ? {
          models: [{ id: "poste", name: "Poste de bureau", label: "Windows 11 Professionnel", server: false, evaluation: false, iso: true }],
          languages: [{ code: "fr-FR", label: "Français (France)" }, { code: "en-US", label: "Anglais (États-Unis)" }],
          replaces: null,
        }
      : null,
    disks: disques(a),
    tested_disks: a.display_state === "diagnostic" ? disques(a) : null,
    network: { reservations: true, reserved_ip: a.reservation?.address ?? null, dns: ["192.0.2.1"] },
    ansible: null,
  };
}

/** Comme le moteur : un modèle Debian, un nom, un seul disque. */
export function verificationDemo(appareils: { id: string; fiche: FicheAppareil }[]): VerificationGroupee {
  const targets = appareils.map(({ fiche: a }, rang) => {
    const reasons = [
      ...(["pret", "installe"].includes(a.display_state) ? [] : ["Une opération est déjà prévue ou en cours."]),
      ...(a.hostname ? [] : ["Cet appareil n’a pas encore de nom. Installez-le seul."]),
      ...((a.inventory?.disks.length ?? 0) === 1 ? [] : ["Le modèle demande un seul disque. Installez-le seul."]),
    ];
    return {
      // La démonstration nomme ses appareils : leur rang tient lieu de nombre.
      id: rang,
      label: a.hostname ?? a.mac,
      state: reasons.length ? ("blocked" as const) : ("ready" as const),
      reasons,
      disks: (a.inventory?.disks ?? []).map((d) => ({ path: d.path, serial: d.serial ?? "", size_mb: Math.round((d.size_bytes ?? 0) / 1e6) })),
      pre_wipe: [],
      ...(reasons.length ? {} : { fingerprint: a.id }),
    };
  });
  return { targets, ready_count: targets.filter((t) => t.state === "ready").length, total: targets.length };
}
