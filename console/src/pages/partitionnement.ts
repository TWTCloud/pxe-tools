/**
 * Les règles du partitionnement saisi à l’installation, à part de l’écran. Il ne concerne que cette installation :
 * aucun modèle n’est modifié. Le moteur reste juge ; il revérifie tout avant de programmer.
 */
import { ErreurApi } from "../api/client.ts";
import type { ConfirmationPartition, DemandePartition, ModeleDepart, VerificationPartition } from "../api/types.ts";
import { ecrireRecette, exemples as surDisques, lireRecette, partitionsDe, refusInstallation, refusRecette, type Recette } from "../modeles/recette.ts";
import { demandeAnsible, secretDuCompte, surcharges, type ModeleChoix, type Reglages, type Retour, type Systeme } from "./installation.ts";

/** « chemin:numéro de série » → mode d’effacement avant l’installation. */
export type Effacements = Record<string, "partial" | "full">;

export interface Partitionnement {
  /** Vide : de zéro, sans modèle. */
  modeleId: string;
  recette: Recette;
  effacements: Effacements;
  autreImage: boolean;
}

/** Les exemples sur les disques de l’appareil. L’effacement se choisit à part, disque par disque. */
export const exemples = (chemins: string[], bios: boolean): { nom: string; recette: Recette }[] =>
  surDisques(chemins, bios).map((e) => ({ ...e, recette: { ...e.recette, disques: e.recette.disques.map((d) => ({ ...d, effacement: "aucun" as const })) } }));

/** Le mode qu’un modèle prévoit pour ce disque : par chemin, nom court, puis « * ». */
function prevu(wipes: ModeleDepart["wipes"], chemin: string): Effacements[string] | undefined {
  const mode = wipes?.[chemin] ?? wipes?.[chemin.slice("/dev/".length)] ?? wipes?.["*"];
  return mode === "partial" || mode === "full" ? mode : undefined;
}

/** L’effacement que propose un modèle, rapporté aux disques présents. */
export function effacementsProposes(wipes: ModeleDepart["wipes"], effacables: string[]): Effacements {
  return Object.fromEntries(
    effacables.flatMap((valeur) => {
      const mode = prevu(wipes, valeur.slice(0, valeur.indexOf(":")));
      return mode ? [[valeur, mode] as const] : [];
    }),
  );
}

/**
 * Pose le disque de rang `rang` de la recette sur un autre disque de l’appareil. L’effacement suit le disque de la
 * recette, et un disque déjà pris échange sa place : deux disques de la recette ne sont jamais au même endroit.
 * `origine` : le chemin que le modèle prévoyait pour ce rang.
 */
export function choisirDisque(
  plan: Partitionnement, rang: number, chemin: string, effacables: string[], wipes: ModeleDepart["wipes"], origine: string | undefined,
): Partitionnement {
  const actuel = plan.recette.disques[rang]!.chemin;
  if (actuel === chemin) return plan;
  const autre = plan.recette.disques.findIndex((d) => d.chemin === chemin);
  const de = (c: string) => effacables.find((v) => v.startsWith(`${c}:`));
  const quitte = de(actuel);
  const rejoint = de(chemin);
  // Absent de l’appareil, le disque du modèle n’a pas encore pu recevoir l’effacement prévu.
  const mode = quitte ? plan.effacements[quitte] : prevu(wipes, origine ?? actuel);
  const deLAutre = rejoint ? plan.effacements[rejoint] : undefined;
  const effacements: Effacements = { ...plan.effacements };
  const poser = (valeur: string | undefined, m: Effacements[string] | undefined) => {
    if (!valeur) return;
    if (m) effacements[valeur] = m;
    else delete effacements[valeur];
  };
  if (autre >= 0) {
    poser(quitte, deLAutre);
    poser(rejoint, mode);
  } else {
    poser(quitte, undefined);
    // Sans effacement à apporter, celui choisi à la main pour ce disque reste.
    if (mode) poser(rejoint, mode);
  }
  const disques = plan.recette.disques.map((d, i) => (i === rang ? { ...d, chemin } : i === autre ? { ...d, chemin: actuel } : d));
  return { ...plan, recette: { ...plan.recette, disques }, effacements };
}

