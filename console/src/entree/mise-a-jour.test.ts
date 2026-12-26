import { expect, test } from "vitest";
import { creerSuivi } from "./mise-a-jour.ts";
import { Muet, Refus, type EtatMiseAJour } from "./serveur.ts";

test("le_silence_d_un_redemarrage_devient_une_panne_s_il_dure", async () => {
  let heure = 0;
  let reponse: () => Promise<EtatMiseAJour> = () => Promise.resolve({ state: "installing", candidate: "1.1", step: "apply" });
  const muette = () => Promise.reject(new Muet());
  const suivre = creerSuivi(() => reponse(), () => heure);
  expect((await suivre()).state).toBe("installing");
  reponse = muette;
  expect(await suivre()).toMatchObject({ state: "restarting", candidate: "1.1" });
  heure = 4 * 60_000;
  expect((await suivre()).state).toBe("silent");
  // Une seule réponse suffit à repartir de zéro.
  reponse = () => Promise.resolve({ state: "restarting" });
  await suivre();
  reponse = muette;
  expect((await suivre()).state).toBe("restarting");
});

test("un_silence_hors_installation_reste_une_erreur", async () => {
  await expect(creerSuivi(() => Promise.reject(new Muet()))()).rejects.toThrow(Muet);
  await expect(creerSuivi(() => Promise.reject(new Refus(503, "Occupé.")))()).rejects.toThrow("Occupé.");
});
