import { expect, test } from "vitest";
import { codeDuLien, mettreEnForme, porteUnCode } from "./lien.ts";

test("le_lien_remplit_le_code", () => {
  expect(codeDuLien("#code=48210673")).toBe("4821-0673");
  expect(codeDuLien("#code=4821-0673")).toBe("4821-0673");
  expect(codeDuLien("#code=0a1b-2c3d-4e5f")).toBe("0a1b-2c3d-4e5f");
});

test("un_lien_douteux_ne_remplit_rien", () => {
  for (const fragment of ["", "#", "#code=", "#code=4821", "#code=<b>48210673</b>", "#code=48210673&code=00000000", "#autre=48210673"]) expect(codeDuLien(fragment), fragment).toBeUndefined();
  // Il est pourtant retiré de l’adresse : un code mal recopié n’a pas à rester dans l’historique.
  expect(porteUnCode("#code=4821")).toBe(true);
  expect(porteUnCode("#autre=1")).toBe(false);
});

test("le_tiret_se_pose_seul", () => {
  expect(mettreEnForme("4821")).toBe("4821");
  expect(mettreEnForme("48210")).toBe("4821-0");
  expect(mettreEnForme("48210673")).toBe("4821-0673");
  expect(mettreEnForme("4821-06")).toBe("4821-06");
  expect(mettreEnForme("1234567812345678")).toBe("1234567812345678");
});
