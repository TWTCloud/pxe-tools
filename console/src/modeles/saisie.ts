/** Ce que chaque famille de modèle demande, et ce qui part au serveur. */
import { familleImage } from "../api/systemes-prets.ts";
import type { FicheModele, SaisieModele } from "../api/types.ts";
import { estProxmox, famille, utiliseKickstart } from "../systemes.ts";
import type { Famille } from "../api/types.ts";

export const familleModele = (id: string): Famille => (id === "windows" ? "windows" : familleImage(id));
export const nomFamille = (id: string): string => famille(familleModele(id)).nom;

/** Les familles qu’un modèle peut porter, dans l’ordre du menu. */
export const FAMILLES_MODELE = ["debian", "ubuntu", "windows", "proxmox", "proxmox-backup", "fedora", "almalinux", "rocky", "centos", "rhel", "oracle", "opensuse", "sles"] as const;

export interface Saisie {
  nom: string;
  description: string;
  famille: string;
  /** Série Debian à la création, version, ou identifiant d’édition Windows. */
  version: string;
  compte: string;
  courriel: string;
  mdp: string;
  mdp2: string;
  playbook: string;
  variables: string;
  cles: string;
}

export const SAISIE_VIDE: Saisie = { nom: "", description: "", famille: "debian", version: "", compte: "", courriel: "", mdp: "", mdp2: "", playbook: "", variables: "", cles: "" };

export const saisieDe = (f: FicheModele): Saisie => ({
  ...SAISIE_VIDE,
  nom: f.name,
  description: f.description,
  famille: f.family,
  version: f.version,
  compte: f.login,
  courriel: f.email,
  playbook: f.ansible?.role ?? "",
  variables: f.ansible?.vars ?? "",
  cles: f.admin_user_pubkeys ?? "",
});

export const debian = (f: Pick<FicheModele, "method">): boolean => f.method !== "winpe" && f.method !== "automatic";

export function creation(s: Saisie): SaisieModele {
  const base = { family: s.famille, name: s.nom.trim() };
  if (s.famille === "debian") return { ...base, codename: s.version, login: s.compte.trim(), password: s.mdp };
  if (s.famille === "windows") return { ...base, version: s.version };
  if (estProxmox(s.famille)) return { ...base, version: s.version.trim(), email: s.courriel.trim(), password: s.mdp };
  return { ...base, version: s.version.trim(), login: s.compte.trim(), password: s.mdp };
}

/** Un mot de passe laissé vide ne part pas : le serveur garde celui qu’il a. */
export function modification(s: Saisie, f: FicheModele, editionServeur: boolean): SaisieModele {
  const motDePasse = s.mdp ? { password: s.mdp } : {};
  const ansible = f.ansible ? { ansible_role: s.playbook.trim(), ansible_extra_vars: s.variables.trim() } : {};
  const name = s.nom.trim();
  if (debian(f)) return { name, description: s.description.trim(), login: s.compte.trim(), ...motDePasse, ...ansible };
  if (f.family === "windows") {
    const playbook = f.ansible && (editionServeur || f.ansible.role || f.ansible.vars);
    return { name, version: s.version, ...(playbook ? (editionServeur ? ansible : { ansible_role: "", ansible_extra_vars: "" }) : {}) };
  }
  if (estProxmox(f.family)) return { name, version: s.version.trim(), email: s.courriel.trim(), ...motDePasse };
  return { name, version: s.version.trim(), login: s.compte.trim(), ...motDePasse,
    ...(utiliseKickstart(f.family) ? { admin_user_pubkeys: s.cles, ...ansible } : {}) };
}

/** Ce que l’écran refuse avant l’envoi ; le reste vient du serveur, avec son champ. */
export function confirmation(s: Saisie, exige: boolean): string | undefined {
  if (exige && !s.mdp) return "Indiquez un mot de passe de 12 à 128 caractères.";
  return s.mdp !== s.mdp2 ? "Les deux mots de passe sont différents." : undefined;
}
