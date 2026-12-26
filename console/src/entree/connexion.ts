/** Pourquoi la page de connexion s’ouvre, d’après son adresse. */
export type Motif = "inactivite" | "duree" | "inachevee";

export function motifDe(parametres: URLSearchParams): Motif | undefined {
  const raison = parametres.get("reason");
  if (raison === "idle") return "inactivite";
  if (raison === "expired") return "duree";
  return parametres.get("next")?.startsWith("/init/") ? "inachevee" : undefined;
}

/** L’annuaire ramène à la page demandée : il faut la lui confier avec la demande. */
export const versAnnuaire = (adresse: string, next: string | null) => (next ? `${adresse}?${new URLSearchParams({ next })}` : adresse);
