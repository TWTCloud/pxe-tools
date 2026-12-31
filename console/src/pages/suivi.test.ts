import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contratFiche from "../../contract/device.json";
import contratSuivi from "../../contract/action.json";
import type { Activite, Etape, FicheAppareil, SuiviAction } from "../api/types.ts";
import { adresseSuivi } from "./activite.tsx";
import { VueSuivi, momentEtape } from "./suivi.tsx";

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

test("les_journaux_se_telechargent_quelle_que_soit_l_issue", () => {
  const suivi = contratSuivi as SuiviAction;
  const rendre = (outcome: SuiviAction["outcome"], actions: Partial<SuiviAction["actions"]> = {}) =>
    renderToStaticMarkup(createElement(VueSuivi, { suivi: { ...suivi, outcome, downloads: ["install"], actions: { cancel: false, close: false, reschedule: null, ...actions } }, fiche: contratFiche as FicheAppareil }));

  for (const outcome of ["running", "success", "failed", "cancelled", "closed"] as const) expect(rendre(outcome), outcome).toContain("Journal d’installation");
  // En cours, le menu les propose déjà à qui peut clôturer.
  expect(rendre("running", { close: true })).not.toContain("Journal d’installation");
  expect(rendre("failed", { reschedule: "ansible" })).toContain("Ouvrir l’automatisation Ansible");
});

test.each([
  { cas: "garde refusé", partitionnement: false, effacement: false, ansible: false },
  { cas: "partitionnement signalé", partitionnement: true, effacement: false, ansible: false },
  { cas: "effacement seul", partitionnement: false, effacement: true, ansible: false },
  { cas: "effacement et partitionnement", partitionnement: true, effacement: true, ansible: false },
  { cas: "échec Ansible après installation", partitionnement: true, effacement: false, ansible: true },
])("affiche les conséquences établies par les signaux reçus ($cas)", ({ partitionnement, effacement, ansible }) => {
  const suivi = contratSuivi as SuiviAction;
  const failure = { ...contratSuivi.failure, partitioning_reported: partitionnement, disk_erased: effacement };
  const rendu = renderToStaticMarkup(createElement(VueSuivi, { suivi: { ...suivi, failure, ansible_failed: ansible }, fiche: contratFiche as FicheAppareil }));
  expect(rendu).not.toMatch(/l’appareil ne démarrera pas/i);
  expect(rendu.includes("Le partitionnement a été signalé")).toBe(partitionnement);
  expect(/l’appareil pourrait ne plus démarrer/i.test(rendu)).toBe(partitionnement && !ansible);
  expect(rendu.includes("L’effacement demandé avant l’installation a réussi")).toBe(effacement);
});
