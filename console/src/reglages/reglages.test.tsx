import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import certificatContrat from "../../contract/settings-certificate.json";
import portContrat from "../../contract/settings-port.json";
import type { CertificatConsole, EtatMisesAJour, PortConsole } from "../api/types.ts";
import { Reglages } from "../pages/reglages.tsx";
import { EtatPort, texteCertificat } from "./acces.tsx";
import { EtatPaquets } from "./mises-a-jour.tsx";

const PORT = portContrat as PortConsole;
const CERTIFICAT = certificatContrat as CertificatConsole;
const port = (etat: Partial<PortConsole>) => renderToStaticMarkup(<EtatPort etat={{ ...PORT, ...etat }} nomHote="pxe.exemple.test" />);

test("le_port_a_l_essai_se_confirme_sur_le_nouveau_port", () => {
  expect(port({})).toContain('href="https://pxe.exemple.test:9443/settings/console"');
  const autre = port({ trial: { port: 9443, mine: false, seconds_left: 60 } });
  expect(autre).toContain("Un autre administrateur");
  expect(autre).not.toContain(":9443/");
  expect(port({ trial: { port: 443, mine: true, seconds_left: 60 } })).toContain('href="https://pxe.exemple.test/settings/console"');
  expect(port({ direct: false, trial: null })).toContain("Vous passez par un proxy");
});

test("le_certificat_dit_son_origine_et_son_avancement", () => {
  expect(texteCertificat(CERTIFICAT)).toContain("Créé par TWT Deploy");
  const acme = { certificate: { kind: "acme" as const, names: ["pxe.exemple.test"], host: null, expires: "2027-03-01" }, acme: { ...CERTIFICAT.acme, progress: "failed" as const } };
  expect(texteCertificat(acme)).toContain("expire le 2027-03-01. Pour pxe.exemple.test. La dernière demande a échoué");
});

test("une_mise_a_jour_ne_se_propose_que_quand_elle_peut_s_installer", () => {
  const etat: EtatMisesAJour = {
    phase: "available", available: true, message: "Une mise à jour est disponible.", blockers: [], progress: null, reboot_required: false,
    release_notes: "https://example.test/notes", installed: { "pxe-tools": "1.0.0" }, candidates: { "pxe-tools": "1.1.0" }, plan: "abc",
    channel: "stable", checked_at: 0, auto_check: false,
  };
  const page = (e: Partial<EtatMisesAJour>) => renderToStaticMarkup(<EtatPaquets etat={{ ...etat, ...e }} />);

  expect(page({})).toContain("Voir la mise à jour");
  expect(page({ phase: "installing", progress: 40 })).not.toContain("Voir la mise à jour");
  expect(page({ available: false })).not.toContain("Redémarrer…");
  expect(page({ reboot_required: true })).toContain("Redémarrer…");
});

test("aucune_section_n_est_montree_avant_de_connaitre_les_droits", () => {
  const page = renderToStaticMarkup(<Reglages />);

  expect(page).toContain('aria-label="Chargement"');
  expect(page).not.toContain('id="s-');
});
