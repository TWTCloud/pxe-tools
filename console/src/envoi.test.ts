import { expect, test } from "vitest";
import { creerGarde } from "./envoi.ts";

test("n_envoie_qu_une_fois", async () => {
  const garde = creerGarde();
  let envois = 0;
  let terminer: () => void = () => {};
  const envoyer = () => {
    envois += 1;
    return new Promise<void>((rendre) => {
      terminer = rendre;
    });
  };

  const premier = garde(envoyer);
  expect(garde(envoyer)).toBeNull();
  expect(envois).toBe(1);

  terminer();
  await premier;
  // La réponse reçue, une nouvelle demande peut partir.
  expect(garde(envoyer)).not.toBeNull();
  expect(envois).toBe(2);
});

test("un_echec_rend_la_main", async () => {
  const garde = creerGarde();
  await expect(garde(async () => Promise.reject(new Error("refusé")))).rejects.toThrow("refusé");
  expect(garde(async () => 1)).not.toBeNull();
});
