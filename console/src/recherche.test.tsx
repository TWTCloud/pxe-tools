import { expect, test } from "vitest";
import type { AppareilResume, Moi } from "./api/types.ts";
import { filtrer, groupesDe } from "./recherche.tsx";

const MOI: Moi = { id: 1, username: "exemple", admin: false, permissions: ["devices.read"], sections: ["devices"], version: null, source: "https://example.test/source", sign_in: { external: false } };
const appareil = (number: number, hostname: string, mac: string, ip: string, serial: string): AppareilResume =>
  ({ id: String(number), number, hostname, mac, ip, serial, vendor: "", model: "", display_state: "pret" });
/* Les trois premiers contiennent « 42 » ailleurs que dans leur numéro. */
const PARC = [
  appareil(7, "bureau", "02:00:00:00:00:07", "192.0.2.42", "A"),
  appareil(8, "cave", "02:00:00:00:00:42", "192.0.2.8", "B"),
  appareil(9, "atelier", "02:00:00:00:00:09", "192.0.2.9", "SN42X"),
  appareil(42, "zinc", "02:00:00:00:00:2a", "192.0.2.11", "D"),
];
const trouves = (texte: string) =>
  filtrer(groupesDe(MOI, PARC, null), texte).flatMap((g) => (g.id === "appareils" ? g.items.map((i) => i.titre) : []));

test("un_numero_seul_place_son_appareil_en_tete", () => {
  expect(trouves("42")).toEqual(["zinc", "bureau", "cave", "atelier"]);
  expect(trouves(" 8 ")[0]).toBe("cave");
});

test("avec_le_diese_seul_cet_appareil_sort", () => {
  expect(filtrer(groupesDe(MOI, PARC, null), "#42").flatMap((g) => g.items.map((i) => i.titre))).toEqual(["zinc"]);
  expect(trouves("#4")).toEqual([]);
});

test("le_nom_d_hote_est_cherche_et_le_numero_affiche", () => {
  expect(trouves("Zinc")).toEqual(["zinc"]);
  const [resultat] = filtrer(groupesDe(MOI, PARC, null), "zinc").flatMap((g) => g.items);
  expect(resultat?.precision).toMatch(/^#42 · /);
});
