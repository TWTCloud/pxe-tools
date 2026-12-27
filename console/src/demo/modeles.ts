import { ErreurApi } from "../api/client.ts";
import type { ChoixModeles, FicheModele, Modele, Modeles, ReglagesDebian, SaisieModele } from "../api/types.ts";

const actions = (devices: number): Modele["actions"] => ({ duplicate: true, delete: devices > 0 ? { allowed: false, reason: "in_use" } : { allowed: true, reason: null } });

let modeles: Modele[] = [
  { id: "1", name: "Poste atelier", description: "Bureau, comptes et imprimantes.", family: "debian", version: "trixie", method: "debian_guided", devices: 0, git_conflict: false, actions: actions(0) },
  { id: "2", name: "Serveur sur mesure", description: "Disques en miroir et réseau fixe.", family: "debian", version: "bookworm", method: "debian_advanced", devices: 0, git_conflict: true, actions: actions(0) },
  { id: "3", name: "Poste Windows", description: "", family: "windows", version: "Windows 11 Pro", method: "winpe", devices: 0, git_conflict: false, actions: actions(0) },
  { id: "4", name: "Ancien serveur", description: "", family: "debian", version: "bullseye", method: "legacy", devices: 2, git_conflict: false, actions: actions(2) },
];
/** Les réglages Debian changés pendant la visite, par modèle. */
const reglages = new Map<string, Record<string, string>>();

const trouve = (id: string): Modele => {
  const modele = modeles.find((m) => m.id === id);
  if (!modele) throw new ErreurApi(404, "Ce modèle n’existe plus.", "not_found");
  return modele;
};
const nomLibre = (nom: string, sauf?: string) => {
  if (modeles.some((m) => m.name === nom && m.id !== sauf)) throw new ErreurApi(409, "Ce nom de modèle est déjà utilisé. Choisissez un autre nom.", "name_taken", "name");
};
const ajouter = (modele: Omit<Modele, "id" | "devices" | "git_conflict" | "actions">): string => {
  const id = String(Math.max(0, ...modeles.map((m) => Number(m.id))) + 1);
  modeles = [...modeles, { ...modele, id, devices: 0, git_conflict: false, actions: actions(0) }];
  return id;
};

export const modelesDemo = (vide: boolean): Modeles => ({ presets: vide ? [] : modeles, git: true });

export const choixModelesDemo = (): ChoixModeles => ({
  series: [{ value: "trixie", label: "Debian 13 · Trixie" }, { value: "bookworm", label: "Debian 12 · Bookworm" }, { value: "bullseye", label: "Debian 11 · Bullseye" }],
  editions: [{ value: "Windows 11 Pro", label: "Windows 11 Pro", server: false }, { value: "Windows Server 2025", label: "Windows Server 2025", server: true }],
  ansible: { mode: "local", playbooks: [] },
});

export function ficheModeleDemo(id: string): FicheModele {
  const m = trouve(id);
  const windows = m.family === "windows";
  return {
    id, name: m.name, description: m.description, method: m.method, family: m.family, editable: true, version: m.version,
    login: windows ? "" : "atelier", has_password: !windows, email: "",
    edition: windows ? { label: m.version, server: m.version.includes("Server"), available: true } : null,
    playbook: "", ansible: { role: "", vars: "" }, git: { configured: true, conflict: m.git_conflict ? "15" : null }, devices: m.devices, media: null,
  };
}

export function resoudreModeleDemo(id: string): { job_id: string } {
  trouve(id);
  modeles = modeles.map((m) => (m.id === id ? { ...m, git_conflict: false } : m));
  return { job_id: "1" };
}

export function creerModeleDemo({ family = "debian", name, codename, version }: SaisieModele): { id: string } {
  nomLibre(name.trim());
  return {
    id: ajouter({
      name: name.trim(), description: "", family, version: codename ?? version ?? "",
      method: family === "debian" ? "debian_guided" : family === "windows" ? "winpe" : "automatic",
    }),
  };
}

export function modifierModeleDemo(id: string, { name, description, version }: SaisieModele): void {
  trouve(id);
  nomLibre(name.trim(), id);
  modeles = modeles.map((m) => (m.id === id ? { ...m, name: name.trim(), description: description ?? m.description, version: version ?? m.version } : m));
}

