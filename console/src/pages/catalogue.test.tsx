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
