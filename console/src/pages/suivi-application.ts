/** Ce qu’une application installée montre : son état, l’étape en cours et son passé. Aucun accès réseau. */
import type { ApplicationServeur, EvenementApplication, OperationApplication, PointApplication } from "../api/types.ts";

export type EtatApplication = "arretee" | "interrompue" | "echec" | "cours" | "nouvelle" | "figee" | "ajour";
export const ORDRE: EtatApplication[] = ["arretee", "interrompue", "echec", "cours", "nouvelle", "figee", "ajour"];

type Suivie = Pick<ApplicationServeur, "status" | "steps" | "kept" | "available">;

/** La fin du retour à l’état précédent, quand une opération a échoué. */
export const retourDe = (steps: PointApplication[]): string | undefined => {
  const dernier = steps.at(-1);
  return dernier?.[0] === "retour" ? dernier[1] : undefined;
};

export function etatDe(app: Suivie): EtatApplication {
  if (app.status === "pending" || app.status === "running") return "cours";
  if (app.status === "interrupted") return "interrompue";
  if (app.status === "failed") return retourDe(app.steps) === "echec" ? "arretee" : "echec";
  if (app.kept) return "figee";
  return app.available ? "nouvelle" : "ajour";
}

interface Etape { nom: string; detail: string }

/** Les opérations longues se lisent en quatre étapes ; les autres n’en ont pas. */
export function etapesDe(operation: OperationApplication, version: string): Etape[] | undefined {
  const controle = { nom: "Contrôle", detail: "L’application doit répondre." };
  const rouverte = { nom: "Ouverture", detail: "L’adresse est rouverte." };
  const empreinte = `Version ${version}, empreinte vérifiée.`;
  if (operation === "install") return [{ nom: "Serveur", detail: "Docker et dossiers préparés." }, { nom: "Installation", detail: empreinte }, controle, { nom: "Ouverture", detail: "L’adresse est ouverte." }];
  if (operation === "update") return [{ nom: "Sauvegarde", detail: "Base et fichiers copiés au même instant." }, { nom: "Installation", detail: empreinte }, controle, rouverte];
  if (operation === "rollback") return [{ nom: "Sauvegarde", detail: "État actuel copié." }, { nom: "Ancienne version", detail: `Version ${version}, avec les données actuelles.` }, controle, rouverte];
  if (operation === "restore") return [{ nom: "Copie de l’état actuel", detail: "Gardée sur le serveur." }, { nom: "Restauration", detail: `Version ${version} et ses données.` }, controle, rouverte];
  return undefined;
}

/** Combien d’étapes sont finies, d’après ce que le serveur de l’application a annoncé. L’étape en échec arrête le compte. */
export function avancement(operation: OperationApplication, steps: PointApplication[]): number {
  let fait = 0;
  for (const [etape, etat] of steps) {
    if (etat === "echec" || etape === "retour") break;
    if (operation === "install" ? etape === "base" : etape === "application" && etat === "sauvegardee") fait = Math.max(fait, 1);
    if (etape === "application" && etat === "demarree") fait = Math.max(fait, 2);
    if (etape === "certificat" || etape === "controle") fait = Math.max(fait, 3);
    if (etape === "controle" && etat === "ok") fait = 4;
  }
  return fait;
}

/** « 13 h 20 », « 3 jours » : le temps de données qu’un retour ferait perdre. */
export function duree(depuis: string, maintenant = Date.now()): string {
  const minutes = Math.max(1, Math.floor((maintenant - Date.parse(depuis)) / 60_000));
  if (minutes < 60) return `${minutes} min`;
  if (minutes < 48 * 60) return `${Math.floor(minutes / 60)} h${minutes % 60 ? ` ${String(minutes % 60).padStart(2, "0")}` : ""}`;
  return `${Math.floor(minutes / 1440)} jours`;
}

/** Une ligne de l’historique. */
export function raconter(e: EvenementApplication): { titre: string; detail?: string } {
  const vers = e.to_version ?? "";
  const change = e.from_version !== null && e.from_version !== e.to_version;
  if (e.status === "success") {
    switch (e.operation) {
      case "install": return { titre: `Installation de la ${vers}` };
      case "update": return { titre: `Mise à jour vers la ${vers}` };
      case "rollback": return { titre: `Retour à la ${vers}`, detail: "Données conservées." };
      case "restore": return { titre: change ? `Retour à la ${vers}` : "Sauvegarde restaurée", detail: "Les données de la sauvegarde ont été remises." };
      case "recover": return { titre: "Application remise en service" };
      case "backup": return { titre: "Sauvegarde" };
      case "reset-access": return { titre: "Accès réinitialisé" };
      case "remove": return { titre: "Application retirée" };
      case "keep": return { titre: `Version ${vers} conservée` };
      case "release": return { titre: `Version ${vers} libérée` };
    }
  }
  const objet = { install: `L’installation de la ${vers}`, update: `La mise à jour vers la ${vers}`, rollback: `Le retour à la ${vers}`,
    restore: change ? `Le retour à la ${vers}` : "La restauration", recover: "La remise en service", backup: "La sauvegarde",
    "reset-access": "La réinitialisation de l’accès", remove: "Le retrait", keep: "Le réglage", release: "Le réglage" }[e.operation];
  if (e.status === "interrupted") return { titre: `${objet} : interruption`, detail: "TWT Deploy a redémarré pendant l’opération." };
  return { titre: `${objet} a échoué`,
    ...(e.recovery === "ok" ? { detail: "L’état précédent a été remis, sans perte." } : e.recovery === "echec" ? { detail: "L’état précédent n’a pas pu être remis." } : {}) };
}
