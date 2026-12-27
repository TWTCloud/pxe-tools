import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/preset-deployment.json";
import type { ReglagesDebian } from "../api/types.ts";
import { carteReseau } from "./recette.ts";
import { EditeurReseau } from "./reseau.tsx";

const reference = (contrat as unknown as ReglagesDebian).reference!;
const cartes = [carteReseau({ mac: "02:00:00:00:00:01" }), carteReseau({ mac: "02:00:00:00:00:02", vlan: "30" })];
const page = (principale: number) => renderToStaticMarkup(<EditeurReseau cartes={cartes} principale={principale} reference={reference} changer={() => undefined} choisirReference={() => undefined} />);

test("la_liste_distingue_la_carte_principale_de_celle_du_demarrage", () => {
  expect(page(1)).toMatch(/Carte 1<.*02:00:00:00:00:01.*démarrage PXE.*Carte principale<.*02:00:00:00:00:02/);
  expect(page(1).match(/démarrage PXE/g)).toHaveLength(1);
});

test("le_vlan_de_la_carte_principale_suit_la_carte_de_demarrage_du_serveur", () => {
  expect(page(1)).not.toContain("À corriger avant d’enregistrer");
  expect(page(1)).toContain("réseau virtuel 30");
});
