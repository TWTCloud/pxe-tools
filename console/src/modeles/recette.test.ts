import { expect, test } from "vitest";
import { DEPARTS, appliquerCarte, bilans, carteReseau, ecrireRecette, ecrireReseau, exemples, lirePlan, lireRecette, lireReseau, refusCartes, refusInstallation, refusRecette } from "./recette.ts";

test("une_recette_relue_reste_la_meme", () => {
  for (const { recette } of Object.values(DEPARTS)) {
    const texte = ecrireRecette(recette);
    expect(lireRecette(texte.partition_recipe, texte.disk_constraints, texte.wipe_plan)).toEqual(recette);
    expect(refusRecette(recette)).toEqual([]);
  }
});

test("une_carte_designee_par_son_rang_le_reste", () => {
  const plan = { primary: 0, interfaces: [{ index: 0, match_by: "index", mode: "dhcp" }] };
  const { cartes, principale } = lireReseau(JSON.stringify(plan));
  expect(lirePlan(ecrireReseau(cartes, principale))).toEqual(plan);
});

test("un_texte_qui_n_est_pas_un_objet_est_refuse", () => {
  expect(() => lirePlan("[1]")).toThrow();
  expect(lirePlan("  ")).toBeNull();
});

test("les_exemples_prennent_les_disques_connus_et_leur_demarrage", () => {
  const sur = exemples(["/dev/nvme0n1"], true);

  expect(sur.map((e) => e.recette.disques.map((d) => d.chemin))).toEqual([["/dev/nvme0n1"], ["/dev/nvme0n1"]]);
  expect(sur[0]!.recette.disques[0]!.partitions[0]).toMatchObject({ format: "biosgrub", taille: 1 });
  expect(exemples(["/dev/sda", "/dev/sdb"], false)).toHaveLength(Object.keys(DEPARTS).length);
});

test("la_place_restante_se_suit_du_disque_au_volume_reuni", () => {
  const lvm = DEPARTS.lvm!.recette;

  const { disques, groupes } = bilans(lvm, { "/dev/sda": 64_000 });
  // 64 000 − 2 de marge − 512 d’EFI − 1 000 de /boot, puis 40 000 et 4 000 de volumes.
  expect(disques).toEqual([{ texte: "Disque de 64 Go : 62,5 Go pour l’espace restant.", depasse: false }]);
  expect(groupes).toEqual([{ texte: "18,5 Go libres sur 62,5 Go.", depasse: false }]);

  const petit = bilans(lvm, { "/dev/sda": 1_000 });
  expect(petit.disques[0]).toMatchObject({ depasse: true });
  expect(petit.groupes[0]).toMatchObject({ depasse: true });
  expect(bilans(lvm, {})).toEqual({ disques: [null], grappes: [], groupes: [null] });
});

test("une_grappe_donne_sa_capacite_utile", () => {
  const part = DEPARTS.simple!.recette.disques[0]!.partitions[3]!;
  const disque = (chemin: string, id: string) => ({ chemin, effacement: "aucun" as const, serie: "", partitions: [{ ...part, id, format: "raid-member" as const, montage: "" }] });
  const recette = { groupes: [], disques: [disque("/dev/sda", "a"), disque("/dev/sdb", "b")], grappes: [{ nom: "md0", niveau: 1, membres: ["a", "b"], secours: [], lvm: false }] };

  expect(bilans(recette, { "/dev/sda": 2_001, "/dev/sdb": 1_001 }).grappes).toEqual([{ texte: "Capacité utile estimée : 1 Go.", depasse: false }]);
  expect(bilans({ ...recette, grappes: [{ ...recette.grappes[0]!, niveau: 5 }] }, {}).grappes[0]).toMatchObject({ depasse: true });
});

test("un_miroir_raid_n_est_pas_annonce_comme_non_installable", () => {
  const part = DEPARTS.simple!.recette.disques[0]!.partitions[3]!;
  const disque = (chemin: string, id: string) => ({ chemin, effacement: "aucun" as const, serie: "", partitions: [{ ...part, id, format: "raid-member" as const, montage: "" }] });

  expect(refusInstallation({ groupes: [], disques: [disque("/dev/sda", "a"), disque("/dev/sdb", "b")], grappes: [{ nom: "md0", niveau: 1, membres: ["a", "b"], secours: [], lvm: false }] })).toEqual([]);
});

