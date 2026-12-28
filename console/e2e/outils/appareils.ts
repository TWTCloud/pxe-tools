// SPDX-License-Identifier: AGPL-3.0-only
/** Des appareils jetables : un essai qui écrit crée le sien, pour ne rien changer à ce que lisent les autres. */
import { randomBytes } from "node:crypto";
import { expect, type Serveur } from "./essai.ts";

export interface Appareil {
  id: number;
  nom: string;
  mac: string;
}

/** Un appareil déclaré à l’avance, qui n’a jamais démarré. */
export async function declarer(serveur: Serveur): Promise<Appareil> {
  const suffixe = randomBytes(3).toString("hex");
  const mac = `02:00:01:${suffixe.match(/../g)!.join(":")}`;
  const nom = `essai-${suffixe}`;
  const reponse = await serveur.api.post("/admin/api/devices", { data: { mac, hostname: nom } });
  expect(reponse.ok(), await reponse.text()).toBe(true);
  const id = serveur.base((b) => (b.prepare("SELECT id FROM machines WHERE mac=?").get(mac) as { id: number }).id);
  return { id, nom, mac };
}

/** Le même, avec le relevé matériel qu’il aurait envoyé : prêt à installer. Un seul disque laisse le choix à TWT Deploy. */
export async function preparer(serveur: Serveur, { unSeulDisque = false } = {}): Promise<Appareil> {
  const appareil = await declarer(serveur);
  serveur.base((b) => {
    const { inventory_json } = b.prepare("SELECT inventory_json FROM machines WHERE id=4").get() as { inventory_json: string };
    const texte = inventory_json.replaceAll("02:00:00:00:00:04", appareil.mac).replace(/(AUDIT-[A-Z]+)-04/g, `$1-${appareil.nom.slice(6).toUpperCase()}`);
    const releve = JSON.parse(texte) as { disks: unknown[] };
    if (unSeulDisque) releve.disks.splice(1);
    b.prepare("UPDATE machines SET status='discovered', boot_arch='amd64', last_seen_at=datetime('now'), inventory_json=? WHERE id=?").run(JSON.stringify(releve), appareil.id);
  });
  return appareil;
}
