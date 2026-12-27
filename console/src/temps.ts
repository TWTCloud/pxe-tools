/** Les dates dites simplement, à l’heure du navigateur. */

const heure = (date: Date) => date.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });

const jour = (date: Date, annee: boolean) => date.toLocaleDateString("fr-FR", { day: "numeric", month: "long", ...(annee ? { year: "numeric" } : {}) });

/** « aujourd’hui » ou « hier », sinon rien. */
function proche(date: Date): "aujourd’hui" | "hier" | undefined {
  const reference = new Date();
  if (date.toDateString() === reference.toDateString()) return "aujourd’hui";
  reference.setDate(reference.getDate() - 1);
  return date.toDateString() === reference.toDateString() ? "hier" : undefined;
}

/** « 14:05 », pour une date du contrat. */
export const heureDe = (iso: string): string => heure(new Date(iso));

/** « il y a 4 min », « hier à 17:30 », puis la date. `at` : secondes depuis 1970. */
export function quand(at: number): string {
  const date = new Date(at * 1000);
  const minutes = Math.floor(Math.max(0, Date.now() / 1000 - at) / 60);
  if (minutes < 1) return "à l’instant";
  if (minutes < 60) return `il y a ${minutes} min`;
  const relatif = proche(date);
  if (relatif === "aujourd’hui") return `il y a ${Math.floor(minutes / 60)} h`;
  if (relatif === "hier") return `hier à ${heure(date)}`;
  return jour(date, date.getFullYear() !== new Date().getFullYear());
}

/** `quand`, pour une date du contrat (ISO 8601). */
export const depuis = (iso: string): string => quand(Date.parse(iso) / 1000);

/** « aujourd’hui à 08:14 », « 12 décembre 2026 à 10:42 ». */
export function quandExact(iso: string): string {
  const date = new Date(iso);
  return `${proche(date) ?? jour(date, true)} à ${heure(date)}`;
}

/** Pour une colonne de dates : « 18 novembre à 11:00 », l’année seulement si ce n’est pas celle en cours. */
export function dateListe(iso: string): string {
  const date = new Date(iso);
  return `${proche(date) ?? jour(date, date.getFullYear() !== new Date().getFullYear())} à ${heure(date)}`;
}

/** Comme `quandExact`, sans l’heure pour une date ancienne. */
export function dateAjout(iso: string): string {
  const date = new Date(iso);
  return proche(date) ? quandExact(iso) : jour(date, true);
}
