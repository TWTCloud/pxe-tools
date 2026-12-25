/** L’envoi d’une écriture : une seule à la fois, et ce qu’on dit quand elle n’aboutit pas. */
import { ErreurCoupure, SessionTerminee } from "./api/client.ts";
import { invalider } from "./api/signal.ts";
import { annoncer } from "./messages.ts";

/** Un double clic, ou un clic pendant l’envoi, n’envoie rien de plus. */
export function creerGarde() {
  let enCours = false;
  return <T>(envoyer: () => Promise<T>): Promise<T> | null => {
    if (enCours) return null;
    enCours = true;
    return envoyer().finally(() => {
      enCours = false;
    });
  };
}

export const messageDEchec = (erreur: Error): string =>
  // Une écriture coupée a peut-être été appliquée : on ne propose pas de recommencer les yeux fermés.
  erreur instanceof ErreurCoupure ? "Le serveur ne répond pas. Vérifiez la fiche avant de recommencer." : erreur.message;

/** Pour les commandes sans fenêtre (interrupteur, choix, bouton) : un message, puis les données sont relues. */
export function executer(envoi: Promise<unknown>, succes: string, texte?: string): Promise<boolean> {
  return envoi.then(
    () => {
      annoncer(succes, texte);
      invalider();
      return true;
    },
    (erreur: Error) => {
      if (erreur instanceof SessionTerminee) return false;
      annoncer("La demande n’a pas abouti", messageDEchec(erreur), "error");
      invalider();
      return false;
    },
  );
}
