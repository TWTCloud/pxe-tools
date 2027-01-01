import { expect, test } from "vitest";
import exemple from "../../contract/preset.json";
import type { FicheModele } from "../api/types.ts";
import { creation, modification, saisieDe } from "./saisie.ts";

const linux: FicheModele = { ...(exemple as FicheModele), family: "ubuntu", method: "automatic", version: "24.04", login: "atelier", has_password: true, edition: null, ansible: null };

test("mot_de_passe_vide_conserve_l_ancien", () => {
  const envoi = modification(saisieDe(linux), linux, false);
  expect(envoi).not.toHaveProperty("password");
  // Le serveur reprend tout le modèle : la version et le compte doivent repartir.
  expect(envoi).toEqual({ name: linux.name, version: "24.04", login: "atelier" });
  expect(modification({ ...saisieDe(linux), mdp: "un mot de passe long" }, linux, false).password).toBe("un mot de passe long");
});

test("un_modele_windows_ne_porte_ni_compte_ni_mot_de_passe", () => {
  const windows = exemple as FicheModele;
  expect(modification(saisieDe(windows), windows, false)).toEqual({ name: windows.name, version: windows.version });
  expect(creation({ ...saisieDe(windows), compte: "atelier", mdp: "un mot de passe long" })).toEqual({ family: "windows", name: windows.name, version: windows.version });
});

test("un_modele_proxmox_backup_transmet_le_courriel_du_compte_root", () => {
  const modele = { ...linux, family: "proxmox-backup" as const, login: "root", version: "4.2-1", email: "admin@example.test" };
  const saisie = { ...saisieDe(modele), mdp: "phrase-de-test" };
  const attendu = { name: modele.name, version: "4.2-1", email: modele.email, password: saisie.mdp };
  expect(creation(saisie)).toEqual({ ...attendu, family: "proxmox-backup" });
  expect(modification(saisie, modele, false)).toEqual(attendu);
});

test("la_creation_debian_n_envoie_que_ce_que_le_serveur_lit", () => {
  const saisie = { ...saisieDe(linux), famille: "debian", version: "trixie", mdp: "un mot de passe long" };
  expect(Object.keys(creation(saisie)).sort()).toEqual(["codename", "family", "login", "name", "password"]);
});
