import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { filtrerClics } from "./copie.ts";

const souris = (detail: number, clientX = 0) => ({ detail, clientX, clientY: 0 });

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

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
