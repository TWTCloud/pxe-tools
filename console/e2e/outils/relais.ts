// SPDX-License-Identifier: LGPL-3.0-only
/**
 * Sert la console en HTTP sous un nom qui n’est pas local, donc hors contexte sécurisé.
 *
 * Le serveur renvoie toujours HTTP vers HTTPS : une console en HTTP n’existe que derrière un relais. Celui-ci est
 * le mandataire HTTP du navigateur, qui n’a ainsi aucun nom à résoudre. Il garde la session de son côté : son
 * cookie `__Host-` exige HTTPS, et le navigateur le refuserait ici.
 */
import { createServer, type OutgoingHttpHeaders } from "node:http";
import { request } from "node:https";
import type { AddressInfo } from "node:net";

export const NOM_NON_LOCAL = "console-pxe.test";

export async function ouvrirRelais(origine: string, cookie: string) {
  const serveur = createServer((demande, reponse) => {
    const cible = new URL(demande.url ?? "/", `http://${demande.headers.host}`);
    if (cible.host !== NOM_NON_LOCAL) {
      reponse.writeHead(403).end();
      return;
    }
    const entetes: OutgoingHttpHeaders = { ...demande.headers, host: new URL(origine).host, cookie };
    delete entetes["proxy-connection"];
    delete entetes.referer;
    if (entetes.origin) entetes.origin = origine;
    const suite = request(`${origine}${cible.pathname}${cible.search}`, { method: demande.method, headers: entetes, rejectUnauthorized: false }, (recue) => {
      const rendues = { ...recue.headers };
      delete rendues["set-cookie"];
      reponse.writeHead(recue.statusCode ?? 502, rendues);
      recue.pipe(reponse);
    });
    suite.on("error", () => reponse.destroy());
    demande.pipe(suite);
  });
  await new Promise<void>((pret) => serveur.listen(0, "127.0.0.1", pret));
  return {
    adresse: `http://127.0.0.1:${(serveur.address() as AddressInfo).port}`,
    fermer: () => {
      serveur.closeAllConnections();
      serveur.close();
    },
  };
}
