import { client } from "./client.ts";
import { partageIso } from "./partage-iso.ts";
import { surveillerSession } from "./session.ts";
import { resumerSystemes } from "./systemes-prets.ts";
import { envoyerFichier } from "./televersement.ts";
import { invalider } from "./signal.ts";
import { APPAREILS_AU_PLUS, type Source } from "./source.ts";
import type {
  AffectationWindows, AppareilCree, AppareilsSupprimes, DemandeAcceptee, FicheAppareil, HistoriqueAppareil, ListeAppareils, Modeles, Moi, Notification, OperationCreee, RequeteListe,
  ModelesGroupes, OptionsInstallation, ResultatGroupe, VerificationGroupee, Accueil, AnnulationSuivi, ClotureSuivi, DetailTache, ListeActivite,
  ListeTaches, SuiviAction, Catalogue, Systemes, UsagesSysteme,
  ChoixModeles, FicheModele, ReglagesDebian,
  CertificatConsole, EtatMisesAJour, PortConsole, ReglagesGeneraux, ReseauPxe, ServicesServeur, TachesLancees,
  SecretWebhook, TacheAnsible, VueAnsible,
  Comptes, Jetons, JournalAcces, MotDePasseChange, MoyensDeConnexion, SecretJeton,
  ModelePropose, VerificationPartition, Stockage, Dossiers, DossierDemande, OffresMedias,
  SystemeService,
} from "./types.ts";

const CLE_LUES = "pxe-console-notifications-lues";

function lues(): string[] {
  try {
    const gardees: unknown = JSON.parse(localStorage.getItem(CLE_LUES) ?? "[]");
    return Array.isArray(gardees) ? (gardees as string[]) : [];
  } catch {
    return [];
  }
}

const adresseAppareil = (id: string) => `/admin/api/devices/${encodeURIComponent(id)}`;

const parametres = (requete: object) =>
  new URLSearchParams(Object.entries(requete).map(([cle, valeur]): [string, string] => [cle, String(valeur)]));

const lireListe = (requete: RequeteListe): Promise<ListeAppareils> => client.lire<ListeAppareils>(`/admin/api/devices?${parametres(requete)}`);
const adresseAction = (id: string) => `/admin/api/actions/${encodeURIComponent(id)}`;
const adresseSysteme = (id: string) => `/admin/api/systems/${encodeURIComponent(id)}`;
const adresseModele = (id: string) => `/admin/api/presets/${encodeURIComponent(id)}`;
const lireBibliotheque = () => client.lire<Systemes>("/admin/api/systems");

