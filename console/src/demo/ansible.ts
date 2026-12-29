/** Ansible dans la démonstration : réglages gardés le temps de la visite. */
import { ErreurApi } from "../api/client.ts";
import type { ReglagesAnsible, SaisieGit, SaisieModule } from "../api/types.ts";

let reglages: ReglagesAnsible = {
  module: {
    state: "installed", enabled: true, target_user: "", workdir: "/home/ansible/ansible", playbooks_dir: "/home/ansible/ansible",
    ssh_pubkey: "ssh-ed25519 AAAA… exemple", private_key_on_worker: true, playbooks: { source: "profile", names: ["base", "atelier"] },
  },
  webhook: { enabled: false, secret_saved: false, path: "/api/ansible-repo/webhook" },
  git: {
    sync_presets: true, repo_url: "https://git.exemple.test/atelier/configuration.git", repo_branch: "main", repo_profile: "pxe/profile.json",
    approved_sources: true, github_user: "", token_saved: false,
  },
  approval: {
    candidate: {
      revision: "4f1c2a9b7d3e8f0a6c5b4d3e2f1a0b9c8d7e6f50",
      files: [
        { path: "playbooks/base.yml", sha256: "b1946ac92492d2347c6235b4d2611184e3d9c0d9a7a1f0e2c4b6a8d0f2e4c6a8" },
        { path: "roles/base/tasks/main.yml", sha256: "7d865e959b2466918c9863afca942d0fb89d7c9ac0c99bafc3749504ded97730" },
      ],
      playbooks: [
        { name: "base", digest: "demo-base", approved: false, changes: { added: [], modified: ["roles/base/tasks/main.yml"], removed: [] } },
      ],
    },
    variables: [
      { playbook: "base", used_by: ["modèle Atelier", "appareil atelier-01"], text: String.raw`{
  "site": "d\u{e9}monstration"
}`, digest: "demo-variables-base", approvable: true, approved: false },
      { playbook: "atelier", used_by: ["appareil atelier-02"], text: "@atelier.yml", digest: "demo-variables-fichier", approvable: false, approved: false },
      { playbook: "atelier", used_by: ["modèle Salle de cours"], text: '{\n  "site": "cours"\n}', digest: "demo-variables-atelier", approvable: true, approved: true },
    ],
  },
  vault_pending: false,
};

export const ansibleDemo = () => reglages.git.approved_sources ? reglages : { ...reglages, approval: null };

export function gitDemo({ github_token, github_token_clear, ...saisie }: SaisieGit) {
  reglages = { ...reglages, git: { ...saisie, token_saved: !github_token_clear && (reglages.git.token_saved || github_token !== "") } };
}

export function moduleDemo(saisie: SaisieModule) {
  reglages = {
    ...reglages,
    module: { ...reglages.module, enabled: saisie.enabled, target_user: saisie.target_user, ssh_pubkey: saisie.ssh_pubkey, playbooks_dir: saisie.playbooks_dir },
    webhook: { ...reglages.webhook, enabled: saisie.webhook_enabled, secret_saved: !saisie.webhook_secret_clear && (reglages.webhook.secret_saved || saisie.webhook_secret !== "") },
  };
}

export function approuverDemo(nom: string) {
  const { approval } = reglages;
  if (!approval?.candidate) return;
  const candidate = approval.candidate;
  reglages = {
    ...reglages,
    approval: { ...approval, candidate: { ...candidate, playbooks: candidate.playbooks.map((p) => (p.name === nom ? { ...p, approved: true, changes: null } : p)) } },
  };
}

export function approuverVariablesDemo(digest: string) {
  const { approval } = ansibleDemo();
  if (!approval?.variables.some((v) => v.digest === digest && v.approvable)) {
    throw new ErreurApi(409, "Les variables ont changé. Relisez-les avant de les approuver.", "conflict");
  }
  reglages = {
    ...reglages,
    approval: { ...approval, variables: approval.variables.map((v) => v.digest === digest ? { ...v, approved: true } : v) },
  };
}

export function secretDemo() {
  reglages = { ...reglages, webhook: { ...reglages.webhook, secret_saved: true } };
}

export function coffreDemo() {
  reglages = { ...reglages, vault_pending: true };
}
