import { expect, test } from "vitest";
import fiche from "../../contract/device.json";
import options from "../../contract/install-options.json";
import { ErreurApi, ErreurCoupure } from "../api/client.ts";
import type { FicheAppareil, OptionsInstallation } from "../api/types.ts";
import { REPRISE, apresRefus, demandeDe, disquesDe, erreursDe, modeleRetenu, modelesDe, reglagesInitiaux, surchargesDites, systemesDe, type Choix, type Systeme } from "./installation.ts";

const EXEMPLE = options as OptionsInstallation;
/** Un appareil jamais installé : l’exemple du contrat, sans sa configuration enregistrée. */
const OPTIONS: OptionsInstallation = { ...EXEMPLE, debian: { ...EXEMPLE.debian, saved: null, domain: null } };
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

  expect(demande).toEqual({ systeme: "debian", corps: { hostname: "srv-demo", disk: "/dev/sda:DEMO-01", image: "1", preset: "1", confirm: true, domain: "" } });
});

test("seule_l_adresse_fixe_envoie_ses_champs", () => {
  const demande = demandeDe(choix({ reseau: "static", ip: "192.0.2.80", passerelle: "192.0.2.1" }), "d", { enTest: false, redemarrer: false });

  expect(demande.corps).toMatchObject({ network_mode: "static", static_ip: "192.0.2.80", static_cidr: "24" });
  expect(erreursDe(choix({ reseau: "static", ip: "300.0.0.1" })).ip).toBeDefined();
  expect(erreursDe(choix()).ip).toBeUndefined();
});

test("un_disque_que_le_moteur_ne_vise_pas_est_refuse", () => {
  const autre = { ...DISQUE, path: "/dev/sdz" };
  const [propose, inconnu] = disquesDe([{ ...DISQUE, path: "/dev/sda" }, autre], OPTIONS, DEBIAN);

  expect(propose).toMatchObject({ valeur: "/dev/sda:DEMO-01" });
  expect(propose!.refus).toBeUndefined();
  expect(inconnu!.refus).toContain("identité");
  expect(disquesDe([{ ...DISQUE, path: "/dev/sda" }], { ...OPTIONS, tested_disks: [] }, DEBIAN)[0]!.refus).toContain("test");
});

const systeme = (type: "linux" | "windows", famille: string) => ({ ...DEBIAN, type, famille, image: { ...options.debian.images[0]!, single_disk_unavailable: famille === "proxmox" ? "Proxmox VE demande un disque avec un numéro de série ou un WWID." : null } }) as unknown as Systeme;
const refusDuDisque = (kind: "serial" | "wwid" | "single", value: string, pour: Systeme) => {
  const disque = { ...DISQUE, path: "/dev/sda", serial: kind === "serial" ? value : null, identity: { kind, value, status: "valid" as const } };
  return disquesDe([disque], { ...OPTIONS, disks: [`/dev/sda:${value}`] }, pour)[0]!.refus;
};

// Les mêmes règles que `install_disks` et `windows::disks` du serveur.
test("un_disque_sans_numero_de_serie_s_installe_avec_les_systemes_que_le_serveur_accepte", () => {
  for (const pour of [DEBIAN, systeme("linux", "ubuntu"), systeme("windows", "windows")]) {
    expect(refusDuDisque("wwid", "NAA.60022480112233445566778899AABBCC", pour)).toBeUndefined();
    expect(refusDuDisque("single", "64000000000", pour)).toBeUndefined();
  }
  expect(refusDuDisque("wwid", "NAA.60022480112233445566778899AABBCC", systeme("linux", "proxmox"))).toBeUndefined();
});

test("un_disque_que_l_installateur_ne_reconnaitrait_pas_reste_refuse", () => {
  expect(refusDuDisque("single", "64000000000", systeme("linux", "proxmox"))).toContain("Proxmox VE demande");
  expect(refusDuDisque("wwid", "NAA.50022480112233445566778899AABBCC", systeme("windows", "windows"))).toContain("Windows ne reconnaît pas");
  for (const pour of [systeme("linux", "ubuntu"), systeme("windows", "windows")])
    expect(refusDuDisque("serial", "DEMO 01", pour)).toContain("numéro de série contient");
  expect(refusDuDisque("serial", "DEMO 01", DEBIAN)).toBeUndefined();
});

