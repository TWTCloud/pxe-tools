import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import options from "../../contract/install-options.json";
import type { CarteInstallation } from "../api/types.ts";
import { ReseauDeLInstallation } from "./reseau-installation.tsx";

const CARTES: CarteInstallation[] = [...options.debian.cards, { mac: "02:00:00:00:00:08", name: "eno2", speed_mbps: null, boot: false }];
const rendu = (cartes: CarteInstallation[], parCarte: boolean) => renderToStaticMarkup(
  <ReseauDeLInstallation cartes={cartes} dns={["192.0.2.53"]} parCarte={parCarte} champs={{ net_020000000008_mode: "static" }} changer={() => {}} />,
);

test("les_cartes_se_reglent_une_par_une", () => {
  const html = rendu(CARTES, true);

  expect(html).toContain("eno1 · 02:00:00:00:00:07 · 1000 Mbit/s · démarrage PXE");
  expect(html).toContain("eno2 · 02:00:00:00:00:08");
  // L’adresse fixe part avec le DNS des réglages, montré d’avance.
  expect(html).toContain('value="192.0.2.53"');
  expect(rendu(CARTES, false)).not.toContain("eno2");
});

test("sans_carte_de_demarrage_le_reseau_suit_le_modele", () => {
  expect(rendu(CARTES.map((c) => ({ ...c, boot: false })), false)).toContain("La carte de démarrage PXE ne figure pas");
});
