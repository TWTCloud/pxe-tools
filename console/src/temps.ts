/** « il y a 4 min », puis la date quand elle remonte à plus d’un jour. */
export function quand(at: number): string {
  const minutes = Math.floor(Math.max(0, Date.now() / 1000 - at) / 60);
  if (minutes < 1) return "à l’instant";
  if (minutes < 60) return `il y a ${minutes} min`;
  const heures = Math.floor(minutes / 60);
  if (heures < 24) return `il y a ${heures} h`;
  return new Date(at * 1000).toLocaleDateString("fr-FR", { day: "numeric", month: "long" });
}
