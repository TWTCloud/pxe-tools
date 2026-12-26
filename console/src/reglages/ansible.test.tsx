import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/settings-ansible.json";
import type { ReglagesAnsible, SourcesAApprouver } from "../api/types.ts";
import { Approbation, saisieModule } from "./ansible.tsx";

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