test("proxmox_backup_demande_un_disque_identifie_et_le_compte_root", () => {
  const image = { id: "proxmox-backup-4.2-1", family: "proxmox-backup", version: "4.2-1", single_disk_unavailable: "Proxmox Backup Server demande un disque avec un numéro de série ou un WWID." } as const;
  const pbs = systemesDe({ ...OPTIONS, linux: { ...OPTIONS.linux!, images: [image], models: [] } }).find((s) => s.famille === image.family)!;
  expect(pbs.nom).toBe("Proxmox Backup Server 4.2-1");
  expect(refusDuDisque("single", "64000000000", pbs)).toContain("Proxmox Backup Server");
  expect(refusDuDisque("wwid", "NAA.60022480112233445566778899AABBCC", pbs)).toBeUndefined();
  const saisie = { ...choix({ nom: "pbs01", motDePasse: "phrase-de-test", motDePasse2: "phrase-de-test" }), systeme: pbs, modele: undefined };
  expect(erreursDe(saisie)).toMatchObject({ nom: expect.any(String), courriel: expect.any(String) });
  saisie.reglages.nom = "pbs01.exemple.test";
  saisie.reglages.courriel = "admin@exemple.test";
  expect(erreursDe(saisie)).toEqual({});
  expect(demandeDe(saisie, "/dev/sda:DEMO-01", { enTest: false, redemarrer: false })).toEqual({
    systeme: "linux", corps: {
      system: image.family, image: image.id, disk: "/dev/sda:DEMO-01", hostname: "pbs01.exemple.test",
      confirm: true, proxmox_email: "admin@exemple.test", password: "phrase-de-test", password_confirm: "phrase-de-test",
    },
  });
});

test("XCP-ng demande un disque identifié et un mot de passe root", () => {
  const image = { id: "xcp-ng-8.3", family: "xcp-ng", version: "8.3", single_disk_unavailable: "XCP-ng demande un disque avec un numéro de série ou un WWID." } as const;
  const xcp = systemesDe({ ...OPTIONS, linux: { ...OPTIONS.linux!, images: [image], models: [] } }).find((s) => s.famille === image.family)!;
  expect(xcp.nom).toBe("XCP-ng 8.3");
  expect(refusDuDisque("single", "64000000000", xcp)).toContain("XCP-ng");
  expect(refusDuDisque("serial", "DEMO-01", xcp)).toBeUndefined();
  const saisie = {
    ...choix({ compte: "", motDePasse: "phrase-de-test", motDePasse2: "phrase-de-test" }),
    systeme: xcp, modele: undefined,
  };
  expect(erreursDe(saisie)).toEqual({});
  expect(demandeDe(saisie, "/dev/sda:DEMO-01", { enTest: false, redemarrer: false })).toEqual({
    systeme: "linux", corps: {
      system: image.family, image: image.id, disk: "/dev/sda:DEMO-01", hostname: "srv-demo",
      confirm: true, password: "phrase-de-test", password_confirm: "phrase-de-test",
    },
  });
});

test("les choix manuels de Kickstart remplacent le modèle champ par champ", () => {
  for (const famille of ["almalinux", "rocky", "fedora", "centos", "oracle", "rhel"]) {
    const systemeLinux = systeme("linux", famille);
    if (systemeLinux.type !== "linux") throw new Error(famille);
    systemeLinux.image = { id: famille, family: systemeLinux.famille, version: "9", supports_ansible: true };
    const saisie = { ...choix(), systeme: systemeLinux };
    const demande = () => demandeDe(saisie, "d", { enTest: false, redemarrer: false }).corps;
    expect(demande()).toEqual({ system: famille, image: famille, disk: "d", hostname: "srv-demo", preset: "1", confirm: true });
    Object.assign(saisie.reglages, { langue: "fr_FR.UTF-8", clavier: "fr(latin9)", fuseau: " Europe/Paris ", cles: "ssh-ed25519 AAAA\nssh-rsa BBBB", ansible: "override", playbook: "serveur" });
    expect(erreursDe(saisie)).toEqual({});
    expect(demande()).toMatchObject({
      locale: "fr_FR.UTF-8", keymap: "fr(latin9)", zone: "Europe/Paris",
      admin_user_pubkeys: "ssh-ed25519 AAAA\nssh-rsa BBBB", ansible_mode: "override", ansible_role: "serveur",
    });
    saisie.reglages.cles = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----";
    expect(erreursDe(saisie).cles).toBe("Indiquez une clé SSH publique par ligne.");
  }
});

test("les champs Kickstart ne sont pas envoyés aux autres installateurs Linux", () => {
  for (const famille of ["opensuse", "sles", "ubuntu", "proxmox", "proxmox-backup", "xcp-ng"]) {
    const systemeLinux = systeme("linux", famille);
    if (systemeLinux.type !== "linux") throw new Error(famille);
    systemeLinux.image = { id: famille, family: systemeLinux.famille, version: "9", supports_ansible: famille === "ubuntu" };
    const saisie = { ...choix({ langue: "fr_FR.UTF-8", clavier: "fr(latin9)", fuseau: "UTC", cles: "ssh-ed25519 AAAA", ansible: "off" }), systeme: systemeLinux };
    expect(demandeDe(saisie, "d", { enTest: false, redemarrer: false }).corps)
      .toEqual({ system: famille, image: famille, disk: "d", hostname: "srv-demo", preset: "1", confirm: true, ...(famille === "ubuntu" ? { ansible_mode: "off" } : {}) });
  }
});

test("un_modele_sans_image_de_sa_version_se_remplace_avec_accord", () => {
  const modeles = { ...OPTIONS.debian.models[0]!, id: "9", series: "bookworm" };
  const remplace = modelesDe(DEBIAN, { ...OPTIONS, debian: { ...OPTIONS.debian, models: [modeles] } });

  expect(remplace).toMatchObject([{ id: "9", remplace: "bookworm" }]);
  expect(erreursDe({ ...choix(), modele: remplace[0] }).autreImage).toBeDefined();
});

