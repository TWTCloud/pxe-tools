import { expect, test } from "vitest";
import { resumer, trier } from "./annonces.ts";
import type { Notification } from "./api/types.ts";

const MAINTENANT = 1_800_000_000;
const avis = (key: string, changement: Partial<Notification> = {}): Notification => ({ key, title: key, detail: "", href: "/", app: "/", tone: "info", at: MAINTENANT - 60, ...changement });

test("la_premiere_visite_n_annonce_rien_puis_chaque_evenement_une_fois", () => {
  const premiere = trier([avis("a")], null, MAINTENANT);
  expect(premiere).toEqual({ nouvelles: [], connues: ["a"] });

  const suivante = trier([avis("b"), avis("a")], premiere.connues, MAINTENANT);
  expect(suivante.nouvelles.map((n) => n.key)).toEqual(["b"]);
  expect(trier([avis("b"), avis("a")], suivante.connues, MAINTENANT).nouvelles).toEqual([]);
});

test("un_evenement_ancien_n_est_plus_une_nouvelle", () => {
  const tri = trier([avis("vieux", { at: MAINTENANT - 700 }), avis("sans-date", { at: null })], [], MAINTENANT);
  expect(tri.nouvelles.map((n) => n.key)).toEqual(["sans-date"]);
  expect(tri.connues).toContain("vieux");
});

test("au_dela_de_trois_un_seul_message_resume", () => {
  expect(resumer(["a", "b", "c"].map((k) => avis(k)))).toHaveLength(3);
  expect(resumer([avis("a"), avis("b"), avis("c"), avis("d", { tone: "error" })])).toEqual([{ title: "4 nouvelles notifications", detail: "Dont 1 en échec.", tone: "error" }]);
});
