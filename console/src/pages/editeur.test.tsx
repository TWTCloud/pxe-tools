import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/media-offers.json";
import { mediaPret, type SaisieMedia } from "../api/media.ts";
import type { OffresMedias } from "../api/types.ts";
import { ChoixEvaluation, ChoixRedHat } from "./editeur.tsx";

const offres = contrat as OffresMedias;
const saisie: SaisieMedia = { kind: "rhel9", origine: "editeur", fichier: false, nom: "", lien: "", sha256: "", profile: "", dvds: [], jeton: "", versions: [], langue: "fr-fr" };

test("le_jeton_red_hat_est_masque_et_le_dvd_annonce_sa_taille", () => {
  const page = renderToStaticMarkup(<ChoixRedHat offres={offres} saisie={saisie} changer={() => {}} />);
  expect(page).toContain("RHEL 9.9 · Intel / AMD 64 bits · 15,1 Go");
  expect(page).toContain('type="password"');
  expect(page).toContain("Pour RHEL 10, importez le DVD");
  expect(page).toContain("empreinte SHA-256");
});

test("l_evaluation_dit_ses_conditions", () => {
  const page = renderToStaticMarkup(<ChoixEvaluation offres={offres} saisie={{ ...saisie, kind: "windows-iso", versions: ["2025"] }} changer={() => {}} />);
  expect(page).toContain("Windows Server 2025");
  expect(page).toContain("180 jours");
});

test("le_dvd_sles_demande_un_fichier_local_et_une_somme_officielle_confirmee", () => {
  const dvd: SaisieMedia = {
    ...saisie, kind: "sles", origine: "serveur", nom: "sles-full.iso", sha256: "a".repeat(64), confirme: true,
  };
  expect(mediaPret(dvd)).toBe(true);
  expect(mediaPret({ ...dvd, sha256: "" })).toBe(false);
  expect(mediaPret({ ...dvd, confirme: false })).toBe(false);
  expect(mediaPret({ ...dvd, origine: "lien", lien: "https://example.test/sles.iso" })).toBe(false);
});
