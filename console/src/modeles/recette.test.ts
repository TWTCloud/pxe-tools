import { expect, test } from "vitest";
import { DEPARTS, bilans, ecrireRecette, ecrireReseau, exemples, lirePlan, lireRecette, lireReseau, refusInstallation, refusRecette } from "./recette.ts";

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

test("un_miroir_sans_demarrage_bios_reste_refuse", () => {
  const recette = lireRecette(JSON.stringify({ ...miroir, disks: miroir.disks.map((d) => ({ ...d, partitions: d.partitions.slice(1) })) }), "", "")!;

  expect(refusRecette(recette)).toEqual(["Avec RAID, chaque disque commence par une partition de démarrage BIOS."]);
});
