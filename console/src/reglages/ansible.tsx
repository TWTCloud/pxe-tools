/** Ansible : module, dépôt Git, clés, redéploiement, approbations et coffre. */
import { source } from "@donnees";
import { Badge, Button, Checkbox, Input, InputArea, SensitiveInput, Switch } from "@cloudflare/kumo";
import { useState, type ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { EtatVariablesAnsible, ReglagesAnsible, SaisieModule, SourcesAApprouver, VariablesAApprouver } from "../api/types.ts";
import { Confirmation, Copiable } from "../composants.tsx";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { enErreur } from "../modeles/champs.tsx";
import { Echec, useEnvoi } from "../modeles/fenetres.tsx";
import { lien } from "../route.ts";
import { Attente, Depliable, Section } from "./communs.tsx";

/** Le module s’enregistre d’un bloc : ce qui n’est pas changé est renvoyé tel quel, sans aucun secret. */
export const saisieModule = (r: ReglagesAnsible, changement: Partial<SaisieModule> = {}): SaisieModule => ({
  enabled: r.module.enabled,
  target_user: r.module.target_user,
  ssh_pubkey: r.module.ssh_pubkey,
  playbooks_dir: r.module.playbooks_dir,
  webhook_enabled: r.webhook.enabled,
  webhook_secret: "",
  webhook_secret_clear: false,
  ...changement,
});

function Bloc({ titre, children }: { titre: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-4 border-t border-kumo-hairline pt-5">
      <h3 className="m-0 text-base font-semibold text-kumo-default">{titre}</h3>
      {children}
    </div>
  );
}

const texte = "m-0 text-base text-pretty text-kumo-default";
const note = "m-0 text-sm text-pretty text-kumo-subtle";

export function Ansible() {
  const [installation, setInstallation] = useState(false);
  const { donnees: r, erreur } = useLecture(source.ansible, installation ? 3000 : undefined);
  // Ajusté pendant le rendu : la cadence découle de la dernière réponse.
  const enInstallation = !!r && "module" in r && r.module.state === "installing";
  if (enInstallation !== installation) setInstallation(enInstallation);
  if (!r) return <Section id="ansible"><Attente erreur={erreur} /></Section>;
  if ("variable_status" in r) {
    return r.variable_status && <Section id="ansible"><BilanVariables etat={r.variable_status} /></Section>;
  }
  return (
    <Section id="ansible" commande={r.module.state === "installed" && (
      <Switch size="sm" aria-label="Activer Ansible" checked={r.module.enabled}
        onCheckedChange={(enabled) => void executer(source.reglerModuleAnsible(saisieModule(r, { enabled })), enabled ? "Ansible activé" : "Ansible désactivé")} />
    )}>
      <div className="flex flex-col gap-5">
        <p className={texte}>Configure les appareils automatiquement après leur installation, avec vos propres recettes. Module facultatif, utile si vous connaissez déjà Ansible.</p>
        <Contenu r={r} />
      </div>
    </Section>
  );
}

function Contenu({ r }: { r: ReglagesAnsible }) {
  // Gardé ici : l’enregistrement du secret redessine le formulaire, qui ne doit pas le perdre avant sa copie.
  const [secret, setSecret] = useState<string>();
  const installe = r.module.state === "installed";
  return (
    <>
      {r.module.state !== "installed" && <ModuleAbsent etat={r.module.state} />}
      <Depot key={JSON.stringify(r.git)} git={r.git} />
      {installe && <Module key={JSON.stringify([r.module, r.webhook])} r={r} secret={secret} surSecret={setSecret} />}
      {r.approval && <Approbation candidat={r.approval.candidate} />}
      <VariablesSupplementaires variables={r.approval?.variables} />
      {installe && <Coffre enAttente={r.vault_pending} />}
    </>
  );
}

export function ModuleAbsent({ etat }: { etat: Exclude<ReglagesAnsible["module"]["state"], "installed"> }) {
  if (etat === "unavailable") return <p className={note}>Préparez l’environnement Ansible de ce déploiement avant d’activer le module.</p>;
  if (etat === "installing") return <p className={note} role="status">Installation en cours. <a className="text-kumo-link" href={lien("/reglages/mises-a-jour")}>Suivre l’installation</a></p>;
  if (etat === "busy") return <p className={note}>Une opération de mise à jour est en cours. Attendez sa fin pour installer le module.</p>;
  return (
    <Button variant="secondary" className="self-start" onClick={() => void executer(source.installerModuleAnsible(), "Installation demandée")}>Installer le module Ansible</Button>
  );
}

function Depot({ git }: { git: ReglagesAnsible["git"] }) {
  const depart = {
    sync_presets: git.sync_presets, repo_url: git.repo_url, repo_branch: git.repo_branch, repo_profile: git.repo_profile,
    approved_sources: git.approved_sources, github_user: git.github_user, github_token: "", github_token_clear: false,
  };
  const [s, setS] = useState(depart);
  const changer = (c: Partial<typeof s>) => setS((x) => ({ ...x, ...c }));
  const { envoi, refus, message, envoyer } = useEnvoi();
  const enregistrer = () =>
    envoyer(async () => {
      await source.reglerGit(s);
      changer({ github_token: "", github_token_clear: false });
      annoncer("Réglage enregistré");
      invalider();
    });
  return (
    <Bloc titre="Dépôt Git des recettes et des modèles">
      <Input label="Adresse du dépôt (facultatif)" placeholder="https://git.exemple.test/configuration.git" spellCheck={false} value={s.repo_url} onChange={(e) => changer({ repo_url: e.target.value })} {...(refus.repo_url ? enErreur(refus.repo_url) : { description: "Laissez vide si vous gérez vos playbooks sur le serveur. Un dépôt privé demande une clé de lecture sur le serveur." })} />
      <Input label="Branche à suivre" spellCheck={false} value={s.repo_branch} onChange={(e) => changer({ repo_branch: e.target.value })} {...enErreur(refus.repo_branch)} />
      <Checkbox label="Synchroniser les modèles d’installation avec ce dépôt" checked={s.sync_presets} onCheckedChange={(v) => changer({ sync_presets: Boolean(v) })} />
      <Depliable titre="Profil PXE (facultatif)" ouvertAuDepart={git.repo_profile !== "" || git.approved_sources}>
        <Input label="Chemin du profil JSON (facultatif)" placeholder="pxe/profile.json" spellCheck={false} value={s.repo_profile} onChange={(e) => changer({ repo_profile: e.target.value })} {...(refus.repo_profile ? enErreur(refus.repo_profile) : { description: "Depuis la racine du dépôt. Laissez vide pour utiliser le dépôt complet." })} />
        <Checkbox label="Exiger une approbation des sources Ansible" checked={s.approved_sources} onCheckedChange={(v) => changer({ approved_sources: Boolean(v) })} />
        {refus.approved_sources && <p role="alert" className="m-0 text-base text-kumo-danger">{refus.approved_sources}</p>}
      </Depliable>
      <Depliable titre="Publication sur GitHub (facultative)" ouvertAuDepart={git.token_saved || git.github_user !== ""}>
        <Input label="Identifiant GitHub (facultatif)" spellCheck={false} autoComplete="off" value={s.github_user} onChange={(e) => changer({ github_user: e.target.value })} />
        <SensitiveInput label="Jeton GitHub de publication (facultatif)" value={s.github_token} onValueChange={(github_token) => changer({ github_token })} autoComplete="new-password" {...(refus.github_token ? enErreur(refus.github_token) : { description: git.token_saved ? "Un jeton est enregistré. Laissez vide pour le garder." : "Limité au dépôt des modèles, avec le droit d’écrire son contenu." })} />
        {git.token_saved && <Checkbox label="Supprimer le jeton enregistré" checked={s.github_token_clear} onCheckedChange={(v) => changer({ github_token_clear: Boolean(v) })} />}
      </Depliable>
      <Echec message={message} />
      <Button variant="primary" className="self-end" disabled={envoi || JSON.stringify(s) === JSON.stringify(depart)} onClick={enregistrer}>Enregistrer le dépôt</Button>
    </Bloc>
  );
}

const PLAYBOOKS = { local: "Les fichiers du sous-dossier playbooks/.", pending: "Profil Git à vérifier : synchronisez le dépôt depuis les modèles d’installation.", profile: "Autorisés par le profil : " };

function Module({ r, secret, surSecret }: { r: ReglagesAnsible; secret: string | undefined; surSecret: (secret: string) => void }) {
  const depart = saisieModule(r);
  const [s, setS] = useState(depart);
  const changer = (c: Partial<SaisieModule>) => setS((x) => ({ ...x, ...c }));
  const { envoi, refus, message, envoyer } = useEnvoi();
  const enregistrer = () =>
    envoyer(async () => {
      await source.reglerModuleAnsible(s);
      changer({ webhook_secret: "", webhook_secret_clear: false });
      annoncer("Réglage enregistré");
      invalider();
    });
  const generer = () =>
    envoyer(async () => {
      surSecret((await source.nouveauSecretWebhook()).secret);
      invalider();
    });
  const { playbooks } = r.module;
  return (
    <Bloc titre="Exécution">
      <Input label="Compte SSH sur les appareils (facultatif)" placeholder="ansible" spellCheck={false} value={s.target_user} onChange={(e) => changer({ target_user: e.target.value })} {...(refus.target_user ? enErreur(refus.target_user) : { description: "Vide : le compte ansible, créé à l’installation de Debian quand un playbook et une clé sont réglés." })} />
      <InputArea label="Clé publique SSH (facultatif)" className="font-mono" rows={3} spellCheck={false} value={s.ssh_pubkey} onChange={(e) => changer({ ssh_pubkey: e.target.value })} {...(refus.ssh_pubkey ? enErreur(refus.ssh_pubkey) : { description: `Celle de la clé privée du service Ansible, qui est ${r.module.private_key_on_worker ? "présente" : "indisponible"} sur le serveur.` })} />
      <p className={note}>Dossier des playbooks : <span className="donnee break-all whitespace-normal">{r.module.workdir}</span>. {PLAYBOOKS[playbooks.source]}{playbooks.source === "profile" && (playbooks.names.join(", ") || "aucun")}</p>
      <Depliable titre="Redéploiement automatique (facultatif)" ouvertAuDepart={r.webhook.enabled || r.webhook.secret_saved || secret !== undefined}>
        <Checkbox label="Activer les redéploiements automatiques" checked={s.webhook_enabled} onCheckedChange={(v) => changer({ webhook_enabled: Boolean(v) })} />
        {refus.webhook_enabled && <p role="alert" className="m-0 text-base text-kumo-danger">{refus.webhook_enabled}</p>}
        <p className={note}>Dans les réglages du dépôt GitHub, ajoutez un webhook pour les envois. Son adresse est celle de TWT Deploy suivie de <span className="donnee">{r.webhook.path}</span>.</p>
        <SensitiveInput label="Secret de signature (facultatif)" value={s.webhook_secret} onValueChange={(webhook_secret) => changer({ webhook_secret })} autoComplete="new-password" {...(refus.webhook_secret ? enErreur(refus.webhook_secret) : { description: r.webhook.secret_saved ? "Un secret est enregistré. Laissez vide pour le garder." : "La même valeur dans GitHub et dans TWT Deploy." })} />
        {r.webhook.secret_saved && <Checkbox label="Supprimer le secret enregistré" checked={s.webhook_secret_clear} onCheckedChange={(v) => changer({ webhook_secret_clear: Boolean(v) })} />}
        {secret && <p className={texte} role="status">Nouveau secret, affiché cette seule fois : <Copiable valeur={secret} /></p>}
        <Button size="sm" variant="secondary" className="self-start" disabled={envoi} onClick={generer}>Générer un secret</Button>
        {s.playbooks_dir !== null && <Input label="Dossier lu par le webhook" className="font-mono" spellCheck={false} value={s.playbooks_dir} onChange={(e) => changer({ playbooks_dir: e.target.value })} {...enErreur(refus.playbooks_dir)} />}
      </Depliable>
      <Echec message={message} />
      <Button variant="primary" className="self-end" disabled={envoi || JSON.stringify(s) === JSON.stringify(depart)} onClick={enregistrer}>Enregistrer le module</Button>
    </Bloc>
  );
}

type Changement = SourcesAApprouver["playbooks"][number]["changes"];

function Changements({ changes }: { changes: Changement }) {
  if (!changes) return <p className={note}>Jamais approuvé : relisez tous les fichiers.</p>;
  const lignes = ([["Ajoutés", changes.added], ["Modifiés", changes.modified], ["Retirés", changes.removed]] as [string, string[]][]).filter(([, fichiers]) => fichiers.length > 0);
  if (lignes.length === 0) return <p className={note}>Mêmes fichiers, nouvelle révision du dépôt.</p>;
  return (
    <ul className="m-0 list-none p-0 text-sm text-kumo-default">
      {lignes.map(([titre, fichiers]) => <li key={titre}>{titre} depuis la dernière approbation : <span className="donnee break-all">{fichiers.join(", ")}</span></li>)}
    </ul>
  );
}

export function Approbation({ candidat }: { candidat: SourcesAApprouver | null }) {
  return (
    <Bloc titre="Sources à approuver">
      {!candidat ? (
        <p className={note}>En attente d’un profil Git vérifié contenant la liste <span className="donnee">ansible_approval_paths</span>.</p>
      ) : (
        <>
          <p className={texte}>Révision vérifiée <span className="donnee break-all">{candidat.revision}</span>. Relisez ces fichiers dans le dépôt avant de les approuver.</p>
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0 text-sm">
            {candidat.files.map((f) => (
              <li key={f.path} className="min-w-0">
                <span className="donnee break-all text-kumo-default">{f.path}</span>
                <span className="donnee block break-all text-kumo-subtle">SHA-256 {f.sha256}</span>
              </li>
            ))}
          </ul>
          {candidat.playbooks.map((p) => (
            <div key={p.name} className="flex flex-wrap items-start justify-between gap-3 border-t border-kumo-hairline pt-3">
              <div className="flex min-w-0 flex-col gap-1.5">
                <span className="flex items-center gap-2 text-base text-kumo-default">Playbook <span className="donnee">{p.name}</span>{p.approved && <Badge variant="success">Approuvé</Badge>}</span>
                {!p.approved && <Changements changes={p.changes} />}
              </div>
              {!p.approved && <Button size="sm" variant="secondary" onClick={() => void executer(source.approuverSources(p.name, p.digest), "Sources approuvées", p.name)}>Approuver</Button>}
            </div>
          ))}
        </>
      )}
    </Bloc>
  );
}

function TexteVariables({ variables }: { variables: VariablesAApprouver }) {
  return (
    <>
      <p className={`${texte} wrap-anywhere`}>Playbook <span className="font-mono">{variables.playbook}</span> · {variables.used_by.join(", ")}</p>
      <pre className="m-0 rounded-md bg-kumo-tint p-3 text-sm wrap-anywhere whitespace-pre-wrap text-kumo-default"><code>{variables.text}</code></pre>
    </>
  );
}

export function VariablesSupplementaires({ variables }: { variables: VariablesAApprouver[] | undefined }) {
  const [choix, setChoix] = useState<VariablesAApprouver>();
  if (!variables?.length) return null;
  return (
    <Bloc titre="Variables supplémentaires">
      <p className={note}>Ces variables peuvent changer le résultat du playbook. Relisez-les avant de les approuver. Les caractères hors ASCII sont écrits <code>{String.raw`\u{…}`}</code>.</p>
      {variables.map((v) => (
        <div key={v.digest} className="flex min-w-0 flex-col gap-2 border-t border-kumo-hairline pt-3">
          <TexteVariables variables={v} />
          {v.approved ? <Badge variant="success">Variables approuvées</Badge> : v.approvable ? (
            <>
              <p className={note}>À approuver</p>
              <Button size="sm" variant="secondary" className="self-start" onClick={() => setChoix(v)}>Approuver ces variables</Button>
            </>
          ) : <p className={note}>Impossible à approuver. Il faut un objet JSON simple. Les clés qui commencent par <code>__ansible</code> sont réservées.</p>}
        </div>
      ))}
      <Confirmation ouvert={choix !== undefined} fermer={() => setChoix(undefined)}
        titre="Approuver ces variables ?" texte="Relisez les valeurs qui seront utilisées par le playbook."
        action="Approuver" surAction={async () => {
          if (choix) await executer(source.approuverVariables(choix.digest), "Variables approuvées");
        }}>
        {choix && <div className="flex min-w-0 flex-col gap-2"><TexteVariables variables={choix} /></div>}
      </Confirmation>
    </Bloc>
  );
}

export function BilanVariables({ etat }: { etat: EtatVariablesAnsible }) {
  return (
    <Bloc titre="Variables supplémentaires">
      <ul className="m-0 flex list-none flex-col gap-1 p-0 text-base text-kumo-default">
        <li>Approuvées ({etat.approved})</li>
        <li>À approuver ({etat.pending})</li>
        <li>Impossible à approuver ({etat.blocked})</li>
      </ul>
    </Bloc>
  );
}

function Coffre({ enAttente }: { enAttente: boolean }) {
  const [mdp, setMdp] = useState("");
  const { envoi, refus, message, envoyer } = useEnvoi();
  const deposer = () =>
    envoyer(async () => {
      await source.deverrouillerCoffre(mdp);
      setMdp("");
      annoncer("Mot de passe transmis", "Il servira à la prochaine exécution.");
      invalider();
    });
  return (
    <Bloc titre="Coffre (Vault)">
      <p className={note}>{enAttente ? "Un mot de passe attend la prochaine exécution." : "Seulement si vos recettes sont chiffrées. Il sert à la prochaine exécution et ne se relit pas."}</p>
      <SensitiveInput label="Mot de passe du coffre" value={mdp} onValueChange={setMdp} autoComplete="off" {...enErreur(refus.password)} />
      <Echec message={message} />
      <Button variant="secondary" className="self-end" disabled={envoi || !mdp} onClick={deposer}>Déverrouiller</Button>
    </Bloc>
  );
}
