import { expect, test } from "vitest";
import { erreursDuCompte } from "./compte.ts";

const saisie = (motDePasse: string, identifiant = "atelier", encore = motDePasse) => erreursDuCompte({ identifiant, motDePasse, encore });

test("le_mot_de_passe_se_compte_comme_sur_le_serveur", () => {
  expect(saisie("onze-lettre").motDePasse).toBe("12 caractères au minimum.");
  expect(saisie("éééééé").motDePasse).toBe("12 caractères au minimum.");
  expect(saisie("douze-lettre")).toEqual({});
  expect(saisie("a".repeat(72))).toEqual({});
  expect(saisie("é".repeat(37)).motDePasse).toMatch(/^Trop long/);
});

test("l_identifiant_et_la_confirmation", () => {
  expect(saisie("douze-lettre", "  ").identifiant).toBe("Choisissez un identifiant.");
  expect(saisie("douze-lettre", "ate:lier").identifiant).toBe("Sans deux-points.");
  expect(saisie("douze-lettre", "é".repeat(129)).identifiant).toBe("Cet identifiant est trop long.");
  expect(saisie("douze-lettre", "atelier", "autre").encore).toBe("Les deux mots de passe sont différents.");
});
