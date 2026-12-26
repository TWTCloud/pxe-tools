import { expect, test } from "vitest";
import { motifDe, versAnnuaire } from "./connexion.ts";

test("l_adresse_dit_pourquoi_se_reconnecter", () => {
  const motif = (demande: string) => motifDe(new URLSearchParams(demande));
  expect(motif("next=%2Fapp%2F&reason=idle")).toBe("inactivite");
  expect(motif("reason=expired")).toBe("duree");
  expect(motif("next=%2Finit%2Fusage")).toBe("inachevee");
  expect(motif("next=%2Fapp%2F")).toBeUndefined();
});

test("la_page_demandee_suit_le_passage_par_l_annuaire", () => {
  expect(versAnnuaire("/login/oidc/exemple", null)).toBe("/login/oidc/exemple");
  expect(versAnnuaire("/login/oidc/exemple", "/app/#/appareils")).toBe("/login/oidc/exemple?next=%2Fapp%2F%23%2Fappareils");
});
