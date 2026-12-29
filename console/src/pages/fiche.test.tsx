import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import detail from "../../contract/device.json";
import historiqueContrat from "../../contract/device-history.json";
import type { DerniereOperation, FicheAppareil, HistoriqueAppareil, Moi, Permission } from "../api/types.ts";
import { disquesVisables, modeReparation } from "./actions.tsx";
import { suiviDe } from "./appareils.tsx";
import { VueFiche } from "./fiche.tsx";
import { nomCourt } from "./schema.tsx";

const FICHE = detail as FicheAppareil;
const HISTORIQUE = historiqueContrat as HistoriqueAppareil;
const DISQUE = FICHE.inventory!.disks[0]!;

const compte = (...permissions: Permission[]): Moi => ({
  id: 1, username: "exemple", admin: false, permissions, sections: ["devices"], version: null, source: "https://example.test/source", sign_in: { external: false },
});
const SUIVI = compte("devices.read", "activity.read", "devices.write");
const LECTEUR = compte("devices.read");

const calme: FicheAppareil = { ...FICHE, pending_request: null, presence: null };
const operation = (kind: DerniereOperation["kind"], outcome: DerniereOperation["outcome"]): DerniereOperation => ({ id: "21", kind, outcome, at: "2026-12-22T09:52:00Z" });
const rendre = (a: FicheAppareil, { moi = SUIVI, onglet = "", historique = HISTORIQUE as HistoriqueAppareil | undefined } = {}) =>
  renderToStaticMarkup(<VueFiche moi={moi} fiche={a} historique={historique} onglet={onglet} />);

test("un_echec_ne_nomme_l_operation_que_si_c_est_elle_qui_a_echoue", () => {
  const echec = (derniere: DerniereOperation | null): FicheAppareil => ({ ...calme, display_state: "echec", last_operation: derniere });

  expect(rendre(echec(operation("install", "failed")))).toContain("L’installation de Debian 13.7.0 a échoué");
  expect(rendre(echec(operation("wipe", "failed")))).toContain("L’effacement a échoué");
  // Sans le droit de lire l’activité, le moteur ne dit pas quelle opération a échoué.
  for (const derniere of [null, operation("install", "cancelled")]) {
    const page = rendre(echec(derniere));
    expect(page).toContain("La dernière opération a échoué");
    expect(page).not.toContain("L’installation de Debian");
    expect(suiviDe(echec(derniere))).toBeUndefined();
  }
});

test("la_derniere_operation_ne_nomme_pas_un_ancien_systeme", () => {
  const installe: FicheAppareil = { ...calme, display_state: "installe", planned_system: null, system: { family: "debian", version: "13.7.0", installed_at: null } };

  expect(rendre({ ...installe, last_operation: operation("install", "success") })).toContain("Installation de Debian 13.7.0");
  expect(rendre({ ...installe, last_operation: operation("install", "cancelled") })).not.toContain("Installation de Debian 13.7.0");
});

test("corriger_son_etat_demande_le_droit_de_modifier", () => {
  const inconnu: FicheAppareil = { ...calme, display_state: "inconnu" };
  const sansDroit: FicheAppareil = { ...inconnu, actions: { ...inconnu.actions, correct_status: null } };

  expect(rendre(inconnu)).toContain("Corriger son état");
  expect(rendre(sansDroit, { moi: compte("devices.read", "deployments.write") })).not.toContain("Corriger son état");
});

test("l_historique_non_lu_n_est_pas_un_disque_jamais_teste", () => {
  expect(rendre(calme, { onglet: "disques", historique: undefined })).not.toContain("Pas encore testé");
  // Le moteur range l’historique sous le numéro de série en majuscules ; le relevé garde sa casse.
  const minuscules: FicheAppareil = { ...calme, inventory: { ...calme.inventory!, disks: [{ ...DISQUE, serial: "demo-mmc-04" }] } };
  expect(rendre(minuscules, { onglet: "disques" })).toContain("Note B");
});

test("un_disque_sans_numero_de_serie_se_vise_par_son_wwid_ou_parce_qu_il_est_seul", () => {
  const avec = (...disks: (typeof DISQUE)[]): FicheAppareil => ({ ...calme, inventory: { ...calme.inventory!, disks } });
  const nu = { ...DISQUE, serial: null };
  const wwid = { ...nu, path: "/dev/sda", identity: { kind: "wwid" as const, value: "NAA.00112233445566778899AABBCCDDEEFF", status: "valid" as const } };
  const seul = { ...nu, path: "/dev/vda", size_bytes: 64e9, identity: { kind: "single" as const, value: "64000000000", status: "valid" as const } };
  const inconnu = { ...nu, path: "/dev/vdb", identity: { kind: "serial" as const, value: null, status: "missing" as const } };
  const double = { ...wwid, identity: { ...wwid.identity, status: "ambiguous" as const } };

  expect(disquesVisables(avec(wwid, inconnu, double)).map((d) => d.valeur)).toEqual(["/dev/sda:NAA.00112233445566778899AABBCCDDEEFF"]);
  expect(disquesVisables(avec(seul)).map((d) => d.valeur)).toEqual(["/dev/vda:64000000000"]);
  // La taille sert au moteur : à l’écran, elle passerait pour un numéro.
  const page = rendre(avec(seul), { onglet: "disques" });
  expect(page).not.toContain("64000000000");
  expect(page).toContain("se lisent dans l’activité");
});

