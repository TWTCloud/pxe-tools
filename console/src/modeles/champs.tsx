import { estProxmox } from "../systemes.ts";
/** Les champs communs à la création et à la page d’un modèle. */
import { Banner, Input, InputArea, Select, SensitiveInput } from "@cloudflare/kumo";
import type { ChampReglage, ChoixModeles } from "../api/types.ts";
import type { Saisie } from "./saisie.ts";

export type Refus = Partial<Record<string, string>>;

export const enErreur = (e: string | undefined) => (e ? { error: e, "aria-invalid": true } : {});

interface Props {
  v: Saisie;
  changer: (c: Partial<Saisie>) => void;
  refus: Refus;
}

/** La version ou l’édition. Debian ne la demande qu’à la création : elle se change ensuite dans ses réglages. */
export function ChampVersion({ v, changer, refus, choix, creation, edition }: Props & {
  choix: ChoixModeles;
  creation: boolean;
  /** L’édition déjà enregistrée, même si son média a disparu. */
  edition?: { label: string } | null;
}) {
  if (v.famille === "debian") {
    if (!creation) return null;
    return <Select label="Version" className="w-full" value={v.version || (choix.series[0]?.value ?? "")} onValueChange={(x) => changer({ version: String(x) })} items={Object.fromEntries(choix.series.map((s) => [s.value, s.label]))} />;
  }
  if (v.famille === "windows") {
    const editions = choix.editions.map((e): [string, string] => [e.value, e.label]);
    if (edition && v.version && !editions.some(([valeur]) => valeur === v.version)) editions.push([v.version, `${edition.label}, média absent`]);
    if (editions.length === 0) return <Banner size="sm" title="Ajoutez d’abord Windows à ce serveur : le modèle choisit l’une de ses éditions." />;
    return <Select label="Édition" className="w-full" value={v.version || null} placeholder="Choisir une édition" onValueChange={(x) => changer({ version: String(x) })} items={Object.fromEntries(editions)} {...(refus.version ? { error: refus.version } : { description: "Celles des fichiers Windows déjà ajoutés à ce serveur." })} />;
  }
  return <Input label="Version (facultatif)" value={v.version} onChange={(e) => changer({ version: e.target.value })} {...(refus.version ? enErreur(refus.version) : { description: "Vide : le modèle convient à toutes les versions." })} />;
}

export function ChampsAcces({ v, changer, refus, garde }: Props & { garde: boolean }) {
  if (v.famille === "windows") return null;
  return (
    <>
      {estProxmox(v.famille)
        ? <Input label="Adresse e-mail" type="email" value={v.courriel} onChange={(e) => changer({ courriel: e.target.value })} placeholder="admin@example.com" autoComplete="off" {...(refus.email ? enErreur(refus.email) : { description: "Proxmox y envoie ses alertes. Son compte s’appelle toujours « root »." })} />
        : <Input label="Compte à créer" value={v.compte} onChange={(e) => changer({ compte: e.target.value })} placeholder="atelier" autoCapitalize="none" spellCheck={false} {...(refus.login ? enErreur(refus.login) : { description: "Ce compte pourra administrer l’appareil." })} />}
      <SensitiveInput label={garde ? "Nouveau mot de passe" : "Mot de passe"} value={v.mdp} onValueChange={(mdp) => changer({ mdp })} autoComplete="new-password" {...(refus.password ? enErreur(refus.password) : { description: garde ? "Laissez vide pour garder l’actuel." : "De 12 à 128 caractères." })} />
      {(!garde || v.mdp) && <SensitiveInput label="Le même mot de passe" value={v.mdp2} onValueChange={(mdp2) => changer({ mdp2 })} autoComplete="new-password" {...enErreur(refus.confirm)} />}
    </>
  );
}

export function ChampsPlaybook({ v, changer, refus, ansible }: Props & { ansible: NonNullable<ChoixModeles["ansible"]> }) {
  const connus = ansible.playbooks;
  const items = { "": "Aucun", ...Object.fromEntries(connus.map((p) => [p, p])), ...(v.playbook && !connus.includes(v.playbook) ? { [v.playbook]: `${v.playbook}, absent du dépôt actuel` } : {}) };
  return (
    <>
      {ansible.mode === "local"
        ? <Input label="Playbook (facultatif)" className="font-mono" value={v.playbook} onChange={(e) => changer({ playbook: e.target.value })} spellCheck={false} {...(refus.ansible_role ? enErreur(refus.ansible_role) : { description: "Le nom du fichier dans le dossier « playbooks », sans son extension." })} />
        : <Select label="Playbook" className="w-full" value={v.playbook} disabled={ansible.mode === "pending"} onValueChange={(x) => changer({ playbook: String(x) })} items={items} {...(refus.ansible_role ? { error: refus.ansible_role } : { description: ansible.mode === "pending" ? "La liste arrivera quand TWT Deploy aura vérifié le dépôt Git." : "Ceux du dépôt Git validé dans les réglages." })} />}
      <InputArea label="Variables (facultatif)" className="font-mono" rows={5} maxLength={8192} value={v.variables} onChange={(e) => changer({ variables: e.target.value })} spellCheck={false} {...(refus.ansible_extra_vars ? enErreur(refus.ansible_extra_vars) : { description: "Des valeurs transmises au playbook, en JSON. N’y mettez pas de mot de passe : utilisez le coffre Ansible." })} />
    </>
  );
}

/** Un réglage tel que le serveur le décrit : dans la page d’un modèle et pour une installation. */
export function ChampLibre({ c, valeur, changer, erreur }: { c: ChampReglage; valeur: string; changer: (v: string) => void; erreur: string | undefined }) {
  const aide = erreur ? { error: erreur, "aria-invalid": true } : c.help ? { description: c.help } : {};
  if (c.type === "choice") {
    const items = Object.fromEntries(c.choices.map((x) => [x.value, x.label]));
    if (!(valeur in items)) items[valeur] = valeur || "Par défaut";
    return <Select label={c.label} className="w-full" value={valeur} onValueChange={(x) => changer(String(x))} items={items} {...aide} />;
  }
  if (c.type === "lines") return <div className="sm:col-span-2"><InputArea label={c.label} className="font-mono" rows={3} value={valeur} onChange={(e) => changer(e.target.value)} spellCheck={false} {...aide} /></div>;
  return <Input label={c.label} value={valeur} onChange={(e) => changer(e.target.value)} spellCheck={false} autoCapitalize="none" {...aide} />;
}
