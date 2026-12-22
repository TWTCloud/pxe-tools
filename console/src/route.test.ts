import { expect, test } from "vitest";
import { analyser } from "./route.ts";

test("lit_l_adresse_apres_le_diese", () => {
  const route = analyser("#/appareils/atelier%2003/suivi?mode=sombre&parc=vide");
  expect(route.chemin).toBe("/appareils/atelier%2003/suivi");
  expect(route.segments).toEqual(["appareils", "atelier 03", "suivi"]);
  expect(route.parametres.get("mode")).toBe("sombre");
  expect(route.parametres.get("parc")).toBe("vide");

  expect(analyser("")).toMatchObject({ chemin: "/", segments: [] });
  expect(analyser("#/")).toMatchObject({ chemin: "/", segments: [] });
  expect(analyser("#//appareils//").chemin).toBe("/appareils");
  expect(analyser("#/appareils/%E0%A4%A").segments).toEqual(["appareils", "%E0%A4%A"]);
});