// La recette de `a_saved_raid1_recipe_produces_its_preseed` (server/src/preseed/partition.rs).
const miroir = {
  target_disks: ["/dev/sda", "/dev/sdb"],
  disks: ["a", "b"].map((d) => ({ path: `/dev/sd${d}`, partitions: [{ id: `${d}1`, fs: "biosgrub", size_mb: 1 }, { id: `${d}2`, fs: "raid-member", fill: true }] })),
  raid_arrays: [{ name: "md0", level: 1, members: ["a2", "b2"], is_pv: false }],
};

test("le_miroir_bios_que_le_moteur_installe_s_enregistre", () => {
  const recette = lireRecette(JSON.stringify(miroir), "", "")!;

  expect(refusRecette(recette, ["/dev/sda", "/dev/sdb"])).toEqual([]);
  expect(refusInstallation(recette)).toEqual([]);
});

type Partition = { id: string; fs: string; size_mb?: number; fill?: boolean; mount?: string; mount_options?: string[] };
const EFI = { fs: "efi", mount: "/boot/efi", size_mb: 512 };
/** Le miroir, avec sur chaque disque les partitions de `partitions`. */
const miroirAvec = (partitions: (d: string) => Partition[]) =>
  lireRecette(JSON.stringify({ ...miroir, disks: ["a", "b"].map((d) => ({ path: `/dev/sd${d}`, partitions: partitions(d) })) }), "", "")!;
const membre = (d: string): Partition => ({ id: `${d}2`, fs: "raid-member", fill: true });

// Les cas de `each_disk_of_a_uefi_array_gets_an_efi_partition_without_mount_point`.
test("le_miroir_uefi_que_le_moteur_installe_s_enregistre", () => {
  const simple = miroirAvec((d) => [{ id: `${d}1`, ...EFI }, membre(d)]);
  const lvm = lireRecette(JSON.stringify({
    ...miroir,
    disks: ["a", "b"].map((d) => ({ path: `/dev/sd${d}`, partitions: [{ id: `${d}1`, ...EFI }, { id: `${d}2`, fs: "raid-member", size_mb: 768 }, { id: `${d}3`, fs: "raid-member", fill: true }] })),
    raid_arrays: [{ name: "md0", level: 1, members: ["a2", "b2"], is_pv: false }, { name: "md1", level: 1, members: ["a3", "b3"], is_pv: true }],
    vgs: [{ name: "vg0", pvs: ["md1"] }],
    logical_volumes: [{ vg: "vg0", name: "root", fs: "ext4", mount: "/", fill: true }],
  }), "", "")!;

  for (const recette of [simple, lvm]) {
    expect(refusRecette(recette, ["/dev/sda", "/dev/sdb"])).toEqual([]);
    expect(refusInstallation(recette)).toEqual([]);
  }
});

// Les cas de `saving_refuses_a_uefi_array_that_would_not_boot_from_every_disk`, et les réglages que le générateur refuse.
test("un_miroir_qui_ne_demarrerait_pas_de_chaque_disque_reste_refuse", () => {
  const debut = "Avec RAID, chaque disque commence par une partition de démarrage, UEFI (EFI) ou BIOS.";

  expect(refusRecette(miroirAvec((d) => [membre(d)]))).toEqual([debut]);
  expect(refusRecette(miroirAvec((d) => [membre(d), { id: `${d}1`, ...EFI }]))).toEqual([debut]);
  expect(refusRecette(miroirAvec((d) => [d === "a" ? { id: "a1", ...EFI } : { id: "b1", fs: "biosgrub", size_mb: 1 }, membre(d)]))).toEqual(["Avec RAID, partitionnez tous les disques à l’identique."]);
  expect(refusRecette(miroirAvec((d) => [{ id: `${d}1`, ...EFI }, { id: `${d}9`, ...EFI }, membre(d)]))).toEqual(["Avec RAID, une seule partition de démarrage par disque."]);
  expect(refusRecette(miroirAvec((d) => [{ id: `${d}1`, ...EFI, mount_options: ["noatime"] }, membre(d)]))).toEqual(["Avec RAID, la partition de démarrage UEFI se monte sur /boot/efi, sans option."]);
});

