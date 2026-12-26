import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { copier, filtrerClics } from "./copie.ts";

const souris = (detail: number, clientX = 0) => ({ detail, clientX, clientY: 0 });

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

test("clic_simple_copie_apres_le_delai", () => {
  const clics = filtrerClics();
  const agir = vi.fn();
  clics.appui(souris(1));
  clics.clic(souris(1), agir);
  expect(agir).not.toHaveBeenCalled();
  vi.runAllTimers();
  expect(agir).toHaveBeenCalledOnce();
});

test("double_clic_ne_copie_pas", () => {
  const clics = filtrerClics();
  const agir = vi.fn();
  clics.appui(souris(1));
  clics.clic(souris(1), agir);
  vi.advanceTimersByTime(150);
  clics.appui(souris(2));
  clics.clic(souris(2), agir);
  clics.annuler();
  vi.runAllTimers();
  expect(agir).not.toHaveBeenCalled();
});

test("glisse_ne_copie_pas", () => {
  const clics = filtrerClics();
  const agir = vi.fn();
  clics.appui(souris(1));
  clics.clic(souris(1, 40), agir);
  vi.runAllTimers();
  expect(agir).not.toHaveBeenCalled();
});

test("clavier_copie_tout_de_suite", () => {
  const agir = vi.fn();
  filtrerClics().clic(souris(0), agir);
  expect(agir).toHaveBeenCalledOnce();
});

test("la_zone_de_copie_ne_disparait_pas_avec_le_focus", async () => {
  const page = { nom: "page" };
  let actif: object = page;
  let perdu = false;
  const element = () => {
    const moi = {
      focus: () => void (actif = moi),
      select: () => undefined,
      append: () => undefined,
      remove: () => {
        if (actif !== moi) return;
        actif = page;
        perdu = true;
      },
    };
    return moi;
  };
  vi.stubGlobal("navigator", {});
  vi.stubGlobal("document", { createElement: element, execCommand: () => true });
  const champ = element();

  expect(await copier("EFFACER", element() as unknown as HTMLElement, champ as unknown as HTMLElement)).toBe(true);

  // Une fenêtre qui voit disparaître l’élément actif reprend le focus à l’image suivante.
  expect(perdu).toBe(false);
  expect(actif).toBe(champ);
});
