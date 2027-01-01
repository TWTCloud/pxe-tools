import { expect, test } from "vitest";
import options from "../../contract/install-options.json";
import review from "../../contract/partition-review.json";
import { ErreurApi } from "../api/client.ts";
import type { OptionsInstallation, VerificationPartition } from "../api/types.ts";
import { ecrireRecette, partitionsDe } from "../modeles/recette.ts";
import { choixDebian, erreursDe, reglagesInitiaux, systemesDe, type Systeme } from "./installation.ts";
import { changerRecette, choisirDisque, confirmationPartition, demandePartition, exemples, partirDe, refusPartitionnement, retourPartition } from "./partitionnement.ts";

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

test("le_disque_choisi_pour_la_recette_emporte_son_effacement", () => {
  const deux = partirDe(undefined, { ...DISQUES, chemins: ["/dev/sdb"] }).recette;
  const modele = { ...MODELE.modele, partition_plan: ecrireRecette(deux).partition_recipe, wipes: { "/dev/sdb": "full" } };
  const plan = partirDe(modele, DISQUES);
  // Le chemin du modèle manque à l’appareil : rien n’est encore proposé.
  expect(plan.effacements).toEqual({});

  const pose = choisirDisque(plan, 0, "/dev/sda", DISQUES.effacables, modele.wipes, "/dev/sdb");
  expect(pose.recette.disques.map((d) => d.chemin)).toEqual(["/dev/sda"]);
  expect(pose.effacements).toEqual({ "/dev/sda:DEMO-02": "full" });
  expect(choisirDisque(pose, 0, "/dev/nvme0n1", DISQUES.effacables, modele.wipes, "/dev/sdb").effacements).toEqual({ "/dev/nvme0n1:DEMO-01": "full" });
});

test("un_disque_deja_pris_echange_sa_place_et_son_effacement", () => {
  const [a] = partirDe(undefined, DISQUES).recette.disques;
  const plan = {
    modeleId: "1",
    autreImage: false,
    recette: { grappes: [], groupes: [], disques: [{ ...a!, chemin: "/dev/sda" }, { ...a!, chemin: "/dev/nvme0n1" }] },
    effacements: { "/dev/sda:DEMO-02": "full" as const },
  };

  const echange = choisirDisque(plan, 0, "/dev/nvme0n1", DISQUES.effacables, null, "/dev/sda");

  expect(echange.recette.disques.map((d) => d.chemin)).toEqual(["/dev/nvme0n1", "/dev/sda"]);
  expect(echange.effacements).toEqual({ "/dev/nvme0n1:DEMO-01": "full" });
});

test("un_disque_deplace_perd_son_effacement_et_n_est_plus_envoye", () => {
  const { recette } = partirDe(undefined, DISQUES);
  const sur = (chemin: string) => ({ ...recette, disques: [{ ...recette.disques[0]!, chemin }] });
  const modele = { ...MODELE.modele, partition_plan: ecrireRecette(sur("/dev/sda")).partition_recipe, wipes: { sda: "partial" } };

  const propose = partirDe(modele, DISQUES);
  expect(propose.effacements).toEqual({ "/dev/sda:DEMO-02": "partial" });
  const plan = changerRecette(propose, sur("/dev/nvme0n1"));
  const demande = demandePartition(DEBIAN, undefined, reglages, plan);

  expect(plan.effacements).toEqual({});
  expect(Object.keys(demande).filter((champ) => champ.startsWith("wipe_disk_"))).toEqual([]);
  expect(demande.partition_recipe).not.toContain("/dev/sda");
});