export function dupliquerModeleDemo(id: string, nom: string): void {
  const source = trouve(id);
  nomLibre(nom);
  ajouter({ name: nom, description: source.description, family: source.family, version: source.version, method: source.method });
}

export function supprimerModeleDemo(id: string): void {
  modeles = modeles.filter((m) => m.id !== id);
}

const champ = (key: string, label: string, value = "", help = ""): ReglagesDebian["groups"][number]["fields"][number] => ({ key, label, type: "text", value, help, choices: [] });
const choix = (key: string, label: string, value: string, choices: [string, string][]): ReglagesDebian["groups"][number]["fields"][number] => ({
  key, label, type: "choice", value, help: "", choices: choices.map(([v, l]) => ({ value: v, label: l })),
});

export function reglagesModeleDemo(id: string): ReglagesDebian {
  const m = trouve(id);
  const valeurs = reglages.get(id) ?? {};
  const v = (cle: string, origine = "") => valeurs[cle] ?? origine;
  return {
    groups: [
      { id: "system", title: "Système et compte installé", fields: [
        choix("codename", "Série Debian", v("codename", m.version), [["", "Choisir selon le média"], ["trixie", "Debian 13 · Trixie"], ["bookworm", "Debian 12 · Bookworm"]]),
        champ("hostname_pattern", "Nom d’hôte proposé", v("hostname_pattern")),
        champ("domain", "Domaine DNS", v("domain")),
        champ("admin_user_fullname", "Nom complet du compte installé", v("admin_user_fullname")),
        champ("admin_user_groups", "Groupes du compte installé", v("admin_user_groups", "sudo")),
        choix("root_login_mode", "Connexion root", v("root_login_mode", "disabled"), [["disabled", "Désactivée"], ["enabled", "Autorisée avec le mot de passe de l’appareil"]]),
        { key: "admin_user_pubkeys", label: "Clés SSH publiques", type: "lines", value: v("admin_user_pubkeys"), help: "Une clé publique par ligne.", choices: [] },
      ] },
      { id: "network", title: "Réseau du système installé", fields: ["network_mode", "static_ip", "static_cidr", "static_gateway", "static_dns"].map((cle) => champ(cle, cle, v(cle, cle === "network_mode" ? "dhcp" : ""))) },
      { id: "localization", title: "Langue et clavier", fields: [champ("locale", "Locale", v("locale"), "Si vide : fr_FR.UTF-8."), champ("keymap", "Disposition du clavier", v("keymap"), "Si vide : fr(latin9).")] },
      { id: "packages", title: "Paquets", fields: [champ("pkgsel_include", "Paquets supplémentaires", v("pkgsel_include"), "Si vide : sudo openssh-server.")] },
      { id: "finish", title: "Fin de l’installation", fields: [choix("reboot", "Une fois l’installation terminée", v("reboot"), [["", "Par défaut (redémarrer automatiquement)"], ["none", "Arrêter après l’installation"]])] },
    ],
    partition_mode: v("partition_mode", "default"),
    partition_recipe: v("partition_recipe"),
    network_plan: v("network_plan"),
    disk_constraints: v("disk_constraints"),
    wipe_plan: v("wipe_plan"),
    reference: { selected: v("based_on_machine_id"), devices: [], disks: [], interfaces: [], boot_mode: null, boot_mac: null },
  };
}

export function reglerModeleDemo(id: string, champs: Record<string, string>): void {
  trouve(id);
  reglages.set(id, { ...reglages.get(id), ...champs });
}

export function exporterModeleDemo(id: string): Record<string, unknown> {
  const m = trouve(id);
  return { name: m.name, distro: m.family, description: m.description, codename: m.version, admin_user_login: "atelier", variant: "debian" };
}

export function importerModeleDemo(preset: Record<string, unknown>): { id: string; replaced: boolean } {
  const nom = typeof preset.name === "string" ? preset.name.trim() : "";
  if (!nom) throw new ErreurApi(422, "Le nom du modèle est requis.", "invalid_request", "name");
  const connu = modeles.find((m) => m.name === nom);
  if (connu) return { id: connu.id, replaced: true };
  const family = typeof preset.distro === "string" ? preset.distro : "debian";
  return { id: ajouter({ name: nom, description: "", family, version: "", method: family === "debian" ? "debian_guided" : "automatic" }), replaced: false };
}
