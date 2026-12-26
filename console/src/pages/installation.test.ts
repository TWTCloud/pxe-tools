import { expect, test } from "vitest";
import fiche from "../../contract/device.json";
import options from "../../contract/install-options.json";
import { ErreurApi, ErreurCoupure } from "../api/client.ts";
import type { FicheAppareil, OptionsInstallation } from "../api/types.ts";
import { apresRefus, demandeDe, disquesDe, erreursDe, libelleReseau, modeleRetenu, modelesDe, reglagesInitiaux, systemesDe, type Choix } from "./installation.ts";

const OPTIONS = options as OptionsInstallation;
const DISQUE = (fiche as FicheAppareil).inventory!.disks[0]!;
const DEBIAN = systemesDe(OPTIONS)[0]!;

const choix = (reglages: Partial<Choix["reglages"]> = {}): Choix => ({
  systeme: DEBIAN,
  modele: modeleRetenu(DEBIAN, modelesDe(DEBIAN, OPTIONS), ""),
  reglages: { ...reglagesInitiaux("srv-demo", []), ...reglages },
});

test("revient_au_disque_sur_409", () => {
  expect(apresRefus(new ErreurApi(409, "Ce disque ne correspond plus à l’inventaire.", "refused", "disk")).etape).toBe("disque");
  expect(apresRefus(new ErreurApi(422, "Indiquez le nom d’hôte.", "invalid_request", "hostname")).etape).toBe("reglages");
  // Sans réponse, rien ne dit que la demande a été refusée : on reste sur la vérification.
  expect(apresRefus(new ErreurCoupure()).etape).toBe("verification");
});

test("programmer_ne_demande_ni_redemarrage_ni_reseau_par_defaut", () => {
  const demande = demandeDe(choix({ root: "motdepasse-de-test", root2: "motdepasse-de-test" }), "/dev/sda:DEMO-01", { enTest: false, redemarrer: false });

  expect(demande).toEqual({ systeme: "debian", corps: { hostname: "srv-demo", disk: "/dev/sda:DEMO-01", image: "1", preset: "1", confirm: true } });
});

test("seule_l_adresse_fixe_envoie_ses_champs", () => {
  const demande = demandeDe(choix({ reseau: "static", ip: "192.0.2.80", passerelle: "192.0.2.1" }), "d", { enTest: false, redemarrer: false });

  expect(demande.corps).toMatchObject({ network_mode: "static", static_ip: "192.0.2.80", static_cidr: "24" });
  expect(erreursDe(choix({ reseau: "static", ip: "300.0.0.1" })).ip).toBeDefined();
  expect(erreursDe(choix()).ip).toBeUndefined();
});

test("la_verification_n_annonce_pas_une_adresse_fixe_que_le_moteur_n_applique_pas", () => {
  expect(libelleReseau(choix({ reseau: "static", ip: "192.0.2.80" }))).toContain("DHCP au premier démarrage");
  expect(libelleReseau(choix())).toContain("DHCP au premier démarrage");
  expect(libelleReseau(choix({ reseau: "dhcp" }))).toBe("Automatique (DHCP)");
});

test("un_disque_que_le_moteur_ne_vise_pas_est_refuse", () => {
  const autre = { ...DISQUE, path: "/dev/sdz" };
  const [propose, inconnu] = disquesDe([{ ...DISQUE, path: "/dev/sda" }, autre], OPTIONS, DEBIAN);

  expect(propose).toMatchObject({ valeur: "/dev/sda:DEMO-01" });
  expect(propose!.refus).toBeUndefined();
  expect(inconnu!.refus).toContain("identité");
  expect(disquesDe([{ ...DISQUE, path: "/dev/sda" }], { ...OPTIONS, tested_disks: [] }, DEBIAN)[0]!.refus).toContain("test");
});

test("un_modele_sans_image_de_sa_version_se_remplace_avec_accord", () => {
  const modeles = { ...OPTIONS.debian.models[0]!, id: "9", series: "bookworm" };
  const remplace = modelesDe(DEBIAN, { ...OPTIONS, debian: { ...OPTIONS.debian, models: [modeles] } });

  expect(remplace).toMatchObject([{ id: "9", remplace: "bookworm" }]);
  expect(erreursDe({ ...choix(), modele: remplace[0] }).autreImage).toBeDefined();
});
