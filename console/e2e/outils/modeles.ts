// SPDX-License-Identifier: LGPL-3.0-only
/** Des modèles jetables, copiés de ceux des données d’essai. */
import { randomBytes } from "node:crypto";
import { expect, type Serveur } from "./essai.ts";

export const nomDEssai = (debut: string) => `${debut} ${randomBytes(3).toString("hex")}`;

export const trouverModele = (serveur: Serveur, nom: string) =>
  serveur.base((b) => b.prepare("SELECT id, name, description, distro FROM presets WHERE name=?").get(nom)) as { id: number; name: string; description: string; distro: string } | undefined;

/** Une copie de « Debian 13 · Standard ». */
export async function dupliquerModele(serveur: Serveur) {
  const nom = nomDEssai("Modèle");
  const reponse = await serveur.api.post("/admin/api/presets/1/duplicate", { data: { name: nom } });
  expect(reponse.ok(), await reponse.text()).toBe(true);
  return { id: trouverModele(serveur, nom)!.id, nom };
}
