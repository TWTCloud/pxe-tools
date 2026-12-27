/** Le code porté par le lien d’installation (`#code=…`) : un fragment n’est jamais envoyé au serveur. */

/** Les longueurs que le serveur accepte, codes des anciennes versions compris. */
const FORMES = /^(?:[0-9]{4}-[0-9]{4}|[0-9]{8}|[0-9]{4}(?:-[0-9]{4}){3}|[0-9]{16}|[a-f0-9]{4}(?:-[a-f0-9]{4}){2}|[a-f0-9]{12}|[a-f0-9]{48})$/i;

export const porteUnCode = (fragment: string) => new URLSearchParams(fragment.slice(1)).has("code");

export function codeDuLien(fragment: string): string | undefined {
  const codes = new URLSearchParams(fragment.slice(1)).getAll("code");
  const [code] = codes;
  return codes.length === 1 && code !== undefined && FORMES.test(code) ? mettreEnForme(code) : undefined;
}

/** Le tiret se pose seul ; les codes plus longs des anciennes versions passent tels quels. */
export const mettreEnForme = (saisie: string): string => (/^\d{5,8}$/.test(saisie) ? `${saisie.slice(0, 4)}-${saisie.slice(4)}` : saisie);
