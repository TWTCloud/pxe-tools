import { expect, test } from "vitest";
import { mediaPret, type SaisieMedia } from "./media.ts";

const saisie: SaisieMedia = { kind: "windows-iso", origine: "serveur", fichier: false, nom: "poste.iso", lien: "", sha256: "a".repeat(64), profile: "", dvds: [], jeton: "", versions: [], langue: "fr-fr" };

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

test("chez_l_editeur_il_faut_un_choix_et_le_jeton_red_hat", () => {
  const redhat: SaisieMedia = { ...saisie, kind: "rhel9", origine: "editeur", sha256: "" };
  expect(mediaPret({ ...redhat, dvds: ["9.9-amd64"], jeton: "jeton-fictif" })).toBe(true);
  expect(mediaPret({ ...redhat, dvds: ["9.9-amd64"], jeton: "  " })).toBe(false);
  expect(mediaPret({ ...redhat, jeton: "jeton-fictif" })).toBe(false);
  const evaluation: SaisieMedia = { ...saisie, origine: "editeur", sha256: "" };
  expect(mediaPret({ ...evaluation, versions: ["2025"] })).toBe(true);
  expect(mediaPret(evaluation)).toBe(false);
  expect(mediaPret({ ...evaluation, versions: ["2025"], langue: "" })).toBe(false);
});
