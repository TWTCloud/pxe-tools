/**
 * D’où viennent les données : le serveur (`serveur.ts`) ou, avec `VITE_DEMO=1`, la maquette
 * (`demo/source.tsx`). L’alias `@donnees` choisit à la construction.
 */
import type { ComponentType } from "react";
import type { partageIso } from "./partage-iso.ts";
import type {
  AffectationWindows, AppareilCree, AppareilResume, AppareilsSupprimes, Commande, CorrectionEtat, DemandeAcceptee, Effacement, FicheAppareil, HistoriqueAppareil, ListeAppareils, Modeles, Moi,
  NouvelAppareil, Notification, OperationCreee, ReglagesAppareil, RequeteListe, SystemeResume, TestDisques, ModelesGroupes, OptionsInstallation,
  ResultatGroupe, SelectionGroupee, VerificationGroupee, DemandeInstallation, ConfirmationPartition, DemandePartition, ModelePropose, NouveauModele,
  VerificationPartition, Accueil, AnnulationSuivi, ClotureSuivi, DetailTache,
  ListeActivite, ListeTaches, RequeteActivite, RequeteTaches, SuiviAction, Catalogue, ImportMedia, Systemes, SystemeService, UsagesSysteme,
  ChoixModeles, FicheModele, ReglagesDebian, SaisieModele,
  CertificatConsole, EtatMisesAJour, PortConsole, ReglagesGeneraux, ReseauPxe, SaisieAcme, SaisieReseau, ServicesServeur, TachesLancees,
  SaisieGit, SaisieModule, SecretWebhook, TacheAnsible, VueAnsible,
  ChangementCompte, Comptes, Jetons, JournalAcces, MotDePasseChange, MoyensDeConnexion, SaisieCompte, SaisieGroupe, SaisieJeton, SecretJeton,
  Stockage, Dossiers, DossierDemande, OffresMedias,
  AccesApplication, ApplicationCatalogue, ApplicationsCible, ApplicationsInstallees, CibleApplication, CommandeApplication, DetailApplication, SaisieApplication, ServeurExistant,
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
  /** L’écran d’un appareil en découverte affiche un bandeau pendant une minute. */
  identifier(id: string): Promise<void>;
  retirerReservation(id: string): Promise<void>;
  affectationWindows(id: string): Promise<AffectationWindows>;
  retirerWindows(id: string): Promise<void>;
  testerDisques(id: string, test: TestDisques): Promise<OperationCreee>;
  annulerTest(id: string): Promise<void>;
  effacerDisques(id: string, effacement: Effacement): Promise<OperationCreee>;
  /** Les images, modèles et disques proposés à cet appareil. */
  catalogueApplications(): Promise<{ items: ApplicationCatalogue[]; unavailable?: string }>;
  applications(cible: CibleApplication, id: string): Promise<ApplicationsCible>;
  installerApplication(cible: CibleApplication, id: string, saisie: SaisieApplication): Promise<unknown>;
  applicationsInstallees(): Promise<ApplicationsInstallees>;
  application(id: string): Promise<DetailApplication>;
  commanderApplication(id: number, commande: CommandeApplication, corps?: { confirm?: string; version?: string }): Promise<unknown>;
  garderVersion(id: number, kept: boolean): Promise<unknown>;
  accesApplication(id: number): Promise<AccesApplication>;
  serveursExistants(): Promise<{ items: ServeurExistant[] }>;
  optionsInstallation(id: string): Promise<OptionsInstallation>;
  /** Programme seulement : rien ne redémarre sans `start_now`. */
  installer(id: string, demande: DemandeInstallation): Promise<void>;
  /** Vérifie un partitionnement manuel : rien n’est programmé. */
  verifierPartition(id: string, demande: DemandePartition): Promise<VerificationPartition>;
  partitionner(id: string, confirmation: ConfirmationPartition): Promise<void>;
  modelePropose(id: string): Promise<ModelePropose>;
  enregistrerModele(id: string, modele: NouveauModele): Promise<{ id: string }>;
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
  annulerTelechargement(id: string): Promise<void>;
  supprimerSysteme(id: string): Promise<void>;
  usagesMedia(cle: string): Promise<UsagesSysteme>;
  retirerMedia(cle: string): Promise<void>;
  systemeService(): Promise<SystemeService>;
  preparerService(): Promise<void>;
  retirerService(confirm: string): Promise<void>;
  catalogue(): Promise<Catalogue>;
  choisirImages(images: string[]): Promise<void>;
  actualiserCatalogue(): Promise<void>;
  automatiserCatalogue(reglage: Catalogue["auto"]): Promise<void>;
  importerMedia(media: ImportMedia): Promise<void>;
  offresMedias(): Promise<OffresMedias>;
  /** Le jeton part au serveur, qui le chiffre jusqu’au démarrage de la tâche. */
  telechargerRedHat(images: string[], token: string): Promise<void>;
  telechargerEvaluation(versions: string[], language: string): Promise<void>;
  /** Le stockage des ISO ; réservé aux administrateurs, comme le reste du sélecteur. */
  stockage(): Promise<Stockage>;
  choisirStockage(directory: string): Promise<void>;
  /** Chemin vide : les emplacements de stockage. */
  dossiers(chemin: string): Promise<Dossiers>;
  creerDossier(parent: string, nom: string): Promise<DossierDemande>;
  /** `part` va de 0 à 1 ; `signal` interrompt l’envoi. */
  envoyerMedia(fichier: File, champs: ChampsEnvoi, progression: (part: number) => void, signal: AbortSignal): Promise<void>;
  modeles(): Promise<Modeles>;
  choixModeles(): Promise<ChoixModeles>;
  ficheModele(id: string): Promise<FicheModele>;
  creerModele(saisie: SaisieModele): Promise<{ id: string }>;
  modifierModele(id: string, saisie: SaisieModele): Promise<void>;
  dupliquerModele(id: string, nom: string): Promise<void>;
  supprimerModele(id: string): Promise<void>;
  reglagesModele(id: string): Promise<ReglagesDebian>;
  /** N’enregistre que les champs donnés. */
  reglerModele(id: string, champs: Record<string, string>): Promise<void>;
  /** Le modèle complet, sans empreinte ni mot de passe. */
  exporterModele(id: string): Promise<Record<string, unknown>>;
  importerModele(preset: Record<string, unknown>, password: string): Promise<{ id: string; replaced: boolean }>;
  synchroniserModeles(): Promise<{ job_id: string }>;
  publierModele(id: string): Promise<{ job_id: string }>;
  /** `keep` garde la version de Git, `overwrite` celle d’ici. */
  resoudreModele(id: string, choix: "keep" | "overwrite", conflit: string): Promise<{ job_id: string }>;
  reglages(): Promise<ReglagesGeneraux>;
  partageIso: typeof partageIso;
  services(): Promise<ServicesServeur>;
  reglerDecouverte(reglage: { boot_protocol?: "http" | "tftp"; wait_minutes?: number }): Promise<unknown>;
  reglerDns(adresses: string[]): Promise<unknown>;
  reglerIpxe(actif: boolean): Promise<TachesLancees>;
  reglerSession(minutes: number): Promise<unknown>;
  reseau(): Promise<ReseauPxe>;
  reglerReseau(saisie: SaisieReseau): Promise<TachesLancees>;
  appliquerReseau(): Promise<TachesLancees>;
  reconstruireChargeur(): Promise<TachesLancees>;
  renouvelerCle(): Promise<TachesLancees>;
  certificat(): Promise<CertificatConsole>;
  importerCertificat(certificate: string, private_key: string): Promise<unknown>;
  retirerCertificat(): Promise<unknown>;
  reglerAcme(saisie: SaisieAcme): Promise<unknown>;
  portConsole(): Promise<PortConsole>;
  essayerPort(port: number): Promise<PortConsole>;
  annulerEssai(): Promise<PortConsole>;
  /** Rejette avec une erreur 404 quand les mises à jour ne passent pas par les paquets (conteneur). */
  /** Le serveur ne cherche que si le réglage le demande et que la dernière recherche est ancienne. */
  verifierMisesAJour(): Promise<void>;
  misesAJour(): Promise<EtatMisesAJour>;
  rechercherMisesAJour(): Promise<unknown>;
  installerMisesAJour(plan: string): Promise<unknown>;
  redemarrerServeur(): Promise<unknown>;
  choisirCanal(canal: "stable" | "test"): Promise<unknown>;
  rechercheAutomatique(active: boolean): Promise<unknown>;
  effacerInventaire(confirmation: string): Promise<TachesLancees>;
  /** La session est fermée par le serveur : l’écran passe ensuite à l’assistant d’installation. */
  reinitialiser(confirmation: string): Promise<unknown>;
  ansible(): Promise<VueAnsible>;
  reglerGit(saisie: SaisieGit): Promise<unknown>;
  reglerModuleAnsible(saisie: SaisieModule): Promise<unknown>;
  /** Le secret n’est rendu qu’ici. */
  nouveauSecretWebhook(): Promise<SecretWebhook>;
  approuverSources(playbook: string, digest: string): Promise<unknown>;
  approuverVariables(digest: string): Promise<unknown>;
  /** Sert une fois, à la prochaine exécution ; il ne se relit pas. */
  deverrouillerCoffre(password: string): Promise<unknown>;
  installerModuleAnsible(): Promise<unknown>;
  commandeAnsible(id: string, commande: "pull" | "redeploy" | "retry"): Promise<TacheAnsible>;
  redeploiementAutomatique(id: string, actif: boolean): Promise<unknown>;
  connexion(): Promise<MoyensDeConnexion>;
  changerMotDePasse(current: string, password: string, confirm: string): Promise<MotDePasseChange>;
  /** `tous` : les jetons de tous les comptes, pour un administrateur. */
  jetons(tous: boolean): Promise<Jetons>;
  /** Le secret n’est rendu qu’ici et au renouvellement. */
  creerJeton(saisie: SaisieJeton): Promise<SecretJeton>;
  renouvelerJeton(id: string, rights: string[]): Promise<SecretJeton>;
  revoquerJeton(id: string): Promise<unknown>;
  comptes(): Promise<Comptes>;
  creerCompte(saisie: SaisieCompte): Promise<unknown>;
  changerCompte(id: string, changement: ChangementCompte): Promise<unknown>;
  activerComptes(): Promise<unknown>;
  creerGroupe(provider: string, group: string, saisie: SaisieGroupe): Promise<unknown>;
  changerGroupe(id: string, saisie: SaisieGroupe): Promise<unknown>;
  retirerGroupe(id: string): Promise<unknown>;
  journalAcces(): Promise<JournalAcces>;
  deconnecter(): void;
  /** Ce qui doit tourner tant que la page est ouverte. */
  demarrer(): void;
  /** Commandes « Maquette » du pied de page, dans la démonstration seulement. */
  Commandes?: ComponentType;
}
