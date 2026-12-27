import { expect, test, vi } from "vitest";
import exemple from "../../contract/settings-network.json";
import { suivreLecture } from "../api/actualisation.ts";
import { ErreurCoupure } from "../api/client.ts";
import type { ReseauPxe } from "../api/types.ts";
import { formulaireDe, rythme, saisieReseau } from "./reseau.tsx";

const reseau = exemple as ReseauPxe;

test("reprend_apres_application_reseau", async () => {
  vi.useFakeTimers();
  const reponses: (ReseauPxe | Error)[] = [{ ...reseau, pending: true }, new ErreurCoupure(), { ...reseau, pending: false }];
  const lire = async () => {
    const reponse = reponses.shift() ?? reseau;
    if (reponse instanceof Error) throw reponse;
    return reponse;
  };
  const recus: boolean[] = [];
  const erreurs: Error[] = [];
  const onglet = { hidden: false, addEventListener: () => {}, removeEventListener: () => {} };
  const arreter = suivreLecture(lire, rythme(true), onglet, { donnees: (d) => recus.push(d.pending), erreur: (e) => erreurs.push(e) });

  await vi.advanceTimersByTimeAsync(2 * (rythme(true) as number));
  arreter();
  vi.useRealTimers();

  expect(recus).toEqual([true, false]);
  expect(erreurs).toEqual([]);
  expect(rythme(false)).toBeUndefined();
});

test("le_dhcp_n_est_envoye_qu_en_mode_serveur", () => {
  const depart = formulaireDe(reseau);
  expect(depart.confirm).toBe(false);
  expect(saisieReseau(depart).dhcp).toMatchObject({ first: "192.0.2.100", dns: ["192.0.2.53"], confirm: false });
  expect(saisieReseau({ ...depart, custom: "192.0.2.0/25" }).custom_subnet).toBeNull();
  expect(saisieReseau({ ...depart, role: "proxy", custom: "192.0.2.0/25" })).toMatchObject({ dhcp: null, custom_subnet: "192.0.2.0/25" });
  expect(saisieReseau({ ...depart, role: "console" })).toMatchObject({ addresses: [], dhcp: null, proxy_subnet: null });
});