test("une_demande_d_inventaire_non_transmise_est_dite", () => {
  const inventaire: FicheAppareil = { ...calme, display_state: "inventaire", pending_request: { kind: "rediscover", phase: "failed", job_id: null, cancellable: false } };

  expect(rendre(inventaire)).toContain("Elle n’a pas pu être transmise");
  expect(rendre({ ...inventaire, pending_request: { ...inventaire.pending_request!, phase: "sent" } })).toContain("TWT Deploy lit le matériel");
});

test("un_disque_dit_le_nom_court_du_systeme", () => {
  const systemes = [["debian", "13.7.0"], ["ubuntu", "24.04.4"], ["windows", "11"], ["rhel", "9.6"], ["proxmox", null]] as const;

  expect(systemes.map(([family, version]) => nomCourt({ family, version, installed_at: null })))
    .toEqual(["Debian 13", "Ubuntu 24.04", "Windows 11", "Red Hat 9", "Proxmox"]);
});

test("les_actions_suivent_les_droits_calcules_par_le_serveur", () => {
  const sans = Object.fromEntries(Object.keys(calme.actions).map((nom) => [nom, null])) as unknown as FicheAppareil["actions"];

  expect(rendre(calme)).toContain(">Actions<");
  expect(rendre({ ...calme, actions: sans })).not.toContain(">Actions<");
});

test("l_onglet_reglages_ne_propose_que_ce_que_le_compte_peut_faire", () => {
  const ecriture = rendre(calme, { onglet: "reglages" });
  expect(ecriture).toContain("Démarrage sur son disque");
  expect(ecriture).toContain("Supprimer l’appareil");
  expect(ecriture).toContain("Configuration automatique (Ansible)");
  expect(rendre({ ...calme, ansible: null }, { onglet: "reglages" })).not.toContain("Ansible");

  const sansSuppression = rendre({ ...calme, actions: { ...calme.actions, delete: null } }, { onglet: "reglages", moi: compte("devices.read", "deployments.write") });
  expect(sansSuppression).not.toContain("Démarrage sur son disque");
  expect(sansSuppression).not.toContain("Supprimer l’appareil");
});

test("la_fiche_dit_l_acces_prevu_et_les_systemes_reperes", () => {
  const page = rendre(calme, { moi: LECTEUR });
  expect(page).toContain("Accès de la configuration prévue");
  expect(page).toContain("Ils ne prouvent pas que le système en place les accepte.");
  expect(page).toContain("Clés SSH publiques (1)");
  expect(rendre({ ...calme, access: null })).not.toContain("Accès de la configuration prévue");
  expect(rendre(calme, { onglet: "reglages" })).toContain("Repéré au dernier inventaire : /dev/mmcblk0p1");
});

test("un_disque_note_D_propose_sa_reparation_a_qui_peut_effacer", () => {
  const note = (grade: "C" | "D"): HistoriqueAppareil => ({
    ...HISTORIQUE,
    disk_history: HISTORIQUE.disk_history.map((d) => ({ ...d, tests: d.tests.map((t) => ({ ...t, grade })) })),
  });
  const sansDroit: FicheAppareil = { ...calme, actions: { ...calme.actions, wipe: null } };

  expect(rendre(calme, { onglet: "disques", historique: note("D") })).toContain("Réparer…");
  expect(rendre(calme, { onglet: "disques", historique: note("C") })).not.toContain("Réparer…");
  expect(rendre(sansDroit, { onglet: "disques", historique: note("D") })).not.toContain("Réparer…");
  expect([true, false, null].map((rotational) => modeReparation({ rotational })))
    .toEqual(["badblocks_fixed_rw", "badblocks_quick_rw", "badblocks_quick_rw"]);
});

test("la_reservation_se_retire_quand_le_serveur_l_accorde", () => {
  const bouton = (remove_reservation: FicheAppareil["actions"]["remove_reservation"]) =>
    rendre({ ...calme, actions: { ...calme.actions, remove_reservation } }, { onglet: "reglages" }).match(/<button[^>]*><span class="contents">Retirer</)?.[0];

  expect(bouton({ allowed: true, reason: null })).not.toContain('disabled=""');
  expect(bouton({ allowed: false, reason: "Attendez la fin." })).toContain('disabled=""');
  expect(bouton(null)).toBeUndefined();
});

test("l_activite_mene_au_suivi_de_chaque_installation_a_qui_peut_le_lire", () => {
  const passee = HISTORIQUE.installations?.find((i) => i.action_id);
  const adresse = `/suivi?action=${passee!.action_id}`;
  expect(rendre(calme, { onglet: "activite" })).toContain(adresse);
  expect(rendre(calme, { onglet: "activite" })).toContain(`/activite?appareil=${calme.id}`);
  expect(rendre(calme, { onglet: "activite", moi: LECTEUR })).not.toContain(adresse);
});
