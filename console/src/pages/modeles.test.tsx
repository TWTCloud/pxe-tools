import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import exemple from "../../contract/presets.json";
import type { Modele } from "../api/types.ts";
import { SansMedia } from "./modele.tsx";
import { ListeModeles } from "./modeles.tsx";

test("un_modele_dit_son_type_et_ses_appareils", () => {
  const rendu = renderToStaticMarkup(<ListeModeles modeles={exemple.presets as Modele[]} />);
  expect(rendu).toContain("Poste");
  expect(rendu).toContain("Debian simple");
  expect(rendu).toContain("1 appareil");
});

test("une_liste_vide_dit_quand_il_faut_un_modele", () => {
  expect(renderToStaticMarkup(<ListeModeles modeles={[]} />)).toContain("Aucun modèle");
});

test("un_modele_sans_image_dit_s_il_peut_deja_s_installer", () => {
  const missing = [{ image: "4", version: "13.7.0", arch: "arm64" }];
  expect(renderToStaticMarkup(<SansMedia media={{ ready: false, missing }} />)).toContain("Aucune image de ce modèle");
  const partiel = renderToStaticMarkup(<SansMedia media={{ ready: true, missing }} />);
  expect(partiel).toContain("s’installe déjà");
  // Sans le droit de modifier les images, le catalogue reste la seule suite.
  expect(partiel).not.toContain("Télécharger");
  expect(partiel).toContain("Ouvrir le catalogue");
});
