import { ErreurApi } from "../api/client.ts";
import type { Modele, Modeles } from "../api/types.ts";

const actions = (devices: number): Modele["actions"] => ({ duplicate: true, delete: devices > 0 ? { allowed: false, reason: "in_use" } : { allowed: true, reason: null } });

let modeles: Modele[] = [
  { id: "1", name: "Poste atelier", description: "Bureau, comptes et imprimantes.", family: "debian", version: "13", method: "debian_guided", devices: 0, git_conflict: false, actions: actions(0) },
  { id: "2", name: "Serveur sur mesure", description: "Disques en miroir et réseau fixe.", family: "debian", version: "12", method: "debian_advanced", devices: 0, git_conflict: false, actions: actions(0) },
  { id: "3", name: "Poste Windows", description: "", family: "windows", version: "Windows 11 Pro", method: "winpe", devices: 0, git_conflict: false, actions: actions(0) },
  { id: "4", name: "Ancien serveur", description: "", family: "debian", version: "11", method: "legacy", devices: 2, git_conflict: false, actions: actions(2) },
];

export const modelesDemo = (vide: boolean): Modeles => ({ presets: vide ? [] : modeles });

export function dupliquerModeleDemo(id: string, nom: string): void {
  const source = modeles.find((m) => m.id === id);
  if (!source) throw new ErreurApi(404, "Ce modèle n’existe plus.", "not_found");
  if (modeles.some((m) => m.name === nom)) throw new ErreurApi(409, "Ce nom de modèle est déjà utilisé. Choisissez un autre nom.", "name_taken", "name");
  modeles = [...modeles, { ...source, id: String(Math.max(...modeles.map((m) => Number(m.id))) + 1), name: nom, devices: 0, actions: actions(0) }];
}

export function supprimerModeleDemo(id: string): void {
  modeles = modeles.filter((m) => m.id !== id);
}
