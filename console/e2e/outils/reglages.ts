// SPDX-License-Identifier: LGPL-3.0-only
import type { Page } from "@playwright/test";
import { ouvrir } from "./controles.ts";
import { modifierReponse } from "./reponses.ts";

/** La section des mises à jour se lit avant que les droits soient connus : `reglages.e2e.ts` garde ce défaut visible. */
export const LECTURE_TROP_TOT = /status of 404.*\/settings\/updates\/status/;

/** Le dossier des essais n’a pas la même longueur d’une machine à l’autre : la page reçoit celui d’un serveur installé. */
export const dossierInstalle = (page: Page) =>
  modifierReponse<{ module: { workdir: string } }>(page, "/admin/api/settings/ansible", (r) => ({ ...r, module: { ...r.module, workdir: "/var/lib/pxe-tools-ansible/workspace" } }));

export async function ouvrirSection(page: Page, id: string) {
  await ouvrir(page, `/reglages/${id}`, "Réglages");
  return page.locator(`#s-${id}`);
}
