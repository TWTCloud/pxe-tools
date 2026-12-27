import { afterEach, expect, test, vi } from "vitest";
import { copier } from "./copie.ts";

afterEach(() => void vi.unstubAllGlobals());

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