test("la_derniere_configuration_passe_devant_les_modeles", () => {
  const modeles = modelesDe(DEBIAN, EXEMPLE);
  const retenu = modeleRetenu(DEBIAN, modeles, "");

  expect(retenu).toMatchObject({ id: REPRISE, compte: "exploitant", remplace: null });
  expect(demandeDe({ ...choix(), modele: retenu }, "d", { enTest: false, redemarrer: false }).corps).toMatchObject({ preset: REPRISE });
  // Sans image de sa série, elle reste proposée et demande l’accord de remplacement.
  const ancienne = { ...EXEMPLE, debian: { ...EXEMPLE.debian, saved: { ...EXEMPLE.debian.saved!, series: "bookworm", image: null } } };
  expect(modelesDe(DEBIAN, ancienne)[0]).toMatchObject({ id: REPRISE, remplace: "bookworm" });
});

test("seules_les_surcharges_remplies_partent", () => {
  const saisie = choix({ domaine: "atelier.example", identifiant: "exploitant", fins: { opt_ntp: "false", opt_proxy: "" } });
  const { corps } = demandeDe(saisie, "d", { enTest: false, redemarrer: false });

  expect(corps).toMatchObject({ domain: "atelier.example", admin_user_login: "exploitant", opt_ntp: "false" });
  expect(Object.keys(corps)).not.toContain("opt_proxy");
  expect(Object.keys(corps)).not.toContain("admin_user_password");
});

test("root_ouvert_pour_cette_installation_demande_son_mot_de_passe", () => {
  expect(erreursDe(choix({ racine: "enabled" })).root).toBeDefined();
  expect(erreursDe(choix({ secret: "court" })).secret).toBeDefined();
  expect(erreursDe(choix({ identifiant: "root" })).identifiant).toBeDefined();
});

test("la_verification_ne_repete_ni_mot_de_passe_ni_mandataire", () => {
  const groupes = [{ id: "apt", title: "APT", fields: [{ key: "opt_proxy", label: "Proxy", type: "text" as const, value: "", help: "", choices: [] }] }];
  const reglages = { ...reglagesInitiaux("srv-demo", []), secret: "phrase-de-compte-demo", fins: { opt_proxy: "http://compte:secret@proxy.example" } };

  expect(surchargesDites(reglages, groupes)).toEqual([
    { libelle: "Mot de passe", valeur: "Nouveau, pour cette installation" },
    { libelle: "Proxy", valeur: "Défini" },
  ]);
});

test("agama_demande_un_disque_identifie", () => {
  const options = { ...OPTIONS, disks: ["/dev/sda:10737418240", "/dev/sdb:DEMO-01"], tested_disks: null };
  const disks = [
    { ...DISQUE, path: "/dev/sda", identity: { ...DISQUE.identity, kind: "single" as const, value: "10737418240" } },
    { ...DISQUE, path: "/dev/sdb" },
  ];
  for (const id of ["opensuse", "sles"] as const) {
    const systeme: Systeme = { type: "linux", cle: id, famille: id, nom: id, image: { id, family: id, version: "16.0", single_disk_unavailable: "Choisissez un disque avec un numéro de série ou un WWID." } };
    const [seul, serie] = disquesDe(disks, options, systeme);
    expect(seul?.refus).toContain("numéro de série ou un WWID");
    expect(serie?.refus).toBeUndefined();
  }
});

test("Red Hat 10 demande un disque identifié", () => {
  for (const version of ["9.9", "10.3"]) {
    const message = version === "10.3" ? "Red Hat Enterprise Linux 10 demande un disque avec un numéro de série ou un WWID." : null;
    const rhel: Systeme = { type: "linux", cle: version, famille: "rhel", nom: `Red Hat ${version}`, image: { id: version, family: "rhel", version, single_disk_unavailable: message } };
    const refus = refusDuDisque("single", "64000000000", rhel);
    expect(refus).toBe(message ?? undefined);
  }
});

test("la demande Linux transmet le choix Ansible selon la capacité de l’image", () => {
  for (const famille of ["ubuntu", "fedora", "rocky", "oracle", "rhel", "proxmox", "proxmox-backup", "opensuse", "sles", "xcp-ng"] as const) {
    const supports_ansible = ["ubuntu", "fedora", "rocky", "oracle", "rhel"].includes(famille);
    const systeme = {
      type: "linux", famille, cle: famille, nom: famille,
      image: { id: famille, family: famille, version: "exemple", supports_ansible },
    } as const;
    const reglages = { ...reglagesInitiaux("srv-exemple", []), ansible: "override", playbook: "site" } as const;
    const demande = demandeDe({ systeme, reglages, modele: undefined }, "/dev/sda:DEMO", { enTest: false, redemarrer: false });
    expect(demande.corps).toMatchObject({ system: famille });
    if (supports_ansible) {
      expect(demande.corps).toMatchObject({ ansible_mode: "override", ansible_role: "site" });
    } else {
      expect(demande.corps).not.toHaveProperty("ansible_role");
    }
  }
});
