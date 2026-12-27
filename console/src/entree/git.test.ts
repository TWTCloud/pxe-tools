import { afterEach, expect, test, vi } from "vitest";
import { adresseValide, resultat, suivre, versSsh } from "./git.ts";
import type { Sonde } from "./serveur.ts";

const LUE: Sonde = {
  id: "a", repository: "https://git.example.test/equipe/modeles.git", state: "ready", branches: ["main"], default_branch: "main", inspected_branch: "main",
  requested_branch: "", requested_profile: "", profile_state: "found", profiles: [{ name: "Atelier", path: "atelier/profil.json" }], whole_allowed: true, message: "",
};

afterEach(() => vi.unstubAllGlobals());

test("chaque_lecture_mene_a_un_seul_ecran", () => {
  expect(resultat(LUE)).toBe("trouve");
  expect(resultat({ ...LUE, profiles: [...LUE.profiles, ...LUE.profiles] })).toBe("plusieurs");
  expect(resultat({ ...LUE, profile_state: "missing", profiles: [] })).toBe("aucun");
  expect(resultat({ ...LUE, profile_state: "invalid", profiles: [] })).toBe("invalide");
  expect(resultat({ ...LUE, inspected_branch: null })).toBe("branche");
  expect(resultat({ ...LUE, branches: [] })).toBe("vide");
  expect(resultat({ ...LUE, state: "failed" })).toBe("inaccessible");
  expect(resultat({ ...LUE, state: "ssh_unavailable" })).toBe("sans-cle");
});

test("une_adresse_avec_un_secret_est_refusee", () => {
  expect(adresseValide("https://git.example.test/a/b.git")).toBe(true);
  expect(adresseValide("git@git.example.test:a/b.git")).toBe(true);
  expect(adresseValide("https://jeton@git.example.test/a/b.git")).toBe(false);
  expect(adresseValide("https://git.example.test/a/b?jeton=1")).toBe(false);
  expect(adresseValide("equipe/modeles")).toBe(false);
});

test("l_adresse_ssh_se_deduit_de_celle_du_navigateur", () => {
  expect(versSsh("https://git.example.test/equipe/modeles")).toBe("git@git.example.test:equipe/modeles.git");
  expect(versSsh("https://git.example.test/equipe/modeles.git")).toBe("git@git.example.test:equipe/modeles.git");
  expect(versSsh("git@git.example.test:equipe/modeles.git")).toBeUndefined();
});

test("la_lecture_se_suit_jusqu_au_bout_sauf_si_une_autre_l_a_remplacee", async () => {
  const repondre = (...sondes: unknown[]) => vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(Response.json(sondes.shift()))));
  const depart: Sonde = { ...LUE, state: "pending" };
  repondre({ ...LUE, state: "running" }, LUE);
  await expect(suivre(depart, 0)).resolves.toEqual(LUE);
  repondre({ ...LUE, id: "b" });
  await expect(suivre(depart, 0)).rejects.toThrow("remplacée");
  repondre(null);
  await expect(suivre(depart, 0)).rejects.toThrow("remplacée");
});
