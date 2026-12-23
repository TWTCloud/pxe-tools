import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { repeter } from "./actualisation.ts";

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
