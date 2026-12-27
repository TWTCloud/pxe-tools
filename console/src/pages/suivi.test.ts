import { expect, test } from "vitest";
import type { Activite, Etape } from "../api/types.ts";
import { adresseSuivi } from "./activite.tsx";
import { momentEtape } from "./suivi.tsx";

const operation = (source: Activite["source"], kind: Activite["kind"]): Activite => ({
  source, id: "14", kind, outcome: "running", device: { id: "5", name: "atelier-05" }, author: null, message: null, created_at: null, updated_at: null,
  ended_at: null,
});

test("n_ouvre_un_suivi_que_pour_les_operations_a_etapes", () => {
  expect(adresseSuivi(operation("action", "install"))).toBe("/appareils/5/suivi?action=14");
  expect(adresseSuivi(operation("action", "wipe"))).toBe("/appareils/5/operation?action=14");
  expect(adresseSuivi(operation("action", "inventory"))).toBeUndefined();
  // Sans action, le serveur n’a pas d’étapes à donner.
  expect(adresseSuivi(operation("installation", "install"))).toBeUndefined();
});

test("ne_date_pas_une_etape_sans_signal", () => {
  const etape = (changement: Partial<Etape>): Etape => ({ code: "boot", label: "Démarrage", state: "done", long: false, assumed: false, at: null, ...changement });
  expect(momentEtape(etape({ state: "unreported" }))).toBe("Non signalée");
  expect(momentEtape(etape({ state: "unreached" }))).toBe("Non atteinte");
  expect(momentEtape(etape({ state: "upcoming" }))).toBe("");
  expect(momentEtape(etape({ at: "2026-12-22T09:21:00Z" }))).toMatch(/^\d\d:\d\d$/);
  expect(momentEtape(etape({ at: "2026-12-22T09:21:00Z", assumed: true }))).toMatch(/^Supposée à /);
});
