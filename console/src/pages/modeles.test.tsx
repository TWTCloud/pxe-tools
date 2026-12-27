import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import exemple from "../../contract/presets.json";
import type { Modele } from "../api/types.ts";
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
