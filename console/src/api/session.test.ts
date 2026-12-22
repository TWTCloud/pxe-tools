import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ErreurApi, ErreurCoupure } from "./client.ts";
import { surveillerSession } from "./session.ts";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

test("prolonge_la_session_pendant_une_saisie", async () => {
  const appels: string[] = [];
  const client = {
    lire: async <T>() => {
      appels.push("GET");
      return { remaining: 60 } as T;
    },
    ecrire: async <T>() => {
      appels.push("POST");
      return { remaining: 60 } as T;
    },
  };
  let saisir: (evenement: Event) => void = () => {};
  const page = {
    hidden: false,
    addEventListener: (nom: string, ecouter: EventListenerOrEventListenerObject) => {
      if (nom === "input") saisir = ecouter as (evenement: Event) => void;
    },
    removeEventListener: () => {},
  };

  const arreter = surveillerSession(client, page);
  await vi.advanceTimersByTimeAsync(0);
  expect(appels).toEqual(["GET"]);

  // Un événement fabriqué par un script ne prolonge rien.
  saisir({ isTrusted: false } as Event);
  await vi.advanceTimersByTimeAsync(10);
  expect(appels).toEqual(["GET"]);

  saisir({ isTrusted: true } as Event);
  saisir({ isTrusted: true } as Event);
  await vi.advanceTimersByTimeAsync(10);
  expect(appels).toEqual(["GET", "POST"]);

  // Un second geste attend cinq secondes.
  saisir({ isTrusted: true } as Event);
  await vi.advanceTimersByTimeAsync(4000);
  expect(appels).toEqual(["GET", "POST"]);
  await vi.advanceTimersByTimeAsync(1100);
  expect(appels).toEqual(["GET", "POST", "POST"]);

  // À l’échéance, la session est relue.
  await vi.advanceTimersByTimeAsync(60_000);
  expect(appels.at(-1)).toBe("GET");
  arreter();
});

const pageMuette = { hidden: false, addEventListener: () => {}, removeEventListener: () => {} };
const clientQui = (lire: () => Promise<unknown>) => ({ lire: lire as <T>() => Promise<T>, ecrire: lire as <T>() => Promise<T> });

test("redemande_l_echeance_apres_un_echec", async () => {
  const lire = vi.fn().mockRejectedValueOnce(new ErreurCoupure()).mockResolvedValue({ remaining: 60 });
  const arreter = surveillerSession(clientQui(lire), pageMuette);

  await vi.advanceTimersByTimeAsync(4000);
  expect(lire).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1100);
  expect(lire).toHaveBeenCalledTimes(2);
  arreter();
});

test("ne_redemande_rien_sans_session_locale", async () => {
  const lire = vi.fn().mockRejectedValue(new ErreurApi(403, "Accès réservé"));
  const arreter = surveillerSession(clientQui(lire), pageMuette);

  await vi.advanceTimersByTimeAsync(60_000);
  expect(lire).toHaveBeenCalledTimes(1);
  arreter();
});
