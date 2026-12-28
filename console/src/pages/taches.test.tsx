import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/job.json";
import moi from "../../contract/me.json";
import type { DetailTache, Moi, Permission } from "../api/types.ts";
import { MoiContexte } from "../droits.ts";
import { Retour, VueTache } from "./taches.tsx";

const tache = contrat as DetailTache;

test("une_tache_qui_attend_une_reprise_mene_a_un_ecran_de_la_console", () => {
  const conflit = renderToStaticMarkup(<VueTache t={{ ...tache, status: "needs_confirmation", preset: "3" }} />);
  expect(conflit).toContain('href="#/systemes/modeles/3"');
  const redhat = renderToStaticMarkup(<VueTache t={{ ...tache, redhat_token: true }} />);
  expect(redhat).toContain('href="#/systemes/catalogue?media=rhel"');
  expect(conflit + redhat).not.toContain("console actuelle");
});

test("le_retour_mene_a_une_page_que_le_compte_peut_lire", () => {
  const retour = (...permissions: Permission[]) => renderToStaticMarkup(<MoiContexte.Provider value={{ ...(moi as Moi), permissions }}><Retour /></MoiContexte.Provider>);
  expect(retour("jobs.read", "logs.read")).toContain('href="#/activite/serveur"');
  expect(retour("images.read", "images.write")).toContain('href="#/systemes"');
});
