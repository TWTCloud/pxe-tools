/**
 * D’où viennent les données : le serveur (`serveur.ts`) ou, avec `VITE_DEMO=1`, la maquette
 * (`demo/source.tsx`). L’alias `@donnees` choisit à la construction.
 */
import type { ComponentType } from "react";
import type {
  AppareilCree, AppareilResume, AppareilsSupprimes, Commande, CorrectionEtat, DemandeAcceptee, Effacement, FicheAppareil, HistoriqueAppareil, ListeAppareils, Modeles, Moi,
  NouvelAppareil, Notification, OperationCreee, ReglagesAppareil, RequeteListe, SystemeResume, TestDisques, ModelesGroupes, OptionsInstallation,
  ResultatGroupe, SelectionGroupee, VerificationGroupee, DemandeInstallation, Accueil, AnnulationSuivi, ClotureSuivi, DetailTache,
  ListeActivite, ListeTaches, RequeteActivite, RequeteTaches, SuiviAction, Catalogue, ImportMedia, Systemes, UsagesSysteme,
} from "./types.ts";

/** Ce que le serveur rend au plus en une lecture de la liste. */
export const APPAREILS_AU_PLUS = 100;

import type { ChampsEnvoi } from "./televersement.ts";

export interface Source {
  moi(): Promise<Moi>;
  notifications(): Promise<Notification[]>;
  /** Clés des notifications déjà lues : le moteur ne les retient pas. */
  lues: { lire(): string[]; marquer(cles: string[]): void };
  /** Jusqu’à cent appareils, pour la recherche rapide et le fil d’Ariane. */
  appareils(q?: string): Promise<AppareilResume[]>;
  liste(requete: RequeteListe): Promise<ListeAppareils>;
  fiche(id: string): Promise<FicheAppareil>;
  historique(id: string): Promise<HistoriqueAppareil>;
  ajouterAppareil(nouveau: NouvelAppareil): Promise<AppareilCree>;
  changerReglages(id: string, reglages: ReglagesAppareil): Promise<void>;
  corrigerEtat(id: string, correction: CorrectionEtat): Promise<void>;
  supprimerAppareils(ids: string[]): Promise<AppareilsSupprimes>;
  commander(id: string, commande: Commande): Promise<DemandeAcceptee>;
  /** Annule la demande en attente (redémarrage, arrêt, récupération). */
  annulerDemande(id: string): Promise<void>;
  testerDisques(id: string, test: TestDisques): Promise<OperationCreee>;
  annulerTest(id: string): Promise<void>;
  effacerDisques(id: string, effacement: Effacement): Promise<OperationCreee>;
  /** Les images, modèles et disques proposés à cet appareil. */
  optionsInstallation(id: string): Promise<OptionsInstallation>;
  /** Programme seulement : rien ne redémarre sans `start_now`. */
  installer(id: string, demande: DemandeInstallation): Promise<void>;
  modelesGroupes(): Promise<ModelesGroupes>;
  verifierGroupee(selection: SelectionGroupee): Promise<VerificationGroupee>;
  installerGroupee(selection: SelectionGroupee): Promise<ResultatGroupe>;
  accueil(): Promise<Accueil>;
  activite(requete: RequeteActivite): Promise<ListeActivite>;
  /** Une opération sur un appareil : ses étapes, ses disques, ce qui reste permis. */
  suivi(action: string): Promise<SuiviAction>;
  annulerSuivi(action: string): Promise<AnnulationSuivi>;
  /** N’arrête rien sur l’appareil : le serveur cesse seulement d’attendre. */
  cloturerSuivi(action: string): Promise<ClotureSuivi>;
  telechargerJournal(action: string, journal: "install" | "ansible"): void;
  taches(requete: RequeteTaches): Promise<ListeTaches>;
  tache(id: string): Promise<DetailTache>;
  relancerTache(id: string): Promise<void>;
  /** Le relevé complet, en fichier ; réservé aux administrateurs. */
  telechargerReleve(id: string): void;
  /** Les systèmes prêts, pour la recherche rapide. */
  systemes(): Promise<SystemeResume[] | null>;
  bibliotheque(): Promise<Systemes>;
  usagesSysteme(id: string): Promise<UsagesSysteme>;
  activerSysteme(id: string, enabled: boolean): Promise<void>;
  telechargerSysteme(id: string): Promise<void>;
  supprimerSysteme(id: string): Promise<void>;
  preparerService(): Promise<void>;
  catalogue(): Promise<Catalogue>;
  choisirImages(images: string[]): Promise<void>;
  actualiserCatalogue(): Promise<void>;
  automatiserCatalogue(reglage: Catalogue["auto"]): Promise<void>;
  importerMedia(media: ImportMedia): Promise<void>;
  /** `part` va de 0 à 1 ; `signal` interrompt l’envoi. */
  envoyerMedia(fichier: File, champs: ChampsEnvoi, progression: (part: number) => void, signal: AbortSignal): Promise<void>;
  /** Les modèles d’installation ; les créer et les modifier reste à la console actuelle. */
  modeles(): Promise<Modeles>;
  dupliquerModele(id: string, nom: string): Promise<void>;
  supprimerModele(id: string): Promise<void>;
  deconnecter(): void;
  /** Ce qui doit tourner tant que la page est ouverte. */
  demarrer(): void;
  /** Commandes « Maquette » du pied de page, dans la démonstration seulement. */
  Commandes?: ComponentType;
}