export interface DisquesDeLAppareil {
  /** Les disques découverts à l’identité vérifiable, donc partitionnables. */
  chemins: string[];
  /** Ceux qui ont un numéro de série, donc effaçables avant l’installation : « chemin:numéro ». */
  effacables: string[];
  bios: boolean;
}

export function partirDe(modele: ModeleDepart | undefined, disques: DisquesDeLAppareil): Partitionnement {
  const reprise = modele?.partition_plan ? lireRecette(modele.partition_plan, "", "") : null;
  const exemple = exemples(disques.chemins, disques.bios)[0]?.recette;
  return {
    modeleId: modele?.id ?? "",
    recette: reprise ?? exemple ?? { disques: [], groupes: [], grappes: [] },
    effacements: effacementsProposes(modele?.wipes ?? null, disques.effacables),
    autreImage: false,
  };
}

/** Un disque qui quitte la recette (déplacé, retiré, exemple repris) perd son effacement : il n’est plus choisi. */
export function changerRecette(plan: Partitionnement, recette: Recette): Partitionnement {
  const gardes = recette.disques.map((d) => d.chemin);
  const quittes = plan.recette.disques.map((d) => d.chemin).filter((chemin) => !gardes.includes(chemin));
  const effacements = Object.fromEntries(Object.entries(plan.effacements).filter(([valeur]) => !quittes.some((chemin) => valeur.startsWith(`${chemin}:`))));
  return { ...plan, recette, effacements };
}

/** Ce que le moteur refuserait à coup sûr, dit avant d’envoyer. */
export function refusPartitionnement(recette: Recette, chemins: string[], demarrage: string | null): string[] {
  // En RAID, /boot et / sont portés par les grappes : le moteur seul sait en juger, hors la présence des disques.
  if (recette.grappes.length > 0) return recette.disques.filter((d) => !chemins.includes(d.chemin)).map((d) => `${d.chemin || "Un disque sans chemin"} n’existe pas sur l’appareil.`);
  const refus = [...refusRecette(recette, chemins, "l’appareil"), ...refusInstallation(recette)];
  const efi = partitionsDe(recette).some((p) => p.format === "efi");
  if (demarrage === "UEFI" && !efi) refus.push("Cet appareil démarre en mode UEFI : ajoutez une partition de démarrage UEFI (EFI).");
  if (demarrage === "BIOS" && efi) refus.push("Cet appareil démarre en mode BIOS : remplacez la partition EFI par une partition de démarrage BIOS.");
  return refus;
}

type Debian = Extract<Systeme, { type: "debian" }>;

/** Ce que la vérification envoie. Les mots de passe n’en font pas partie : ils partent avec la confirmation. */
export function demandePartition(systeme: Debian, modele: ModeleChoix | undefined, r: Reglages, plan: Partitionnement): DemandePartition {
  const effacements = Object.fromEntries(Object.entries(plan.effacements).map(([valeur, mode], rang) => [`wipe_disk_${rang}`, `${mode}:${valeur}`] as const));
  return {
    hostname: r.nom,
    image: systeme.image.id,
    preset: modele?.id ?? "",
    partition_recipe: ecrireRecette(plan.recette).partition_recipe,
    ...(modele?.remplace ? { replace_image: true } : {}),
    ...surcharges(r),
    ...demandeAnsible(r),
    ...(r.parCarte ? { network_scope: "cards" as const, ...r.cartes } : {}),
    ...effacements,
  };
}

export function confirmationPartition(
  demande: DemandePartition, verification: VerificationPartition, r: Reglages, redemarrer: boolean,
): ConfirmationPartition {
  return {
    ...demande,
    review: verification.fingerprint,
    confirm: true,
    ...(verification.erase.length > 0 ? { erase: "EFFACER" as const } : {}),
    ...(redemarrer ? { start_now: true } : {}),
    ...(verification.root_password_required ? { root_password: r.root, root_password_confirm: r.root2 } : {}),
    ...secretDuCompte(r),
  };
}

/** Après un refus : le champ en cause, sinon le code, désigne l’étape à reprendre. */
export function retourPartition(erreur: Error, message = erreur.message): Retour {
  const { statut, champ } = erreur instanceof ErreurApi ? erreur : { statut: 0, champ: undefined };
  const disque = statut === 409 || ["partition_recipe", "image", "preset"].includes(champ ?? "");
  return { etape: disque ? "disque" : statut === 422 ? "reglages" : "verification", message };
}
