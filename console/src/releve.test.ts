import { afterEach, beforeEach, expect, test, vi } from "vitest";
import detail from "../contract/device.json";
import type { DisqueAppareil, FicheAppareil } from "./api/types.ts";
import { SANS_IDENTIFIANT, contenuDisque, disqueSysteme, identiteDite, lignesPartitions, memoire, resumeDisque, santeDisque, taille } from "./releve.ts";
import { dateListe, quand, quandExact } from "./temps.ts";

const INVENTAIRE = (detail as FicheAppareil).inventory!;
const DISQUE = INVENTAIRE.disks[0]!;
const avecSmart = (smart: Partial<DisqueAppareil["smart"]>): DisqueAppareil => ({ ...DISQUE, smart: { ...DISQUE.smart, ...smart } });

test("la_sante_se_deduit_des_compteurs", () => {
  expect(santeDisque(avecSmart({})).etat).toBe("bonne");
  expect(santeDisque(avecSmart({ reallocated: 12 })).etat).toBe("surveiller");
  expect(santeDisque(avecSmart({ pending: 1 })).etat).toBe("surveiller");
  expect(santeDisque(avecSmart({ verdict: "failed" })).etat).toBe("remplacer");
  expect(santeDisque(avecSmart({ verdict: null, reallocated: null, pending: null })).etat).toBe("inconnue");
});

test("la_taille_qui_tient_lieu_d_identite_ne_se_montre_pas", () => {
  const seul: DisqueAppareil = { ...DISQUE, path: "/dev/vda", identity: { kind: "single", value: "64000000000", status: "valid" } };

  expect(identiteDite({ path: "/dev/vda", serial: "64000000000" }, [seul])).toBe(SANS_IDENTIFIANT);
  expect(identiteDite({ path: DISQUE.path, serial: "DEMO-01" }, [DISQUE])).toBe("DEMO-01");
});

test("le_contenu_se_deduit_des_partitions", () => {
  const partition = (fstype: string, size_bytes: number, label: string | null = null) => ({ path: null, number: null, size_bytes, fstype, uuid: null, partuuid: null, label });
  const linux = { ...DISQUE, partitions: [partition("vfat", 538e6), partition("ext4", 503e9), partition("swap", 8e9)] };
  const donnees = { ...DISQUE, partitions: [partition("ext4", 4e12, "donnees")] };
  const vide = { ...DISQUE, partitions: [] };

  expect([linux, donnees, vide].map(disqueSysteme)).toEqual([true, false, false]);
  expect([linux, donnees, vide].map(contenuDisque)).toEqual(["Linux", "Fichiers Linux", null]);
  expect(lignesPartitions(linux).map((p) => `${p.contenu} ${p.taille}`)).toEqual(["Démarrage (EFI) 538 Mo", "Système Linux (ext4) 503 Go", "Mémoire d’échange 8 Go"]);
  expect(lignesPartitions(donnees)[0]?.contenu).toBe("Fichiers « donnees » (ext4)");
  expect(contenuDisque({ ...DISQUE, partitions: [], filesystem_status: "error" })).toBe("Non lu");
  // Des partitions vues mais pas lues ne sont pas des partitions vides.
  const illisible = { ...DISQUE, partitions: [{ ...partition("ext4", 8e9), fstype: null }], filesystem_status: "unavailable" as const };
  expect(contenuDisque(illisible)).toBe("Non lu");
  expect(lignesPartitions(illisible)[0]?.contenu).toBe("Contenu non lu");
});

test("le_nom_du_systeme_ne_se_dit_que_sur_un_appareil_installe", () => {
  const partition = (fstype: string, size_bytes: number) => ({ path: null, number: null, size_bytes, fstype, uuid: null, partuuid: null, label: null });
  const systeme = { ...DISQUE, partitions: [partition("vfat", 538e6), partition("ext4", 503e9)] };
  const donnees = { ...DISQUE, partitions: [partition("ext4", 4e12)] };

  expect(resumeDisque(systeme, [systeme, donnees], "Debian 13.8")).toEqual({ contenu: "Debian 13.8", systeme: true });
  // Pas installé : les partitions viennent peut-être d’un ancien système.
  expect(resumeDisque(systeme, [systeme, donnees], null)).toEqual({ contenu: "Linux", systeme: false });
  // Deux disques système : rien ne dit lequel porte celui que TWT Deploy a installé.
  expect(resumeDisque(systeme, [systeme, { ...systeme }], "Debian 13.8")).toEqual({ contenu: "Linux", systeme: true });
  expect(resumeDisque(donnees, [systeme, donnees], "Debian 13.8")).toEqual({ contenu: "Fichiers Linux", systeme: false });
});

test("les_tailles_se_lisent_en_go", () => {
  expect([taille(512_110_190_592), taille(4_000_787_030_016), taille(1_920_000_000_000), taille(64e9)]).toEqual(["512 Go", "4 To", "1,9 To", "64 Go"]);
  // Les barrettes disent ce qui est installé ; la mémoire vue par le noyau est un peu plus petite.
  expect(memoire({ memory_bytes: 16_000_000_000, memory_modules: INVENTAIRE.memory_modules })).toBe("16 Go");
  expect(memoire({ memory_bytes: 16_400_000_000, memory_modules: [] })).toBe("15 Go");
  expect(memoire({ memory_bytes: null, memory_modules: [] })).toBeUndefined();
});

beforeEach(() => void vi.useFakeTimers({ now: new Date(2026, 11, 22, 10, 14) }));
afterEach(() => void vi.useRealTimers());

test("les_dates_se_disent_simplement", () => {
  const a = (jour: number, heures: number, minutes: number) => new Date(2026, 11, jour, heures, minutes).getTime() / 1000;
  expect([quand(a(22, 10, 14)), quand(a(22, 10, 2)), quand(a(22, 8, 14)), quand(a(21, 17, 30)), quand(a(12, 10, 42))])
    .toEqual(["à l’instant", "il y a 12 min", "il y a 2 h", "hier à 17:30", "12 décembre"]);
  expect(quandExact(new Date(2026, 11, 22, 8, 14).toISOString())).toBe("aujourd’hui à 08:14");
  expect(quandExact(new Date(2026, 11, 12, 10, 42).toISOString())).toBe("12 décembre 2026 à 10:42");
});

test("une_liste_datee_ne_repete_pas_l_annee_en_cours", () => {
  const le = (annee: number, mois: number, jour: number) => new Date(annee, mois, jour, 11, 0).toISOString();
  expect([le(2026, 11, 22), le(2026, 10, 18), le(2025, 2, 3)].map(dateListe))
    .toEqual(["aujourd’hui à 11:00", "18 novembre à 11:00", "3 mars 2025 à 11:00"]);
});
