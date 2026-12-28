/** Copie aussi en HTTP sur le réseau local, où `navigator.clipboard` n’existe pas. `retour` : l’élément qui reçoit ensuite le focus. */
export async function copier(texte: string, hote: HTMLElement, retour: HTMLElement): Promise<boolean> {
  if (navigator.clipboard) {
    try {
      await navigator.clipboard.writeText(texte);
      return true;
    } catch {
      // Permission refusée : reste l’ancienne voie.
    }
  }
  const tampon = document.createElement("textarea");
  tampon.value = texte;
  tampon.readOnly = true;
  tampon.className = "fixed top-0 left-0 size-px opacity-0";
  // Dans la fenêtre modale : son piège à focus reprendrait la main à une zone posée dans la page.
  hote.append(tampon);
  tampon.focus({ preventScroll: true });
  tampon.select();
  let copie = false;
  try {
    copie = document.execCommand("copy");
  } catch {
    // Copie refusée par le navigateur.
  }
  // Retirée avec le focus, la zone ferait reprendre la main à la fenêtre à l’image suivante, après notre propre retour.
  retour.focus({ preventScroll: true });
  tampon.remove();
  return copie;
}

/**
 * Ne laisse passer qu’un clic simple : un double-clic ou un glissé sélectionnent le texte sans copier.
 * À la souris, l’action attend de savoir qu’aucun second appui ne suit ; au clavier, elle part tout de suite.
 * Le délai reste sous la seconde au-delà de laquelle WebKit ne tient plus le geste pour valable.
 */
export function filtrerClics(delai = 400) {
  let depart = { x: 0, y: 0 };
  let attente: ReturnType<typeof setTimeout> | undefined;
  const annuler = () => clearTimeout(attente);
  return {
    annuler,
    appui(e: { clientX: number; clientY: number }) {
      annuler();
      depart = { x: e.clientX, y: e.clientY };
    },
    clic(e: { detail: number; clientX: number; clientY: number }, agir: () => void) {
      annuler();
      if (e.detail === 0) return agir();
      if (e.detail > 1 || Math.hypot(e.clientX - depart.x, e.clientY - depart.y) > 4) return;
      attente = setTimeout(agir, delai);
    },
  };
}
