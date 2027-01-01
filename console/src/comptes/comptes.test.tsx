import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contratComptes from "../../contract/accounts.json";
import contratSecret from "../../contract/token-secret.json";
import contratJetons from "../../contract/tokens.json";
import type { Comptes, Jetons } from "../api/types.ts";
import { changement, ListeComptes, resume } from "../reglages/comptes.tsx";
import { lots } from "./droits.tsx";
import { ListeJetons, SecretAffiche } from "./jetons.tsx";
import { comptesDemo, jetonsDemo } from "../demo/comptes.ts";

const COMPTES = contratComptes as Comptes;
const JETONS = contratJetons as Jetons;
const COMPTE = COMPTES.accounts[0]!;
const rien = () => undefined;

const jetons = (changer: Partial<Jetons["tokens"][number]>, tous = false) =>
  renderToStaticMarkup(<ListeJetons jetons={[{ ...JETONS.tokens[0]!, ...changer }]} droits={JETONS.rights} tous={tous} renouveler={rien} revoquer={rien} />);

test("secret_copiable_puis_oublie", () => {
  const affiche = renderToStaticMarkup(<SecretAffiche secret={contratSecret.secret} />);
  expect(affiche).toContain(contratSecret.secret);
  expect(affiche).toContain('aria-label="Copier le jeton"');
  const liste = jetons({});
  expect(liste).toContain("Suivi du parc");
  expect(liste).not.toContain("pxe_");
  expect(JSON.stringify(contratJetons)).not.toContain("pxe_");

  expect(jetons({ state: "revoked" })).not.toContain("Actions pour");
  expect(jetons({}, true)).toContain("atelier");
  expect(jetons({ expires_at: null })).toContain("Sans expiration.");
});

test("modification_n_envoie_que_ce_qui_change", () => {
  const intact = { admin: COMPTE.admin, rights: [...COMPTE.rights], password: "", unlink: [], code: " " };
  expect(changement(COMPTE, intact)).toEqual({});
  expect(changement(COMPTE, { ...intact, password: "nouveau-mot-fictif" })).toEqual({ password: "nouveau-mot-fictif" });
  expect(changement(COMPTE, { ...intact, rights: [] })).toEqual({ rights: [] });
  expect(changement({ ...COMPTE, by_groups: true }, { ...intact, rights: [] })).toEqual({});
});

test("aucun_droit_n_est_cache", () => {
  const inconnu = { key: "futur.droit", label: "Droit à venir", api: false };
  expect(lots([...COMPTES.rights, inconnu]).flatMap((l) => l.droits)).toContainEqual(inconnu);
});

test("les_droits_applications_sont_proposes_aux_comptes_et_aux_jetons", () => {
  const cles = ["applications.read", "applications.write", "applications.access"];
  const groupe = (droits: Comptes["rights"]) => lots(droits).find(({ titre }) => titre === "Applications");
  expect(groupe(comptesDemo().rights)?.droits.map(({ key }) => key)).toEqual(cles);
  const jetons = jetonsDemo(false);
  expect(groupe(jetons.rights.filter(({ key }) => jetons.offered.includes(key)))?.droits.map(({ key }) => key)).toEqual(cles);
  expect(jetons.tokens[0]?.rights).not.toContain("applications.access");
});

test("le_dernier_secours_et_l_absence_de_droit_se_lisent", () => {
  expect(resume({ ...COMPTE, rights: [], password: false, identities: [], break_glass: true }, COMPTES)).toBe("Aucun droit · Connexion : aucun moyen · compte de secours");
  const liste = renderToStaticMarkup(<ListeComptes vue={COMPTES} modifier={rien} creerJeton={rien} desactiver={rien} reactiver={rien} />);
  expect(liste).toContain("Consulter l’inventaire");
  expect(liste).not.toContain("Service");
});

test("un_compte_de_service_se_reconnait_et_n_a_pas_de_connexion", () => {
  const service = { ...COMPTE, username: "deploiement", service: true, password: false, identities: [] };
  expect(resume(service, COMPTES)).toBe("Consulter l’inventaire");
  const liste = renderToStaticMarkup(<ListeComptes vue={{ ...COMPTES, accounts: [service] }} modifier={rien} creerJeton={rien} desactiver={rien} reactiver={rien} />);
  expect(liste).toContain("Service");
});
