import { expect, test } from "vitest";
import { demande, erreursDuReseau, prisesRetenues, saisieInitiale, type Saisie } from "./reseau.ts";
import type { Interface } from "./serveur.ts";

const eth0: Interface = { interface: "eth0", address: "192.0.2.10", subnet: "192.0.2.0/24", fixed: true };
const eth1: Interface = { interface: "eth1", address: "198.51.100.10", subnet: "198.51.100.0/24", fixed: false };
const DEPART = saisieInitiale({ network: null, interfaces: [eth0] });
const serveur: Saisie = { ...DEPART, role: "server", premiere: "192.0.2.100", derniere: "192.0.2.200", passerelle: "192.0.2.1", dns: "192.0.2.1  192.0.2.2", accord: true };

test("la_box_garde_ses_reglages_par_defaut", () => {
  expect(DEPART.role).toBe("proxy");
  expect(erreursDuReseau(DEPART, [eth0])).toEqual({});
  expect(demande(DEPART, [eth0])).toEqual({ role: "proxy", networks: ["eth0|192.0.2.10"], clients: "", announcements: "" });
});

test("une_seule_prise_n_est_pas_a_choisir_plusieurs_oui", () => {
  expect(prisesRetenues([], [eth0])).toEqual([eth0]);
  expect(prisesRetenues([], [eth0, eth1])).toEqual([]);
  expect(prisesRetenues(["eth1|198.51.100.10", "eth2|203.0.113.10"], [eth0, eth1])).toEqual([eth1]);
  expect(erreursDuReseau(DEPART, []).prises).toBe("Choisissez au moins une prise.");
  expect(erreursDuReseau(serveur, [eth0, eth1]).prises).toMatch(/^Une seule prise/);
});

test("la_plage_se_verifie_avant_l_envoi", () => {
  expect(erreursDuReseau(serveur, [eth0])).toEqual({});
  expect(erreursDuReseau({ ...serveur, derniere: "192.0.2.20" }, [eth0])).toEqual({ derniere: "Elle doit venir après la première." });
  expect(erreursDuReseau({ ...serveur, premiere: "192.0.2.300", passerelle: "routeur", dns: "1.1.1.1 8.8.8.8 9.9.9.9 192.0.2.1", accord: false }, [eth0])).toEqual({
    premiere: "Exemple : 192.0.2.100", passerelle: "Exemple : 192.0.2.1, ou rien.", dns: "Trois serveurs au plus.", accord: "Confirmez pour continuer.",
  });
  expect(demande(serveur, [eth0]).dhcp).toEqual({ first: "192.0.2.100", last: "192.0.2.200", gateway: "192.0.2.1", dns: "192.0.2.1 192.0.2.2", confirm: true });
});

test("une_limite_masquee_ne_part_pas", () => {
  const limitee = { ...DEPART, acceptees: "192.0.2.0/25", annonces: "192.0.2.0/26" };
  expect(demande(limitee, [eth0])).toMatchObject({ clients: "192.0.2.0/25", announcements: "192.0.2.0/26" });
  expect(demande({ ...limitee, role: "external" }, [eth0])).toMatchObject({ clients: "192.0.2.0/25", announcements: "" });
  expect(demande(limitee, [eth0, eth1])).toMatchObject({ clients: "", announcements: "" });
  expect(erreursDuReseau({ ...limitee, acceptees: "tout" }, [eth0]).acceptees).toBe("Exemple : 192.0.2.0/25");
});

test("les_reponses_gardees_reviennent_sauf_l_accord", () => {
  const reprise = saisieInitiale({ interfaces: [eth0], network: { role: "server", networks: ["eth0|192.0.2.10"], clients: "", announcements: "", dhcp: { first: "192.0.2.100", last: "192.0.2.200", gateway: null, dns: "" } } });
  expect(reprise).toMatchObject({ role: "server", premiere: "192.0.2.100", passerelle: "", accord: false });
});
