/** Les choix d’installation de la maquette, dits comme le moteur les sert. */
import type { DemandePartition, FicheAppareil, ModeleDepart, OptionsInstallation, VerificationGroupee, VerificationPartition } from "../api/types.ts";
import { DEPARTS, FORMATS, ecrireRecette, lireRecette, taille, type Volume } from "../modeles/recette.ts";

export const MODELES = [
  { id: "standard", name: "Serveur standard", series: "trixie", version: "", account: "admin", hostname_pattern: "", root_login: false, has_access: true },
  { id: "stockage", name: "Serveur de fichiers", series: "trixie", version: "", account: "admin", hostname_pattern: "", root_login: false, has_access: true },
];

/** Les modèles d’où partir pour partitionner : le second porte sa propre recette. */
const MODELES_DE_DEPART: ModeleDepart[] = [
  { ...MODELES[0]!, partition_plan: null, wipes: null },
  { ...MODELES[1]!, partition_plan: ecrireRecette(DEPARTS.lvm!.recette).partition_recipe, wipes: null },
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
      images: [{ id: "debian-13", version: "13.8", series: "trixie", applications_unavailable: null }],
      models: MODELES,
      starting_models: MODELES_DE_DEPART,
      // Un appareil déjà installé se réinstalle comme la dernière fois.
      saved: a.display_state === "installe"
        ? { model: "Serveur standard", series: "trixie", account: "admin", root_login: false, image: "debian-13", disk: disques(a)[0] ?? null }
        : null,
      domain: null,
      settings: REGLAGES_FINS,
      cards: (a.inventory?.interfaces ?? []).flatMap((n, rang) =>
        n.mac && n.type !== "wifi" ? [{ mac: n.mac, name: n.name ?? n.mac, speed_mbps: n.speed_mbps, boot: rang === 0 }] : []),
    },
    linux: uefi ? {
      images: [
        { id: "ubuntu-24.04", family: "ubuntu", version: "24.04", applications_unavailable: null, supports_ansible: true },
        { id: "proxmox-9", family: "proxmox", version: "9.0", single_disk_unavailable: "Proxmox VE demande un disque avec un numéro de série ou un WWID." },
        { id: "almalinux-10", family: "almalinux", version: "10", supports_ansible: true },
        { id: "rocky-10", family: "rocky", version: "10", supports_ansible: true },
        ...["43", "44", "45"].map((version) => ({ id: `fedora-${version}`, family: "fedora" as const, version, applications_unavailable: null, supports_ansible: true })),
        { id: "centos-10", family: "centos", version: "10", supports_ansible: true },
        { id: "oracle-10.3", family: "oracle", version: "10.3", supports_ansible: true },
        { id: "rhel-10.1", family: "rhel", version: "10.1", supports_ansible: true, single_disk_unavailable: "Red Hat Enterprise Linux 10 demande un disque avec un numéro de série ou un WWID." },
      ],
      models: [{ id: "alma", name: "Serveur AlmaLinux", family: "almalinux", version: "10", account: "admin",
        regional: { locale: "fr_FR.UTF-8", keymap: "fr(latin9)", zone: "Europe/Paris" }, admin_user_pubkeys: "ssh-ed25519 AAAA exemple" }],
      regional: {
        locales: [{ value: "fr_FR.UTF-8", label: "Français (France)" }, { value: "en_US.UTF-8", label: "Anglais (États-Unis)" }, { value: "de_DE.UTF-8", label: "Allemand (Allemagne)" }],
        keymaps: [{ value: "fr(latin9)", label: "Français (latin9)" }, { value: "us", label: "Américain" }, { value: "de", label: "Allemand" }],
      },
      ansible_ready: true,
    } : null,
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
    ansible: { mode: "profile", playbooks: ["serveur"] },
  };
}

/** La vérification d’un partitionnement manuel, composée à partir de la saisie. */
export function partitionDemo(a: FicheAppareil, demande: DemandePartition): VerificationPartition {
  const recette = lireRecette(demande.partition_recipe, "", "") ?? { disques: [], groupes: [], grappes: [] };
  const releves = a.inventory?.disks ?? [];
  const ligne = (ou: string, v: Volume) => [ou, FORMATS[v.format].nom, v.montage, taille(v)].filter(Boolean).join(" · ");
  const erase = Object.entries(demande).flatMap(([champ, valeur]) => {
    if (!champ.startsWith("wipe_disk_")) return [];
    const [mode, path, serial] = String(valeur).split(":");
    return [{ path: path!, serial: serial!, mode: mode as "partial" | "full" }];
  });
  const touches = [...recette.disques.map((d) => d.chemin), ...erase.map((e) => e.path)];
  const image = optionsDemo(a).linux?.images.find((i) => i.id === demande.image);
  return {
    fingerprint: `${a.id}-${demande.partition_recipe.length}`,
    version: image?.version ?? "13.8",
    series: image?.family ?? "trixie",
    architecture: "amd64",
    hostname: demande.hostname,
    account: demande.login || demande.admin_user_login || MODELES.find((m) => m.id === demande.preset)?.account || "admin",
    partitions: [
      ...recette.disques.flatMap((d) => d.partitions.map((p) => ligne(d.chemin, p))),
      ...recette.grappes.map((g) => `${g.nom} · RAID ${g.niveau} · ${g.membres.join(", ")}`),
      ...recette.groupes.flatMap((g) => g.volumes.map((v) => ligne(`${g.nom}/${v.id}`, v))),
    ],
    targets: recette.disques.map((d) => {
      const releve = releves.find((x) => x.path === d.chemin);
      return { path: d.chemin, serial: releve?.identity.value ?? "", size_mb: Math.round((releve?.size_bytes ?? 0) / 1e6) };
    }),
    preserved: releves.map((d) => d.path).filter((p) => !touches.includes(p)),
    bootloader: recette.disques[0]?.chemin ?? null,
    erase,
    network: demande.network_scope ? ["Réglé carte par carte"] : ["Automatique (DHCP)"],
    network_notes: demande.network_scope ? ["Les cartes qui n’y figurent pas ne sont pas configurées."] : [],
    password_required: Boolean(image && !demande.preset),
    root_password_required: demande.root_login_mode === "enabled",
    playbook: null,
    ansible_source: null,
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
      network_lines: [],
      ...(reasons.length ? {} : { fingerprint: a.id }),
    };
  });
  return { targets, ready_count: targets.filter((t) => t.state === "ready").length, total: targets.length };
}
