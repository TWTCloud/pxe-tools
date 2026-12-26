import { client } from "./client.ts";
import { surveillerSession } from "./session.ts";
import { resumerSystemes } from "./systemes-prets.ts";
import { envoyerFichier } from "./televersement.ts";
import { invalider } from "./signal.ts";
import { APPAREILS_AU_PLUS, type Source } from "./source.ts";
import type {
  AppareilCree, AppareilsSupprimes, DemandeAcceptee, FicheAppareil, HistoriqueAppareil, ListeAppareils, Modeles, Moi, Notification, OperationCreee, RequeteListe,
  ModelesGroupes, OptionsInstallation, ResultatGroupe, VerificationGroupee, Accueil, AnnulationSuivi, ClotureSuivi, DetailTache, ListeActivite,
  ListeTaches, SuiviAction, Catalogue, Systemes, UsagesSysteme,
  ChoixModeles, FicheModele, ReglagesDebian,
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
  testerDisques: (id, test) => client.ecrire<OperationCreee>("POST", `${adresseAppareil(id)}/disktests`, test),
  annulerTest: (id) => client.ecrire<void>("DELETE", `${adresseAppareil(id)}/disktests/current`),
  effacerDisques: (id, effacement) => client.ecrire<OperationCreee>("POST", `${adresseAppareil(id)}/wipes`, effacement),
  optionsInstallation: (id) => client.lire<OptionsInstallation>(`${adresseAppareil(id)}/install-options`),
  installer: (id, { systeme, corps }) => client.ecrire<void>("POST", `${adresseAppareil(id)}/install/${systeme}`, corps),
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
  supprimerSysteme: (id) => client.ecrire<void>("DELETE", adresseSysteme(id)),
  preparerService: () => client.ecrire<void>("POST", "/admin/api/systems/service/prepare"),
  catalogue: () => client.lire<Catalogue>("/admin/api/catalog"),
  choisirImages: (images) => client.ecrire<void>("POST", "/admin/api/catalog/selection", { images }),
  actualiserCatalogue: () => client.ecrire<void>("POST", "/admin/api/catalog/refresh"),
  automatiserCatalogue: (reglage) => client.ecrire<void>("PUT", "/admin/api/catalog/auto", reglage),
  importerMedia: (media) => client.ecrire<void>("POST", "/admin/api/media", media),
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