export const source: Source = {
  moi: () => client.lire<Moi>("/admin/api/me"),
  notifications: () => client.lire<Notification[]>("/admin/notifications?app"),
  lues: {
    lire: lues,
    marquer(cles) {
      try {
        localStorage.setItem(CLE_LUES, JSON.stringify([...new Set([...lues(), ...cles])].slice(-100)));
      } catch {
        /* Stockage refusé : les notifications redeviendront non lues à la prochaine visite. */
      }
    },
  },
  appareils: async (q) => (await lireListe({ sort: "name", page: 1, per_page: APPAREILS_AU_PLUS, ...(q ? { q } : {}) })).devices,
  liste: lireListe,
  fiche: (id) => client.lire<FicheAppareil>(adresseAppareil(id)),
  historique: (id) => client.lire<HistoriqueAppareil>(`${adresseAppareil(id)}/history`),
  ajouterAppareil: (nouveau) => client.ecrire<AppareilCree>("POST", "/admin/api/devices", nouveau),
  changerReglages: (id, reglages) => client.ecrire<void>("PATCH", adresseAppareil(id), reglages),
  corrigerEtat: (id, correction) => client.ecrire<void>("POST", `${adresseAppareil(id)}/status`, correction),
  supprimerAppareils: (ids) => client.ecrire<AppareilsSupprimes>("POST", "/admin/api/devices/delete", { ids, confirm: "SUPPRIMER" }),
  commander: (id, commande) => client.ecrire<DemandeAcceptee>("POST", `${adresseAppareil(id)}/actions/${commande}`),
  annulerDemande: (id) => client.ecrire<void>("DELETE", `${adresseAppareil(id)}/pending-command`),
  identifier: (id) => client.ecrire<void>("POST", `${adresseAppareil(id)}/actions/identify`),
  retirerReservation: (id) => client.ecrire<void>("DELETE", `${adresseAppareil(id)}/reservation`),
  affectationWindows: (id) => client.lire<AffectationWindows>(`${adresseAppareil(id)}/windows-assignment`),
  retirerWindows: (id) => client.ecrire<void>("DELETE", `${adresseAppareil(id)}/windows-assignment`),
  testerDisques: (id, test) => client.ecrire<OperationCreee>("POST", `${adresseAppareil(id)}/disktests`, test),
  annulerTest: (id) => client.ecrire<void>("DELETE", `${adresseAppareil(id)}/disktests/current`),
  effacerDisques: (id, effacement) => client.ecrire<OperationCreee>("POST", `${adresseAppareil(id)}/wipes`, effacement),
  catalogueApplications: () => client.lire("/admin/api/applications"),
  applications: (cible, id) => client.lire(`/admin/api/${cible}/${encodeURIComponent(id)}/applications`),
  installerApplication: (cible, id, saisie) => client.ecrire("POST", `/admin/api/${cible}/${encodeURIComponent(id)}/applications`, saisie),
  applicationsInstallees: () => client.lire("/admin/api/application-installs"),
  application: (id) => client.lire(`/admin/api/application-installs/${encodeURIComponent(id)}`),
  commanderApplication: (id, commande, corps = {}) => client.ecrire("POST", `/admin/api/application-installs/${id}/${commande}`, corps),
  garderVersion: (id, kept) => client.ecrire("POST", `/admin/api/application-installs/${id}/keep`, { kept }),
  accesApplication: (id) => client.ecrire("POST", `/admin/api/application-installs/${id}/access`, {}),
  serveursExistants: () => client.lire("/admin/api/remote-hosts"),
  optionsInstallation: (id) => client.lire<OptionsInstallation>(`${adresseAppareil(id)}/install-options`),
  installer: (id, { systeme, corps }) => client.ecrire<void>("POST", `${adresseAppareil(id)}/install/${systeme}`, corps),
  verifierPartition: (id, demande) => client.ecrire<VerificationPartition>("POST", `${adresseAppareil(id)}/partition-review`, demande),
  partitionner: (id, confirmation) => client.ecrire<void>("POST", `${adresseAppareil(id)}/install/partition`, confirmation),
  modelePropose: (id) => client.lire<ModelePropose>(`${adresseAppareil(id)}/model`),
  enregistrerModele: (id, modele) => client.ecrire<{ id: string }>("POST", `${adresseAppareil(id)}/model`, modele),
  modelesGroupes: () => client.lire<ModelesGroupes>("/admin/api/bulk/models"),
  verifierGroupee: (selection) => client.ecrire<VerificationGroupee>("POST", "/admin/api/bulk/preflight", selection),
  installerGroupee: (selection) => client.ecrire<ResultatGroupe>("POST", "/admin/api/bulk/install", selection),
  accueil: () => client.lire<Accueil>("/admin/api/home"),
  activite: (requete) => client.lire<ListeActivite>(`/admin/api/activity?${parametres(requete)}`),
  suivi: (action) => client.lire<SuiviAction>(adresseAction(action)),
  annulerSuivi: (action) => client.ecrire<AnnulationSuivi>("POST", `${adresseAction(action)}/cancel`),
  cloturerSuivi: (action) => client.ecrire<ClotureSuivi>("POST", `${adresseAction(action)}/close`, { confirm: true }),
  telechargerJournal: (action, journal) => window.location.assign(`/actions/${encodeURIComponent(action)}/log/${journal}`),
  taches: (requete) => client.lire<ListeTaches>(`/admin/api/jobs?${parametres(requete)}`),
  tache: (id) => client.lire<DetailTache>(`/admin/api/jobs/${encodeURIComponent(id)}`),
  relancerTache: (id) => client.ecrire<void>("POST", `/admin/api/jobs/${encodeURIComponent(id)}/retry`),
  // Le serveur répond par un fichier joint : la page reste en place.
  telechargerReleve: (id) => window.location.assign(`${adresseAppareil(id)}/inventory.json`),
  systemes: async () => resumerSystemes(await lireBibliotheque()),
  bibliotheque: lireBibliotheque,
  usagesSysteme: (id) => client.lire<UsagesSysteme>(`${adresseSysteme(id)}/usages`),
  activerSysteme: (id, enabled) => client.ecrire<void>("PUT", adresseSysteme(id), { enabled }),
  telechargerSysteme: (id) => client.ecrire<void>("POST", `${adresseSysteme(id)}/download`),
  annulerTelechargement: (id) => client.ecrire<void>("POST", `${adresseSysteme(id)}/download/cancel`, { confirmed: true }),
  supprimerSysteme: (id) => client.ecrire<void>("DELETE", adresseSysteme(id)),
  usagesMedia: (cle) => client.lire<UsagesSysteme>(`/admin/api/media/${cle}/usages`),
  retirerMedia: (cle) => client.ecrire<void>("DELETE", `/admin/api/media/${cle}`),
  systemeService: () => client.lire<SystemeService>("/admin/api/systems/service"),
  preparerService: () => client.ecrire<void>("POST", "/admin/api/systems/service/prepare"),
  retirerService: (confirm) => client.ecrire<void>("DELETE", "/admin/api/systems/service", { confirm }),
  catalogue: () => client.lire<Catalogue>("/admin/api/catalog"),
  choisirImages: (images) => client.ecrire<void>("POST", "/admin/api/catalog/selection", { images }),
  actualiserCatalogue: () => client.ecrire<void>("POST", "/admin/api/catalog/refresh"),
  automatiserCatalogue: (reglage) => client.ecrire<void>("PUT", "/admin/api/catalog/auto", reglage),
  importerMedia: (media) => client.ecrire<void>("POST", "/admin/api/media", media),
  offresMedias: () => client.lire<OffresMedias>("/admin/api/media/offers"),
  telechargerRedHat: (images, token) => client.ecrire<void>("POST", "/admin/api/media/rhel", { images, token }),
  telechargerEvaluation: (versions, language) => client.ecrire<void>("POST", "/admin/api/media/windows-evaluation", { versions, language }),
  stockage: () => client.lire<Stockage>("/admin/api/storage"),
  choisirStockage: (directory) => client.ecrire<void>("PUT", "/admin/api/storage", { directory }),
  dossiers: (chemin) => client.lire<Dossiers>(`/admin/api/storage/folders?${parametres(chemin ? { path: chemin } : {})}`),
  creerDossier: (parent, name) => client.ecrire<DossierDemande>("POST", "/admin/api/storage/folders", { parent, name }),
  envoyerMedia: (fichier, champs, progression, signal) => envoyerFichier(new XMLHttpRequest(), fichier, champs, progression, signal),
  modeles: () => client.lire<Modeles>("/admin/api/presets"),
  choixModeles: () => client.lire<ChoixModeles>("/admin/api/presets/options"),
  ficheModele: (id) => client.lire<FicheModele>(adresseModele(id)),
  creerModele: (saisie) => client.ecrire<{ id: string }>("POST", "/admin/api/presets", saisie),
  modifierModele: (id, saisie) => client.ecrire<void>("PUT", adresseModele(id), saisie),
  dupliquerModele: (id, name) => client.ecrire<void>("POST", `${adresseModele(id)}/duplicate`, { name }),
  supprimerModele: (id) => client.ecrire<void>("DELETE", adresseModele(id)),
  reglagesModele: (id) => client.lire<ReglagesDebian>(`${adresseModele(id)}/deployment`),
  reglerModele: (id, fields) => client.ecrire<void>("PUT", `${adresseModele(id)}/deployment`, { fields }),
  exporterModele: (id) => client.lire<Record<string, unknown>>(`${adresseModele(id)}/export`),
  importerModele: (preset, password) =>
    client.ecrire<{ id: string; replaced: boolean }>("POST", "/admin/api/presets/import", password ? { preset, password } : { preset }),
  synchroniserModeles: () => client.ecrire<{ job_id: string }>("POST", "/admin/api/presets/git/pull"),
  publierModele: (id) => client.ecrire<{ job_id: string }>("POST", `${adresseModele(id)}/git/publish`),
  resoudreModele: (id, choice, conflict) => client.ecrire<{ job_id: string }>("POST", `${adresseModele(id)}/git/resolve`, { choice, conflict }),
  reglages: () => client.lire<ReglagesGeneraux>("/admin/api/settings"),
  partageIso,
  services: () => client.lire<ServicesServeur>("/admin/api/settings/services"),
  reglerDecouverte: (reglage) => client.ecrire<void>("PATCH", "/admin/api/settings/discovery", reglage),
  reglerDns: (addresses) => client.ecrire<void>("PUT", "/admin/api/settings/dns", { addresses }),
  reglerIpxe: (enabled) => client.ecrire<TachesLancees>("PUT", "/admin/api/settings/ipxe", { enabled }),
  reglerSession: (idle_minutes) => client.ecrire<void>("PUT", "/admin/api/settings/session", { idle_minutes }),
  reseau: () => client.lire<ReseauPxe>("/admin/api/settings/network"),
  reglerReseau: (saisie) => client.ecrire<TachesLancees>("PUT", "/admin/api/settings/network", saisie),
  appliquerReseau: () => client.ecrire<TachesLancees>("POST", "/admin/api/settings/pxe/apply"),
  reconstruireChargeur: () => client.ecrire<TachesLancees>("POST", "/admin/api/settings/pxe/rebuild-grub"),
  renouvelerCle: () => client.ecrire<TachesLancees>("POST", "/admin/api/settings/secure-boot/renew", { confirm: true }),
  certificat: () => client.lire<CertificatConsole>("/admin/api/settings/certificate"),
  importerCertificat: (certificate, private_key) => client.ecrire<void>("PUT", "/admin/api/settings/certificate", { certificate, private_key }),
  retirerCertificat: () => client.ecrire<void>("DELETE", "/admin/api/settings/certificate"),
  reglerAcme: (saisie) => client.ecrire<void>("PUT", "/admin/api/settings/certificate/acme", saisie),
  portConsole: () => client.lire<PortConsole>("/admin/api/settings/console-port"),
  essayerPort: (port) => client.ecrire<PortConsole>("POST", "/admin/api/settings/console-port", { port }),
  annulerEssai: () => client.ecrire<PortConsole>("DELETE", "/admin/api/settings/console-port"),
  verifierMisesAJour: () => client.formulaire<void>("/settings/updates", { action: "auto" }),
  misesAJour: () => client.lire<EtatMisesAJour>("/settings/updates/status"),
  rechercherMisesAJour: () => client.formulaire<void>("/settings/updates", { action: "check" }),
  installerMisesAJour: (plan) => client.formulaire<void>("/settings/updates", { action: "install", plan }),
  redemarrerServeur: () => client.formulaire<void>("/settings/updates", { action: "reboot" }),
  choisirCanal: (channel) => client.formulaire<void>("/settings/updates", { action: "set-channel", channel }),
  rechercheAutomatique: (active) => client.formulaire<void>("/settings/updates", { action: active ? "auto-enable" : "auto-disable" }),
  effacerInventaire: (confirm) => client.ecrire<TachesLancees>("POST", "/admin/api/settings/reset-inventory", { confirm }),
  reinitialiser: (confirm) => client.formulaire<void>("/settings/factory-reset", { confirm }),
  ansible: () => client.lire<VueAnsible>("/admin/api/settings/ansible"),
  reglerGit: (saisie) => client.ecrire<void>("PUT", "/admin/api/settings/ansible/git", saisie),
  reglerModuleAnsible: (saisie) => client.ecrire<void>("PUT", "/admin/api/settings/ansible/module", saisie),
  nouveauSecretWebhook: () => client.ecrire<SecretWebhook>("POST", "/admin/api/settings/ansible/webhook-secret"),
  approuverSources: (playbook, digest) => client.ecrire<void>("POST", "/admin/api/settings/ansible/approve", { playbook, digest }),
  approuverVariables: (digest) => client.ecrire<void>("POST", "/admin/api/settings/ansible/approve-variables", { digest }),
  deverrouillerCoffre: (password) => client.ecrire<void>("POST", "/admin/api/settings/ansible/vault", { password }),
  installerModuleAnsible: () => client.formulaire<void>("/settings/updates", { action: "install-ansible" }),
  commandeAnsible: (id, commande) => client.ecrire<TacheAnsible>("POST", `${adresseAppareil(id)}/ansible/${commande}`),
  redeploiementAutomatique: (id, enabled) => client.ecrire<void>("PUT", `${adresseAppareil(id)}/ansible/auto-deploy`, { enabled }),
  connexion: () => client.lire<MoyensDeConnexion>("/admin/api/me/sign-in"),
  changerMotDePasse: (current, password, confirm) => client.remplacerSession<MotDePasseChange>("/admin/api/me/password", { current, password, confirm }),
  jetons: (tous) => client.lire<Jetons>(tous ? "/admin/api/tokens?all=true" : "/admin/api/tokens"),
  creerJeton: (saisie) => client.ecrire<SecretJeton>("POST", "/admin/api/tokens", saisie),
  renouvelerJeton: (id, rights) => client.ecrire<SecretJeton>("POST", `/admin/api/tokens/${encodeURIComponent(id)}/rotate`, { rights }),
  revoquerJeton: (id) => client.ecrire<void>("DELETE", `/admin/api/tokens/${encodeURIComponent(id)}`),
  comptes: () => client.lire<Comptes>("/admin/api/accounts"),
  creerCompte: (saisie) => client.ecrire<void>("POST", "/admin/api/accounts", saisie),
  changerCompte: (id, changement) => client.ecrire<void>("PATCH", `/admin/api/accounts/${encodeURIComponent(id)}`, changement),
  activerComptes: () => client.ecrire<void>("POST", "/admin/api/accounts/activate"),
  creerGroupe: (provider, group, saisie) => client.ecrire<void>("POST", "/admin/api/group-rights", { provider, group, ...saisie }),
  changerGroupe: (id, saisie) => client.ecrire<void>("PUT", `/admin/api/group-rights/${encodeURIComponent(id)}`, saisie),
  retirerGroupe: (id) => client.ecrire<void>("DELETE", `/admin/api/group-rights/${encodeURIComponent(id)}`),
  journalAcces: () => client.lire<JournalAcces>("/admin/api/access-events"),
  deconnecter() {
    // Un envoi de formulaire, comme l’ancienne console : le serveur efface le cookie et ouvre la connexion.
    const formulaire = document.createElement("form");
    formulaire.method = "post";
    formulaire.action = "/logout";
    document.body.append(formulaire);
    formulaire.submit();
  },
  demarrer() {
    client.surReprise(invalider);
    surveillerSession(client, document);
  },
};
