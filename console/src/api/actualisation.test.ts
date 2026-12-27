import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { repeter, suivreLecture } from "./actualisation.ts";
import { ErreurApi } from "./client.ts";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

/** Un onglet qu’on peut cacher et montrer. */
function fauxOnglet(cache = false) {
  const ecouteurs = new Set<() => void>();
  return {
    hidden: cache,
    ecouteurs,
    addEventListener: (_: string, ecouteur: () => void) => void ecouteurs.add(ecouteur),
    removeEventListener: (_: string, ecouteur: () => void) => void ecouteurs.delete(ecouteur),
    cacher(valeur: boolean) {
      this.hidden = valeur;
      ecouteurs.forEach((ecouteur) => ecouteur());
    },
  };
}

test("suspend_l_actualisation_en_arriere_plan", () => {
  const charger = vi.fn();
  const onglet = fauxOnglet();
  const arreter = repeter(charger, 5000, onglet);

  vi.advanceTimersByTime(10_000);
  expect(charger).toHaveBeenCalledTimes(2);

  onglet.cacher(true);
  vi.advanceTimersByTime(60_000);
  expect(charger).toHaveBeenCalledTimes(2);
  expect(vi.getTimerCount()).toBe(0);

  onglet.cacher(false);
  expect(charger).toHaveBeenCalledTimes(3);
  vi.advanceTimersByTime(5000);
  expect(charger).toHaveBeenCalledTimes(4);

  arreter();
  vi.advanceTimersByTime(60_000);
  expect(charger).toHaveBeenCalledTimes(4);
  expect(onglet.ecouteurs.size).toBe(0);
});

test("un_onglet_ouvert_cache_attend_d_etre_montre", () => {
  const charger = vi.fn();
  const onglet = fauxOnglet(true);
  repeter(charger, 5000, onglet);

  vi.advanceTimersByTime(60_000);
  expect(charger).not.toHaveBeenCalled();
  onglet.cacher(false);
  expect(charger).toHaveBeenCalledTimes(1);
});

test("arrete_l_actualisation_quand_le_suivi_disparait", async () => {
  for (const statut of [401, 403, 404]) {
    const lire = vi.fn(() => Promise.reject(new ErreurApi(statut, "Refus.")));
    const erreur = vi.fn();
    const arreter = suivreLecture(lire, 5000, fauxOnglet(), { donnees: vi.fn(), erreur });
    await vi.advanceTimersByTimeAsync(20_000);
    expect(lire, `${statut}`).toHaveBeenCalledTimes(1);
    expect(erreur).toHaveBeenCalledTimes(1);
    arreter();
  }

  // Une panne passagère, elle, n’arrête rien.
  const lire = vi.fn(() => Promise.reject(new ErreurApi(500, "Panne.")));
  const arreter = suivreLecture(lire, 5000, fauxOnglet(), { donnees: vi.fn(), erreur: vi.fn() });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(lire).toHaveBeenCalledTimes(3);
  arreter();
});
