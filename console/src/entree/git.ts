/** La lecture d’un dépôt par le serveur : ce qu’elle a trouvé, et ce qu’il reste à choisir. */
import { lireSonde, type Sonde } from "./serveur.ts";

export const enCours = (sonde: Sonde) => sonde.state === "pending" || sonde.state === "running";

const ESSAIS = 60;
/** Le service de traitement lit le dépôt ; une autre vérification peut avoir remplacé celle-ci. */
export async function suivre(depart: Sonde, pause = 1000): Promise<Sonde> {
  let sonde = depart;
  for (let essai = 0; enCours(sonde); essai++) {
    if (essai === ESSAIS) throw new Error("La lecture du dépôt prend trop de temps. Réessayez dans un instant.");
    await new Promise((suite) => setTimeout(suite, pause));
    const lue = await lireSonde();
    if (lue?.id !== depart.id) throw new Error("Cette vérification a été remplacée. Vérifiez à nouveau le dépôt.");
    sonde = lue;
  }
  return sonde;
}

export type Resultat = "trouve" | "plusieurs" | "aucun" | "branche" | "vide" | "invalide" | "inaccessible" | "sans-git" | "sans-cle" | "echec";

export function resultat(sonde: Sonde): Resultat {
  switch (sonde.state) {
    case "failed": return "inaccessible";
    case "git_unavailable": return "sans-git";
    case "ssh_unavailable": return "sans-cle";
    case "ready": break;
    default: return "echec";
  }
  if (sonde.branches.length === 0) return "vide";
  if (!sonde.inspected_branch) return "branche";
  switch (sonde.profile_state) {
    case "found": return sonde.profiles.length > 1 ? "plusieurs" : "trouve";
    case "missing": return "aucun";
    case "invalid": return "invalide";
    default: return "echec";
  }
}

/** Le serveur refait ce contrôle : ici, il évite un aller-retour. */
export const adresseValide = (depot: string) => /^(https:\/\/|ssh:\/\/|git@)[^\s?#]+$/.test(depot) && !/^https:\/\/[^/]*@/.test(depot);

/** L’adresse SSH du même dépôt, chez un hébergeur qui suit l’usage de GitHub. */
export function versSsh(depot: string): string | undefined {
  const trouve = /^https:\/\/([^/:@]+)\/(.+?)(?:\.git)?\/?$/.exec(depot);
  return trouve ? `git@${trouve[1]}:${trouve[2]}.git` : undefined;
}
