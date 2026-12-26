import { expect, test } from "vitest";
import type { Accueil } from "../api/types.ts";
import { arriveeDe } from "./accueil.tsx";

const RESEAU: NonNullable<Accueil["network"]> = { preparation: null, active: true, ready: true, tone: "success", state: "En écoute", summary: "En écoute", role: "", role_details: "", networks: [] };

test("l_arrivee_s_efface_des_que_le_reseau_est_actif", () => {
  expect(arriveeDe(RESEAU)).toBeUndefined();
  expect(arriveeDe({ ...RESEAU, ready: false })).toBeUndefined();
  // Sans le droit de voir le réseau, rien n’est affirmé à son sujet.
  expect(arriveeDe(null)).toBeUndefined();
  expect(arriveeDe({ ...RESEAU, active: false, ready: false })).toBe("coupe");
  const preparation = { step: "alpine", failed: false, progress: 42, job: 7 } as const;
  expect(arriveeDe({ ...RESEAU, active: false, ready: false, preparation })).toBe(preparation);
});
