import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import fiche from "../../contract/device.json";
import contrat from "../../contract/install-options.json";
import type { FicheAppareil, OptionsInstallation } from "../api/types.ts";
import { SANS_IDENTIFIANT } from "../releve.ts";
import { EtapeReglages, EtapeVerification, LigneDisque } from "./installer.tsx";
import { modeleRetenu, modelesDe, reglagesInitiaux, systemesDe, type Systeme } from "./installation.ts";

const FICHE = fiche as FicheAppareil;
const OPTIONS = contrat as OptionsInstallation;
const DISQUE = FICHE.inventory!.disks[0]!;
const SEUL = { ...DISQUE, serial: null, identity: { kind: "single" as const, value: "64000000000", status: "valid" as const } };

const choix = (disque: typeof DISQUE) => renderToStaticMarkup(<LigneDisque propose={{ valeur: "d", disque }} choisi={false} dernier={false} surClic={() => undefined} />);
const verification = (disque: typeof DISQUE, systeme = systemesDe(OPTIONS)[0]!) => {
  const saisie = { systeme, modele: modeleRetenu(systeme, modelesDe(systeme, OPTIONS), ""), reglages: reglagesInitiaux("srv-demo", []) };
  return renderToStaticMarkup(<EtapeVerification fiche={FICHE} options={OPTIONS} saisie={saisie} disque={{ valeur: "d", disque }} envoi={false} retour={() => undefined} lancer={() => undefined} />);
};

test("un_disque_sans_identifiant_le_dit_au_choix_et_avant_l_effacement", () => {
  for (const ecran of [choix, verification]) {
    expect(ecran(SEUL)).toContain(SANS_IDENTIFIANT);
    // La taille sert au moteur : à l’écran, elle passerait pour un numéro.
    expect(ecran(SEUL)).not.toContain("64000000000");
    expect(ecran(DISQUE)).not.toContain(SANS_IDENTIFIANT);
  }
});

test("l_effacement_se_confirme_avant_de_lancer", () => {
  const page = verification(SEUL);

  expect(page).toContain("J’ai compris");
  expect(page).toMatch(/<button[^>]*disabled=""[^>]*>(?:(?!<\/button>).)*Effacer le disque et installer/);
});

test("le récapitulatif XCP-ng indique le compte root", () => {
  const xcp: Systeme = { type: "linux", cle: "xcp-ng", famille: "xcp-ng", nom: "XCP-ng 8.3", image: { id: "xcp-ng", family: "xcp-ng", version: "8.3" } };
  expect(verification(DISQUE, xcp)).toContain(">root<");
});

test("les réglages Kickstart proposent le modèle et respectent les capacités Ansible", () => {
  const obtenir = (rpm: boolean, ansible: OptionsInstallation["ansible"]) => {
    const image = { id: "linux", family: rpm ? "almalinux" as const : "opensuse" as const, version: "10", supports_ansible: rpm };
    const modele = { id: "rpm", name: "Atelier", family: image.family, version: "10", account: "admin",
      regional: { locale: "fr_FR.UTF-8", keymap: "fr(latin9)", zone: "Europe/Paris" }, admin_user_pubkeys: "ssh-ed25519 AAAA" };
    const options = { ...OPTIONS, ansible, linux: { ...OPTIONS.linux!, ansible_ready: true, images: [image], models: [modele] } };
    const systeme = systemesDe(options).find((s) => s.type === "linux")!;
    const modeles = modelesDe(systeme, options);
    const saisie = { systeme, modele: modeles[0], reglages: { ...reglagesInitiaux("srv-demo", []), fuseau: "UTC" } };
    return renderToStaticMarkup(<EtapeReglages fiche={FICHE} options={options} saisie={saisie} modeles={modeles} envoi={false} applications={false}
      changer={() => undefined} suite={() => undefined} retour={() => undefined} />);
  };
  const ansible = { mode: "local", playbooks: [] } as const satisfies OptionsInstallation["ansible"];
  const page = obtenir(true, ansible);
  expect(page).toContain("Réglages régionaux");
  expect(page).toContain("Français (France) (modèle)");
  expect(page).toContain('placeholder="Europe/Paris"');
  expect(page).toContain('placeholder="ssh-ed25519 AAAA"');
  expect(page).toContain("Avancé : configuration Ansible");
  expect(obtenir(true, null)).not.toContain("Avancé : configuration Ansible");
  expect(obtenir(false, ansible)).not.toMatch(/Réglages régionaux|Clés SSH publiques|Avancé : configuration Ansible/);
});
