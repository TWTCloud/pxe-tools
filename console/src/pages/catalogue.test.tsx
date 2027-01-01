import { renderToStaticMarkup } from "react-dom/server";
import { expect, test, vi } from "vitest";
import catalogue from "../../contract/catalog.json";
import { famille } from "../systemes.ts";
import { Catalogue } from "./catalogue.tsx";

vi.mock("../api/lecture.ts", () => ({
  useLecture: () => ({ donnees: catalogue }),
}));

vi.mock("../droits.ts", () => ({ useMoi: () => undefined, peut: () => true }));
vi.mock("../route.ts", () => ({
  useRoute: () => ({ parametres: new URLSearchParams() }),
}));

test("le_catalogue_annonce_l_import_de_rhel_10_avec_une_icone_generique", () => {
  const page = renderToStaticMarkup(<Catalogue />);
  expect(page).toContain("Red Hat Enterprise Linux");
  expect(page).toContain(">9, 10</span>");
  expect(famille("rhel").logo).toBeUndefined();
});

test("le_catalogue_propose_le_media_sles_16_avec_une_icone_generique", () => {
  const page = renderToStaticMarkup(<Catalogue />);
  expect(page).toContain('aria-label="Ajouter SUSE Linux Enterprise Server"');
  expect(page).toContain(">16.0</span>");
  expect(page).toContain("Fournissez l’ISO Full officielle");
  expect(famille("sles").logo).toBeUndefined();
  expect(famille("opensuse").logo).toBeUndefined();
});

test("XCP-ng 8.3 a une ligne de téléchargement et une icône générique", () => {
  const page = renderToStaticMarkup(<Catalogue />);
  expect(page).toContain('aria-label="Télécharger XCP-ng 8.3"');
  expect(famille("xcp-ng").nom).toBe("XCP-ng");
  expect(famille("xcp-ng").usage).toBe("Hyperviseur Xen. XCP-ng ne démarre pas avec Secure Boot actif.");
  expect(famille("xcp-ng").logo).toBeUndefined();
});
