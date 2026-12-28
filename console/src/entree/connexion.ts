/** Pourquoi la page de connexion s’ouvre, d’après son adresse. */
export type Motif = "inactivite" | "duree" | "inachevee";

export function motifDe(parametres: URLSearchParams): Motif | undefined {
  const raison = parametres.get("reason");
  if (raison === "idle") return "inactivite";
  if (raison === "expired") return "duree";
  return parametres.get("next")?.startsWith("/init/") ? "inachevee" : undefined;
}

export type Cause = "absent" | "unreachable" | "busy" | "expired" | "denied" | "groups" | "invalid" | "person" | "changed" | "disabled";
const CAUSES: readonly string[] = ["absent", "unreachable", "busy", "expired", "denied", "groups", "invalid", "person", "changed", "disabled"] satisfies Cause[];

export type Issue = { genre: "echec"; cause: Cause; annuaire: string | undefined } | { genre: "acces"; code: string } | { genre: "ouverte"; vers: string };

/**
 * Comment s’est terminé le passage par l’annuaire. N’importe qui peut écrire ces adresses : une valeur inattendue
 * rend la page de connexion ordinaire, et rien n’envoie vers un autre site.
 */
export function issueDe({ search, hash, origin }: Pick<Location, "search" | "hash" | "origin">): Issue | undefined {
  const parametres = new URLSearchParams(search);
  const cause = parametres.get("failed");
  if (cause !== null && CAUSES.includes(cause)) {
    const nom = parametres.get("provider");
    return { genre: "echec", cause: cause as Cause, annuaire: nom && /^[\w-]+$/.test(nom) ? `/login/oidc/${nom}` : undefined };
  }
  const code = new URLSearchParams(hash.slice(1)).get("code");
  if (parametres.get("access") === "unknown" && code && /^[0-9A-Z]{4}(?:-[0-9A-Z]{4}){2}$/.test(code)) return { genre: "acces", code };
  const vers = parametres.get("opened");
  if (vers?.startsWith("/") && URL.canParse(vers, origin) && new URL(vers, origin).origin === origin) return { genre: "ouverte", vers };
  return undefined;
}

/** L’annuaire ramène à la page demandée : il faut la lui confier avec la demande. */
export const versAnnuaire = (adresse: string, next: string | null) => (next ? `${adresse}?${new URLSearchParams({ next })}` : adresse);
