import { expect, test } from "vitest";
import { issueDe, motifDe, versAnnuaire } from "./connexion.ts";

test("l_adresse_dit_pourquoi_se_reconnecter", () => {
  const motif = (demande: string) => motifDe(new URLSearchParams(demande));
  expect(motif("next=%2Fapp%2F&reason=idle")).toBe("inactivite");
  expect(motif("reason=expired")).toBe("duree");
  expect(motif("next=%2Finit%2Fusage")).toBe("inachevee");
  expect(motif("next=%2Fapp%2F")).toBeUndefined();
});

test("la_fin_du_passage_par_l_annuaire_se_lit_sans_faire_confiance_a_l_adresse", () => {
  const issue = (search: string, hash = "") => issueDe({ search, hash, origin: "https://pxe.test" });
  expect(issue("?failed=denied&provider=exemple")).toEqual({ genre: "echec", cause: "denied", annuaire: "/login/oidc/exemple" });
  expect(issue("?failed=denied&provider=../x")).toEqual({ genre: "echec", cause: "denied", annuaire: undefined });
  expect(issue("?failed=autre")).toBeUndefined();
  expect(issue("?access=unknown", "#code=7KQ2-M9XD-4HTR")).toEqual({ genre: "acces", code: "7KQ2-M9XD-4HTR" });
  expect(issue("?access=unknown", "#code=appelez-le-01")).toBeUndefined();
  expect(issue("?opened=%2Fapp%2F%23%2Factivite")).toEqual({ genre: "ouverte", vers: "/app/#/activite" });
  for (const ailleurs of ["https://ailleurs.test/", "//ailleurs.test/", "/\\ailleurs.test/", "javascript:alert(1)"]) expect(issue(`?${new URLSearchParams({ opened: ailleurs })}`), ailleurs).toBeUndefined();
});

test("la_page_demandee_suit_le_passage_par_l_annuaire", () => {
  expect(versAnnuaire("/login/oidc/exemple", null)).toBe("/login/oidc/exemple");
  expect(versAnnuaire("/login/oidc/exemple", "/app/#/appareils")).toBe("/login/oidc/exemple?next=%2Fapp%2F%23%2Fappareils");
});
