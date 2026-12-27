import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import type { Dossiers, Stockage } from "../api/types.ts";
import { VueEmplacements, VueParcours } from "./stockage.tsx";

const rien = () => {};
const dossier: Dossiers = {
  path: "/srv", parent: null, selectable: false, can_create: true,
  selection_reason: "Dossier à préparer sur le serveur. Le fichier d’autorisation manque.",
  directories: [
    { name: "iso", path: "/srv/iso", unavailable: null, note: null },
    { name: "partage", path: "/srv/partage", unavailable: "Ce dossier doit appartenir à root et être protégé en écriture.", note: null },
  ],
  truncated: true,
};
const parcours = (dossiers: Dossiers) =>
  renderToStaticMarkup(<VueParcours dossiers={dossiers} occupe={false} ouvrir={rien} actualiser={rien} creer={rien} choisir={rien} retour={rien} />);
const bouton = (page: string, texte: string) => page.split("<button").find((morceau) => morceau.split("</button>")[0]!.includes(texte))?.split(">")[0] ?? "";

test("un_dossier_non_autorise_ne_se_choisit_pas_et_un_dossier_protege_ne_s_ouvre_pas", () => {
  const page = parcours(dossier);
  expect(bouton(page, "Choisir ce dossier")).toContain('disabled=""');
  expect(bouton(page, "partage")).toContain('disabled=""');
  expect(bouton(page, "iso")).not.toContain('disabled=""');
  expect(page).toContain("Revenir aux emplacements de stockage");
  expect(page).toContain("Choisissez un sous-dossier ou créez-en un ici.");
  expect(page).toContain("La liste est limitée à 256 dossiers.");
  expect(page).toContain("Nouveau dossier");
});

test("les_emplacements_n_offrent_ni_retour_ni_creation", () => {
  const page = parcours({ path: null, parent: null, selectable: false, can_create: false, selection_reason: null, directories: [], truncated: false });
  expect(page).toContain("Aucun espace de stockage à afficher.");
  expect(page).not.toContain("..");
  expect(page).not.toContain("Nouveau dossier");
  expect(bouton(page, "Choisir ce dossier")).toContain('disabled=""');
});

test("les_emplacements_des_iso_ne_sont_montres_qu_avec_un_dossier_retenu", () => {
  const defaut: Stockage = { directory: "", http_root: "/srv/http", default_inbox: "/srv/http/media/inbox", inbox: "/srv/http/media/inbox", isos: null };
  const vue = (stockage: Stockage) => renderToStaticMarkup(<VueEmplacements stockage={stockage} />);
  expect(vue(defaut)).not.toContain("ISO conservées");
  expect(vue({ ...defaut, directory: "/srv/iso", inbox: "/srv/iso/inbox", isos: "/srv/iso/pxe-netboot-iso" })).toContain("/srv/iso/pxe-netboot-iso");
});
