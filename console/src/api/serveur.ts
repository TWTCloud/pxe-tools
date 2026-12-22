import { client } from "./client.ts";
import { surveillerSession } from "./session.ts";
import { invalider } from "./signal.ts";
import type { Source } from "./source.ts";
import type { Moi, Notification } from "./types.ts";

const CLE_LUES = "pxe-console-notifications-lues";

function lues(): string[] {
  try {
    const gardees: unknown = JSON.parse(localStorage.getItem(CLE_LUES) ?? "[]");
    return Array.isArray(gardees) ? (gardees as string[]) : [];
  } catch {
    return [];
  }
}

export const source: Source = {
  moi: () => client.lire<Moi>("/admin/api/me"),
  notifications: () => client.lire<Notification[]>("/admin/notifications"),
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
  appareils: async () => null,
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
