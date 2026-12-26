/** Les règles du serveur, dites avant l’envoi. Lui seul les fait respecter. */
export interface Saisie { identifiant: string; motDePasse: string; encore: string }
export type Erreurs = Partial<Record<keyof Saisie, string>>;

export function erreursDuCompte({ identifiant, motDePasse, encore }: Saisie): Erreurs {
  const nom = identifiant.trim();
  return {
    ...(nom === "" ? { identifiant: "Choisissez un identifiant." } : /[:\p{Cc}]/u.test(nom) ? { identifiant: "Sans deux-points." } : new TextEncoder().encode(nom).length > 256 ? { identifiant: "Cet identifiant est trop long." } : {}),
    // Comptés en caractères au minimum, en octets au maximum : `é` en vaut deux.
    ...([...motDePasse].length < 12 ? { motDePasse: "12 caractères au minimum." } : new TextEncoder().encode(motDePasse).length > 72 ? { motDePasse: "Trop long : 72 caractères au maximum, moins avec des accents." } : {}),
    ...(encore === motDePasse ? {} : { encore: "Les deux mots de passe sont différents." }),
  };
}
