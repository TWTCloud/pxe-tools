/** Ce que dit la vérification avant d’appliquer. */
import type { Configuration } from "./serveur.ts";

export const parLeReseau = ({ network }: Configuration): boolean => network !== null && network.role !== "console";

/** Le bouton replié dit ce qui a été changé, pour qu’on n’ait pas à l’ouvrir. */
export function optionsChoisies({ options }: Configuration): string {
  return [options.directory && "dossier des ISO", options.ansible && "Ansible", options.git && "modèles depuis Git"].filter(Boolean).join(", ");
}
