import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/settings-ansible.json";
import type { ReglagesAnsible, SourcesAApprouver } from "../api/types.ts";
import { ansibleDemo, approuverVariablesDemo, gitDemo } from "../demo/ansible.ts";
import { Approbation, BilanVariables, saisieModule, VariablesSupplementaires } from "./ansible.tsx";

const REGLAGES = contrat as ReglagesAnsible;
const CANDIDAT = REGLAGES.approval!.candidate!;
const avec = (playbook: Partial<SourcesAApprouver["playbooks"][number]>) =>
  renderToStaticMarkup(<Approbation candidat={{ ...CANDIDAT, playbooks: [{ ...CANDIDAT.playbooks[0]!, ...playbook }] }} />);

test("approbation_montre_ce_qui_change", () => {
  const change = avec({ changes: { added: ["roles/a.yml"], modified: ["playbooks/base.yml"], removed: ["roles/b.yml"] } });
  for (const attendu of ["Ajoutés depuis", "roles/a.yml", "Modifiés depuis", "Retirés depuis", "roles/b.yml", ">Approuver<"]) expect(change).toContain(attendu);

  expect(avec({ changes: null })).toContain("Jamais approuvé");
  expect(avec({ changes: { added: [], modified: [], removed: [] } })).toContain("Mêmes fichiers");
  const approuve = avec({ approved: true });
  expect(approuve).toContain(">Approuvé<");
  expect(approuve).not.toContain(">Approuver<");
  expect(renderToStaticMarkup(<Approbation candidat={null} />)).toContain("ansible_approval_paths");
});

test("activer_le_module_ne_touche_a_aucun_secret", () => {
  expect(saisieModule(REGLAGES, { enabled: false })).toMatchObject({ enabled: false, webhook_secret: "", webhook_secret_clear: false, playbooks_dir: REGLAGES.module.playbooks_dir });
});

test("les_variables_reprennent_le_texte_fourni_et_son_etat", () => {
  const variables = REGLAGES.approval!.variables[0]!;
  const lire = (v: Partial<typeof variables>) =>
    renderToStaticMarkup(<VariablesSupplementaires variables={[{ ...variables, ...v }]} />);
  const texte = String.raw`{"site":"<atelier>\u{202e}"}`;
  const attente = lire({ text: texte, used_by: ["modèle Atelier", "appareil atelier-01"] });
  expect(attente).toContain("Playbook");
  expect(attente).toContain("modèle Atelier, appareil atelier-01");
  expect(attente).toContain(String.raw`&lt;atelier&gt;\u{202e}`);
  expect(attente).not.toContain("<atelier>");
  expect(attente).not.toContain(variables.digest);
  expect(attente).toContain("À approuver");
  expect(attente).toContain(">Approuver ces variables<");

  const approuve = lire({ approved: true });
  expect(approuve).toContain(">Variables approuvées<");
  expect(approuve).not.toContain(">Approuver ces variables<");

  const bloque = lire({ approvable: false, text: "@variables.yml" });
  expect(bloque).toContain("@variables.yml");
  expect(bloque).toContain("Impossible à approuver. Il faut un objet JSON simple.");
  expect(bloque).toContain("__ansible");
  expect(bloque).not.toContain(">Approuver ces variables<");
});

test("les_variables_apparaissent_seulement_s_il_y_a_quelque_chose_a_relire", () => {
  for (const variables of [undefined, []]) {
    expect(renderToStaticMarkup(<VariablesSupplementaires variables={variables} />)).toBe("");
  }
});

test("la_lecture_seule_montre_le_bilan_sans_commande", () => {
  const bilan = renderToStaticMarkup(<BilanVariables etat={{ approved: 1, pending: 2, blocked: 3 }} />);
  for (const etat of ["Approuvées (1)", "À approuver (2)", "Impossible à approuver (3)"]) expect(bilan).toContain(etat);
  expect(bilan).not.toContain("<button");
});

test("la_demo_approuve_uniquement_le_jeu_relu_et_masque_le_bloc_si_desactive", () => {
  const { approval, git } = ansibleDemo();
  const aRelire = approval!.variables.find((v) => v.approvable && !v.approved)!;
  const bloque = approval!.variables.find((v) => !v.approvable)!;
  expect(() => approuverVariablesDemo(bloque.digest)).toThrow("Les variables ont changé.");
  approuverVariablesDemo(aRelire.digest);
  expect(ansibleDemo().approval!.variables).toEqual(approval!.variables.map((v) =>
    v === aRelire ? { ...v, approved: true } : v));
  const saisie = { ...git, github_token: "", github_token_clear: false };
  gitDemo({ ...saisie, approved_sources: false });
  expect(ansibleDemo().approval).toBeNull();
  gitDemo(saisie);
  expect(ansibleDemo().approval?.variables.find((v) => v.digest === aRelire.digest)?.approved).toBe(true);
});
