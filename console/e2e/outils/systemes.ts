// SPDX-License-Identifier: LGPL-3.0-only
/** Des systèmes jetables, dans l’état où le service de traitement les aurait laissés. */
import { randomBytes } from "node:crypto";
import type { Serveur } from "./essai.ts";

interface Etat {
  status: "downloaded" | "downloading" | "failed";
  progress_percent?: number;
  /** Ancienneté du dernier signe de vie, en minutes. */
  muetDepuis?: number;
  error_msg?: string;
}

/** Une version de Fedora qui n’existe pas : aucun modèle ne s’en sert, aucun appareil ne l’attend. */
export function ajouterSysteme(serveur: Serveur, { status, progress_percent = 0, muetDepuis = 0, error_msg }: Etat) {
  const version = `9${Number.parseInt(randomBytes(3).toString("hex"), 16)}`;
  const { id } = serveur.base((b) =>
    b.prepare(
      `INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status,progress_percent,major,channel,error_msg,updated_at)
       VALUES('fedora',?,?,'amd64','direct',1,?,?,9,'stable',?,datetime('now',?)) RETURNING id`,
    ).get(version, version, status, progress_percent, error_msg ?? null, `-${muetDepuis} minutes`),
  ) as { id: number };
  const lire = () => serveur.base((b) => b.prepare("SELECT status, enabled FROM os_images WHERE id=?").get(id)) as { status: string; enabled: number };
  return { id, version, lire };
}