const FIXE = { mode: "static" as const, ip: "192.0.2.40", dns: "192.0.2.1" };

// `validated_static_address` du serveur : seule la carte qui porte la route par défaut a besoin d’une passerelle.
test("une_carte_secondaire_se_passe_de_passerelle", () => {
  const cartes = [carteReseau({ mac: "02:00:00:00:00:01" }), carteReseau({ ...FIXE, mac: "02:00:00:00:00:02" })];

  expect(refusCartes(cartes, 0)).toEqual([]);
  expect(refusCartes(cartes, 1)).toEqual(["02:00:00:00:00:02 : adresse fixe incomplète."]);
  expect(refusCartes([cartes[0]!, { ...cartes[1]!, passerelle: "198.51.100.1" }], 0)).toEqual(["02:00:00:00:00:02 : adresse fixe incomplète."]);
});

test("la_carte_qui_porte_l_adresse_du_groupe_principal_garde_sa_passerelle", () => {
  const cartes = [carteReseau({ mac: "02:00:00:00:00:01", groupe: "bond0" }), carteReseau({ ...FIXE, mac: "02:00:00:00:00:02", groupe: "bond0", porteuse: true })];

  expect(refusCartes(cartes, 0)).toEqual(["02:00:00:00:00:02 : adresse fixe incomplète."]);
  expect(refusCartes([cartes[0]!, { ...cartes[1]!, passerelle: "192.0.2.1" }], 0)).toEqual([]);
});

const DEMARRAGE = "02:00:00:00:00:01";
const AUTRE = "02:00:00:00:00:02";
const deuxCartes = [carteReseau({ mac: DEMARRAGE }), carteReseau({ mac: AUTRE, vlan: "30" })];

// `network` du serveur : le VLAN n’est refusé à la carte principale que si c’est, ou si ce peut être, celle du démarrage PXE.
test("la_carte_principale_porte_un_vlan_quand_ce_n_est_pas_celle_du_demarrage", () => {
  expect(refusCartes(deuxCartes, 1, DEMARRAGE)).toEqual([]);
  // Sans le droit de lire l’inventaire, l’écran ne sait pas : le serveur juge.
  expect(refusCartes(deuxCartes, 1, undefined)).toEqual([]);
});

test("un_vlan_sur_la_carte_de_demarrage_principale_reste_refuse", () => {
  const refus = "la carte de démarrage PXE ne porte pas de réseau virtuel (VLAN) quand elle est la carte principale.";

  expect(refusCartes(deuxCartes, 1, AUTRE)).toEqual([`${AUTRE} : ${refus}`]);
  for (const demarrage of [DEMARRAGE, undefined]) expect(refusCartes([carteReseau({ vlan: "30" })], 0, demarrage)).toEqual([`Carte 1 : ${refus}`]);
  expect(refusCartes(deuxCartes, 1, null)).toEqual([`${AUTRE} : pour un réseau virtuel (VLAN) sur la carte principale, choisissez un appareil de référence dont la carte de démarrage PXE est connue.`]);
  // La carte de démarrage peut en porter un tant qu’une autre est la principale.
  expect(refusCartes([carteReseau({ mac: DEMARRAGE, vlan: "20" }), carteReseau({ mac: AUTRE })], 1, DEMARRAGE)).toEqual([]);
});

test("un_vlan_hors_plage_ou_sur_une_carte_reunie_reste_refuse", () => {
  expect(refusCartes([deuxCartes[0]!, { ...deuxCartes[1]!, vlan: "4095" }], 1, DEMARRAGE)).toEqual([`${AUTRE} : le numéro de VLAN va de 1 à 4094.`]);
  const reunies = [carteReseau({ mac: DEMARRAGE, groupe: "bond0", porteuse: true }), carteReseau({ mac: AUTRE, groupe: "bond0", vlan: "30" })];
  expect(refusCartes(reunies, 0, DEMARRAGE)).toEqual([`${AUTRE} : une carte réunie ne porte pas de réseau virtuel (VLAN).`]);
});

test("appliquer_la_fenetre_garde_le_vlan_sauf_sur_une_carte_reunie", () => {
  expect(appliquerCarte(deuxCartes[1]!).vlan).toBe("30");
  expect(appliquerCarte({ ...deuxCartes[1]!, groupe: "bond0" }).vlan).toBe("");
});
