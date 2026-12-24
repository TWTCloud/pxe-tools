import { expect, test } from "vitest";
import options from "../../contract/install-options.json";
import review from "../../contract/partition-review.json";
import { ErreurApi } from "../api/client.ts";
import type { OptionsInstallation, VerificationPartition } from "../api/types.ts";
import { ecrireRecette, partitionsDe } from "../modeles/recette.ts";
import { choixDebian, erreursDe, reglagesInitiaux, systemesDe, type Systeme } from "./installation.ts";
import { confirmationPartition, demandePartition, partirDe, refusPartitionnement, retourPartition } from "./partitionnement.ts";

const OPTIONS = options as OptionsInstallation;
const DEBIAN = systemesDe(OPTIONS)[0] as Extract<Systeme, { type: "debian" }>;
const DISQUES = { chemins: ["/dev/nvme0n1", "/dev/sda"], effacables: ["/dev/nvme0n1:DEMO-01", "/dev/sda:DEMO-02"], bios: true };
const MODELE = choixDebian(OPTIONS.debian.starting_models, DEBIAN.image, OPTIONS.debian.images)[0]!;

const reglages = { ...reglagesInitiaux("srv-demo", []), identifiant: "exploitant", secret: "phrase-de-compte-demo", secret2: "phrase-de-compte-demo" };

test("de_zero_l_exemple_prend_les_disques_de_l_appareil_et_son_demarrage", () => {
  const plan = partirDe(undefined, DISQUES);

  expect(plan.modeleId).toBe("");
  expect(plan.recette.disques.map((d) => d.chemin)).toEqual(["/dev/nvme0n1"]);
  expect(partitionsDe(plan.recette).map((p) => p.format)).toContain("biosgrub");
  expect(refusPartitionnement(plan.recette, DISQUES.chemins, "BIOS")).toEqual([]);
  expect(refusPartitionnement(plan.recette, DISQUES.chemins, "UEFI")).not.toEqual([]);
  expect(plan.effacements).toEqual({});
});

test("un_modele_apporte_sa_recette_et_propose_son_effacement", () => {
  const recette = partirDe(undefined, DISQUES).recette;
  const modele = { ...MODELE.modele, partition_plan: ecrireRecette(recette).partition_recipe, wipes: { sda: "full" } };
  const plan = partirDe(modele, DISQUES);

  expect(plan.recette).toEqual(recette);
  expect(plan.effacements).toEqual({ "/dev/sda:DEMO-02": "full" });
  expect(partirDe({ ...modele, wipes: { "*": "partial" } }, DISQUES).effacements).toEqual({
    "/dev/nvme0n1:DEMO-01": "partial",
    "/dev/sda:DEMO-02": "partial",
  });
});

test("la_verification_n_envoie_aucun_mot_de_passe", () => {
  const plan = { ...partirDe(undefined, DISQUES), effacements: { "/dev/sda:DEMO-02": "partial" as const } };
  const demande = demandePartition(DEBIAN, undefined, reglages, plan);

  expect(demande).toMatchObject({ preset: "", image: "1", admin_user_login: "exploitant", wipe_disk_0: "partial:/dev/sda:DEMO-02" });
  expect(Object.keys(demande).filter((champ) => champ.includes("password") || champ === "confirm")).toEqual([]);

  const verification = review as VerificationPartition;
  expect(confirmationPartition(demande, verification, reglages, false)).toMatchObject({
    review: verification.fingerprint, confirm: true, erase: "EFFACER", admin_user_password: "phrase-de-compte-demo",
  });
  expect(confirmationPartition(demande, { ...verification, erase: [] }, reglages, false)).not.toHaveProperty("erase");
});

test("sans_modele_le_compte_et_un_acces_sont_demandes", () => {
  const vides = reglagesInitiaux("srv-demo", []);
  const erreurs = erreursDe({ systeme: DEBIAN, modele: undefined, reglages: vides, manuel: true });

  expect(erreurs.identifiant).toBeDefined();
  expect(erreurs.secret).toBeDefined();
  expect(erreurs.modele).toBeUndefined();
  expect(erreursDe({ systeme: DEBIAN, modele: undefined, reglages, manuel: true })).toEqual({});
});

test("un_modele_sans_mot_de_passe_ni_cle_demande_le_mot_de_passe", () => {
  const sans = { ...MODELE, acces: false };
  const vides = reglagesInitiaux("srv-demo", []);

  expect(erreursDe({ systeme: DEBIAN, modele: sans, reglages: vides }).secret).toBeDefined();
  expect(erreursDe({ systeme: DEBIAN, modele: sans, reglages: { ...vides, cles: "ssh-ed25519 AAAA demo" } }).secret).toBeUndefined();
});

test("un_refus_ramene_a_l_etape_qui_le_corrige", () => {
  expect(retourPartition(new ErreurApi(422, "La recette dépasse la taille du disque.", "invalid_request", "partition_recipe")).etape).toBe("disque");
  expect(retourPartition(new ErreurApi(409, "Ce disque ne correspond plus à l’inventaire.", "refused")).etape).toBe("disque");
  expect(retourPartition(new ErreurApi(422, "Indiquez le nom d’hôte.", "invalid_request", "hostname")).etape).toBe("reglages");
});
