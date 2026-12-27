import { expect, test } from "vitest";
import { DEPARTS, ecrireRecette, ecrireReseau, lirePlan, lireRecette, lireReseau, refusRecette } from "./recette.ts";

test("une_recette_relue_reste_la_meme", () => {
  for (const { recette } of Object.values(DEPARTS)) {
    const texte = ecrireRecette(recette);
    expect(lireRecette(texte.partition_recipe, texte.disk_constraints, texte.wipe_plan)).toEqual(recette);
    expect(refusRecette(recette)).toEqual([]);
  }
});

test("une_carte_designee_par_son_rang_le_reste", () => {
  const plan = { primary: 0, interfaces: [{ index: 0, match_by: "index", mode: "dhcp" }] };
  const { cartes, principale } = lireReseau(JSON.stringify(plan));
  expect(lirePlan(ecrireReseau(cartes, principale))).toEqual(plan);
});

test("un_texte_qui_n_est_pas_un_objet_est_refuse", () => {
  expect(() => lirePlan("[1]")).toThrow();
  expect(lirePlan("  ")).toBeNull();
});
