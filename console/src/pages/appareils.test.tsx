import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import detail from "../../contract/device.json";
import historique from "../../contract/device-history.json";
import parc from "../../contract/devices.json";
import { ErreurApi } from "../api/client.ts";
import type { FicheAppareil, HistoriqueAppareil, ListeAppareils, Moi, Permission, Section } from "../api/types.ts";
import { rubriques } from "../droits.ts";
import { VueAppareils, entreesLigne, requeteDe, type Vue } from "./appareils.tsx";
import { VueFiche } from "./fiche.tsx";

const LISTE = parc as ListeAppareils;
const FICHE = detail as FicheAppareil;
const HISTORIQUE = historique as HistoriqueAppareil;
const [INSTALLE, PRET] = LISTE.devices as [ListeAppareils["devices"][number], ListeAppareils["devices"][number]];

const compte = (admin: boolean, permissions: Permission[], sections: Section[]): Moi => ({
  id: 1, username: "exemple", admin, permissions, sections, version: null, source: "https://example.test/source", sign_in: { external: false },
});
const ADMINISTRATEUR = compte(true, ["devices.read", "devices.write", "devices.delete", "devices.power", "deployments.write", "activity.read", "presets.read", "images.read"], ["overview", "devices", "activity", "images", "presets", "settings", "accounts", "profile"]);
const LECTEUR = compte(false, ["devices.read"], ["devices", "profile"]);

const VUE: Vue = { texte: "", filtre: "tous", tri: "etat", page: 1, parPage: 25 };
const rien = () => {};
const liste = (moi: Moi, lecture: { donnees?: ListeAppareils; erreur?: Error } = { donnees: LISTE }) =>
  renderToStaticMarkup(<VueAppareils moi={moi} donnees={lecture.donnees} erreur={lecture.erreur} vue={VUE} changer={rien} aide={rien} actualiser={rien} />);
/** La fiche d’un appareil installé, sans demande ni opération en cours. */
const installee: FicheAppareil = { ...FICHE, ...INSTALLE, presence: null, pending_request: null, planned_system: null };
const fiche = (moi: Moi, onglet = "", appareil: FicheAppareil = installee) =>
  renderToStaticMarkup(<VueFiche moi={moi} fiche={appareil} historique={HISTORIQUE} onglet={onglet} />);

test("masque_ce_que_le_compte_ne_peut_pas_faire", () => {
  // La liste
  expect(liste(ADMINISTRATEUR)).toContain("Ajouter un appareil");
  expect(liste(ADMINISTRATEUR)).toContain("/installer");
  expect(liste(LECTEUR)).not.toContain("Ajouter un appareil");
  expect(liste(LECTEUR)).not.toContain("/installer");
  expect(entreesLigne(PRET, ADMINISTRATEUR).map((e) => e.titre)).toEqual(["Voir la fiche", "Installer un système"]);
  expect(entreesLigne(PRET, LECTEUR).map((e) => e.titre)).toEqual(["Voir la fiche"]);

  // La fiche
  for (const present of ["Installer un système", ">Réglages<", ">Activité<", "Dernière opération"]) expect(fiche(ADMINISTRATEUR)).toContain(present);
  for (const absent of ["Installer un système", "/installer", ">Réglages<", ">Activité<", "Dernière opération"]) expect(fiche(LECTEUR)).not.toContain(absent);
  expect(fiche(ADMINISTRATEUR, "materiel")).toContain("Télécharger le relevé complet");
  expect(fiche(LECTEUR, "materiel")).not.toContain("Télécharger le relevé complet");

  // Le menu latéral
  expect(rubriques(LECTEUR)).toEqual({ accueil: false, appareils: true, applications: false, activite: false, images: false, modeles: false, reglages: false });
  expect(Object.values(rubriques({ ...ADMINISTRATEUR, permissions: [...ADMINISTRATEUR.permissions, "applications.read"] }))).not.toContain(false);
});

test("un_refus_du_serveur_est_explique", () => {
  const phrase = "Votre compte ne dispose pas du droit nécessaire.";
  expect(liste(LECTEUR, { erreur: new ErreurApi(403, phrase) })).toContain(phrase);
});

test("les_filtres_de_la_liste_parlent_le_contrat_du_moteur", () => {
  expect(requeteDe(VUE)).toEqual({ sort: "state", page: 1, per_page: 25 });
  expect(requeteDe({ texte: " lab ", filtre: "traiter", tri: "nom", page: 3, parPage: 50 })).toEqual({ q: "lab", group: "attention", sort: "name", page: 3, per_page: 50 });
  expect(requeteDe({ ...VUE, filtre: "e:pret", tri: "recent" })).toEqual({ state: "pret", sort: "recent", page: 1, per_page: 25 });
});

test("le_numero_est_affiche_jamais_seul", () => {
  expect(liste(ADMINISTRATEUR)).toContain(`#${INSTALLE.number}<`);
  expect(fiche(ADMINISTRATEUR)).toContain(`Appareil ${installee.number}`);
  expect(requeteDe({ ...VUE, tri: "vu" })).toEqual({ sort: "seen", page: 1, per_page: 25 });
});

test("identifier_n_est_propose_qu_en_decouverte", () => {
  const actions = (allowed: boolean) => ({ ...installee, actions: { ...installee.actions, identify: { allowed, reason: null } } });
  expect(fiche(ADMINISTRATEUR, "", actions(true))).toContain("Identifier");
  expect(fiche(ADMINISTRATEUR, "", actions(false))).not.toContain("Identifier");
  expect(fiche(LECTEUR, "", { ...installee, actions: { ...installee.actions, identify: null } })).not.toContain("Identifier");
});
