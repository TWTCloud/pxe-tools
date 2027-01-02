import { expect, test } from "vitest";
import type { EvenementApplication, PointApplication } from "../api/types.ts";
import { avancement, duree, etatDe, raconter } from "./suivi-application.ts";

const neuve = { version: "2.0", published_at: null, notes: null, changes_data: false };
const etat = (plus: Partial<Parameters<typeof etatDe>[0]>) => etatDe({ status: "success", steps: [], kept: false, available: null, ...plus });
const points = (...suite: string[]): PointApplication[] => suite.map((p, n) => [...p.split(" "), n] as unknown as PointApplication);

test("l’état dit d’abord ce qui demande une action", () => {
  expect(etat({})).toBe("ajour");
  expect(etat({ available: neuve })).toBe("nouvelle");
  expect(etat({ available: neuve, kept: true })).toBe("figee");
  expect(etat({ status: "pending", available: neuve })).toBe("cours");
  expect(etat({ status: "interrupted", kept: true })).toBe("interrompue");
  expect(etat({ status: "failed", steps: points("controle echec", "retour en_cours", "retour ok"), available: neuve })).toBe("echec");
  expect(etat({ status: "failed", steps: points("controle echec", "retour en_cours", "retour echec") })).toBe("arretee");
  expect(etat({ status: "failed", steps: points("base echec") })).toBe("echec");
});

test("les étapes suivent ce que le serveur de l’application annonce", () => {
  const suite = points("machine ok", "base sauvegardee", "application sauvegardee", "base en_cours", "base ok", "application en_cours", "application demarree",
    "application ok", "controle en_cours", "controle ok");
  expect([1, 2, 3, 6, 7, 9, 10].map((n) => avancement("update", suite.slice(0, n)))).toEqual([0, 0, 1, 1, 2, 3, 4]);
  expect(avancement("install", points("machine ok", "base en_cours"))).toBe(1);
  expect(avancement("update", points("application sauvegardee", "application demarree", "controle en_cours", "controle echec", "retour en_cours", "application demarree"))).toBe(3);
});

test("l’historique distingue un échec remis, un échec non remis et un retour avec restauration", () => {
  const e: EvenementApplication = { id: 1, operation: "update", status: "success", from_version: "1.0", to_version: "2.0", recovery: null, actor: null, started_at: null, ended_at: "2026-12-12T09:30:00Z" };
  expect(raconter(e)).toEqual({ titre: "Mise à jour vers la 2.0" });
  expect(raconter({ ...e, status: "failed", recovery: "ok" })).toEqual({ titre: "La mise à jour vers la 2.0 a échoué", detail: "L’état précédent a été remis, sans perte." });
  expect(raconter({ ...e, status: "failed", recovery: "echec" }).detail).toBe("L’état précédent n’a pas pu être remis.");
  expect(raconter({ ...e, operation: "restore", from_version: "2.0", to_version: "1.0" }).titre).toBe("Retour à la 1.0");
  expect(raconter({ ...e, operation: "restore", from_version: "1.0", to_version: "1.0" }).titre).toBe("Sauvegarde restaurée");
});

test("la durée perdue se lit en minutes, en heures, puis en jours", () => {
  const maintenant = Date.parse("2026-12-12T12:00:00Z");
  expect(["2026-12-12T11:48:00Z", "2026-12-12T08:55:00Z", "2026-12-12T09:00:00Z", "2026-12-08T12:00:00Z"].map((d) => duree(d, maintenant)))
    .toEqual(["12 min", "3 h 05", "3 h", "4 jours"]);
});
