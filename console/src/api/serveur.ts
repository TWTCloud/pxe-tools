import { client } from "./client.ts";
import { surveillerSession } from "./session.ts";
import { invalider } from "./signal.ts";
import { APPAREILS_AU_PLUS, type Source } from "./source.ts";
import type {
  AppareilCree, AppareilsSupprimes, DemandeAcceptee, FicheAppareil, HistoriqueAppareil, ListeAppareils, Moi, Notification, OperationCreee, RequeteListe,
  ModelesGroupes, OptionsInstallation, ResultatGroupe, VerificationGroupee,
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

function lireListe(requete: RequeteListe): Promise<ListeAppareils> {
  const parametres = new URLSearchParams(Object.entries(requete).map(([cle, valeur]): [string, string] => [cle, String(valeur)]));
  return client.lire<ListeAppareils>(`/admin/api/devices?${parametres}`);
}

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
  // Le serveur répond par un fichier joint : la page reste en place.
  telechargerReleve: (id) => window.location.assign(`${adresseAppareil(id)}/inventory.json`),
  systemes: async () => null,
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