test("seul_le_disque_qui_quitte_la_recette_perd_son_effacement", () => {
  const { recette } = partirDe(undefined, DISQUES);
  const disque = (chemin: string) => ({ ...recette.disques[0]!, chemin });
  const effacements = { "/dev/nvme0n1:DEMO-01": "full" as const, "/dev/sda:DEMO-02": "partial" as const };
  const plan = { ...partirDe(undefined, DISQUES), effacements };
  const deux = changerRecette(plan, { ...recette, disques: [disque("/dev/nvme0n1"), disque("/dev/sda")] });

  expect(deux.effacements).toEqual(effacements);
  expect(changerRecette(deux, { ...recette, disques: [disque("/dev/sda")] }).effacements).toEqual({ "/dev/sda:DEMO-02": "partial" });
  // /dev/sda n’a jamais été dans la recette : son effacement, choisi à part, reste.
  expect(changerRecette(plan, recette).effacements).toEqual(effacements);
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

test("le_reseau_carte_par_carte_part_sous_les_noms_du_moteur", () => {
  const plan = partirDe(undefined, DISQUES);
  const saisie = { ...reglages, parCarte: true, cartes: { network_primary: "020000000008", net_020000000008_mode: "dhcp", net_020000000008_vlan: "20" } };

  expect(demandePartition(DEBIAN, undefined, saisie, plan)).toMatchObject({ network_scope: "cards", ...saisie.cartes });
  // Revenu au réseau du modèle, rien des cartes ne part.
  const sans = demandePartition(DEBIAN, undefined, { ...saisie, parCarte: false }, plan);
  expect(sans).not.toHaveProperty("network_scope");
  expect(sans).not.toHaveProperty("net_020000000008_vlan");
});

test("un_refus_ramene_a_l_etape_qui_le_corrige", () => {
  expect(retourPartition(new ErreurApi(422, "La recette dépasse la taille du disque.", "invalid_request", "partition_recipe")).etape).toBe("disque");
  expect(retourPartition(new ErreurApi(409, "Ce disque ne correspond plus à l’inventaire.", "refused")).etape).toBe("disque");
  expect(retourPartition(new ErreurApi(422, "Indiquez le nom d’hôte.", "invalid_request", "hostname")).etape).toBe("reglages");
});

test("Kickstart commence par LVM en XFS et propose les miroirs avec deux disques", () => {
  const { chemins } = DISQUES;
  const [lvm, simple, raid, raidLvm] = exemples(chemins, false, true);
  expect(lvm!.recette.groupes[0]!.volumes.find((v) => v.montage === "/")?.format).toBe("xfs");
  expect(simple!.recette.groupes).toEqual([]);
  expect(raid!.recette.grappes.map((g) => [g.niveau, g.lvm])).toEqual([[1, false]]);
  expect(raidLvm!.recette.grappes.map((g) => [g.niveau, g.lvm])).toEqual([[1, false], [1, true]]);
  for (const { recette } of [lvm!, simple!, raid!, raidLvm!]) {
    expect(refusPartitionnement(recette, chemins, "UEFI", true)).toEqual([]);
    expect(refusPartitionnement(recette, chemins, "BIOS", true)).toContain("Utilisez le mode UEFI, avec une partition EFI sur chaque disque.");
  }
  expect(exemples(chemins.slice(0, 1), false, true)).toHaveLength(2);
});

test("la vérification Kickstart envoie ses réglages et la confirmation ajoute le mot de passe", () => {
  const systeme = { cle: "rocky", type: "linux", famille: "rocky", nom: "Rocky Linux 9",
    image: { id: "rocky-9", family: "rocky", version: "9", supports_ansible: true } } as const;
  const plan = partirDe(undefined, { ...DISQUES, bios: false, kickstart: true });
  const saisie = { ...reglages, compte: "technique", langue: "fr_FR.UTF-8", ansible: "off" as const, motDePasse: "phrase-de-demo", motDePasse2: "phrase-de-demo" };
  const demande = demandePartition(systeme, undefined, saisie, plan);
  expect(demande).toMatchObject({ system: "rocky", image: "rocky-9", login: "technique", locale: "fr_FR.UTF-8", ansible_mode: "off" });
  for (const champ of ["password", "admin_user_login", "domain", "confirm"]) expect(demande).not.toHaveProperty(champ);
  const confirmation = confirmationPartition(demande, { ...(review as VerificationPartition), erase: [], password_required: true }, saisie, false);
  expect(confirmation).toMatchObject({ confirm: true, password: "phrase-de-demo", password_confirm: "phrase-de-demo" });
  expect(confirmation).not.toHaveProperty("admin_user_password");
});
