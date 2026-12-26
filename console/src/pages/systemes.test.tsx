import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/systems.json";
import type { Systemes } from "../api/types.ts";
import { VueSystemes } from "./systemes.tsx";

test("un_transfert_muet_est_signale_et_peut_se_relancer", () => {
  const liste = contrat as Systemes;
  const libre = { allowed: true, reason: null };
  const page = renderToStaticMarkup(<VueSystemes donnees={{
    ...liste,
    images: [{ ...liste.images[0]!, state: "stalled", progress: 42, error: "Aucune progression depuis plus de 5 minutes.", actions: { enable: libre, download: libre, delete: libre } }],
  }} />);

  expect(page).toContain("Transfert sans progression");
  expect(page).toContain("Aucune progression depuis plus de 5 minutes.");
  expect(page).toContain("Arrêté à 42 %.");
  expect(page).toContain("Relancer le téléchargement");
});
