import { expect, test } from "vitest";
import { mediaPret, type SaisieMedia } from "./media.ts";

const saisie: SaisieMedia = { kind: "windows-iso", origine: "serveur", fichier: false, nom: "poste.iso", lien: "", sha256: "a".repeat(64), profile: "" };

test("le_media_demande_son_empreinte_sauf_envoi_et_evaluation", () => {
  expect(mediaPret(saisie)).toBe(true);
  expect(mediaPret({ ...saisie, sha256: "" })).toBe(false);
  expect(mediaPret({ ...saisie, origine: "envoi", fichier: true, sha256: "" })).toBe(true);
  expect(mediaPret({ ...saisie, origine: "lien", lien: "https://software-static.download.prss.microsoft.com/a.iso", sha256: "" })).toBe(true);
  expect(mediaPret({ ...saisie, origine: "lien", lien: "http://depot.example/a.iso" })).toBe(false);
  expect(mediaPret({ ...saisie, nom: "dossier/poste.iso" })).toBe(false);
  expect(mediaPret({ ...saisie, kind: "winpe" })).toBe(false);
  expect(mediaPret({ ...saisie, kind: "rhel9", sha256: "" })).toBe(true);
  expect(mediaPret({ ...saisie, kind: "rhel9" })).toBe(false);
  expect(mediaPret({ ...saisie, kind: "rhel9", confirme: true })).toBe(true);
});
