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
