import { expect, test } from "vitest";
import { adresse, momentDe } from "./nouveau-port.ts";

test("l_essai_se_lit_depuis_le_port_essaye", () => {
  const essai = { port: 8443, active: 443, trial: { port: 8443, mine: true, token: "jeton" } };
  expect(momentDe(essai, false)).toBe("a-confirmer");
  expect(momentDe({ ...essai, trial: { port: 8443, mine: false, token: null } }, false)).toBe("autre");
  expect(momentDe(essai, true)).toBe("termine");
  expect(momentDe({ ...essai, trial: null }, false)).toBe("termine");
  // Gardé : une coupure passagère ne fait pas croire que l’essai a échoué.
  expect(momentDe({ port: 8443, active: 8443, trial: null }, true)).toBe("confirme");
});

test("le_port_ordinaire_ne_s_ecrit_pas", () => {
  expect(adresse("192.0.2.10", 443)).toBe("https://192.0.2.10");
  expect(adresse("192.0.2.10", 8443)).toBe("https://192.0.2.10:8443");
});
