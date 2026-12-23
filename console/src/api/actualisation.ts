/** La part de `document` qui dit si l’onglet est regardé. */
interface Onglet {
  readonly hidden: boolean;
  addEventListener(type: "visibilitychange", ecouteur: () => void): void;
  removeEventListener(type: "visibilitychange", ecouteur: () => void): void;
}

/**
 * Rappelle `charger` à intervalle tant que l’onglet est affiché. Caché, plus aucun minuteur ne tourne ; au
 * retour, la lecture est refaite tout de suite. La première lecture revient à l’appelant.
 */
export function repeter(charger: () => void, intervalle: number, onglet: Onglet) {
  let minuteur: ReturnType<typeof setInterval> | undefined;
  const suivre = () => {
    clearInterval(minuteur);
    minuteur = onglet.hidden ? undefined : setInterval(charger, intervalle);
  };
  const surChangement = () => {
    if (!onglet.hidden) charger();
    suivre();
  };
  onglet.addEventListener("visibilitychange", surChangement);
  suivre();
  return () => {
    onglet.removeEventListener("visibilitychange", surChangement);
    clearInterval(minuteur);
  };
}
