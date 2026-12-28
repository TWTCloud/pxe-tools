import { source } from "@donnees";
import { Banner, Button, Checkbox, Input, LinkButton, Meter, Select } from "@cloudflare/kumo";
import { useCallback, useState, type ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { AccesApplication, ApplicationCatalogue, ApplicationInstallee, ChampApplication, CibleApplication, CommandeApplication, SaisieApplication, ValeurApplication } from "../api/types.ts";
import { BadgeIssue, Carte, ChampConfirmation, Confirmation, Copiable, Details } from "../composants.tsx";
import { copier } from "../copie.ts";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { Attente } from "../reglages/communs.tsx";
import { quandExact } from "../temps.ts";
import { BoutonEnvoi } from "./pieces-fiche.tsx";

export function ChoixApplications({ catalogue, saisies, changer }: {
  catalogue: ApplicationCatalogue[]; saisies: SaisieApplication[]; changer: (saisies: SaisieApplication[]) => void;
}) {
  return (
    <div className="flex flex-col gap-5">
      {catalogue.map((app) => {
        const saisie = saisies.find((s) => s.application === app.id);
        const autres = saisies.filter((s) => s.application !== app.id);
        const sauvegarder = (s: SaisieApplication) => changer([...autres, s]);
        return (
          <div className="min-w-0 rounded-xl p-3.5 ring ring-kumo-line" key={app.id}>
            <Checkbox checked={Boolean(saisie)} label={app.name} onCheckedChange={(coche) => {
              if (coche) sauvegarder({ application: app.id, settings: {}, facade: { mode: "public" } });
              else changer(autres);
            }} />
            <p className="mt-1 mb-0 text-sm text-kumo-subtle">{app.recommended.memory_mib} Mio de mémoire et {app.recommended.disk_gib} Gio de disque conseillés</p>
            {saisie && (
              <fieldset className="mt-4 flex min-w-0 flex-col gap-3 border-0 p-0">
                <legend className="sr-only">Réglages de {app.name}</legend>
                {app.fields.map((champ) => <Champ key={champ.name} champ={champ}
                  valeur={saisie.settings[champ.name] ?? champ.default} changer={(valeur) => {
                    const settings = { ...saisie.settings };
                    if (valeur === null) delete settings[champ.name];
                    else settings[champ.name] = valeur;
                    sauvegarder({ ...saisie, settings });
                  }} />)}
                <Select label="Accès à l’application" className="w-full" value={saisie.facade.mode}
                  items={{ public: "Certificat public", lan: "Réseau local", behind: "Derrière un serveur web" }}
                  onValueChange={(v) => sauvegarder({ ...saisie, facade: { mode: v as SaisieApplication["facade"]["mode"] } })} />
                {saisie.facade.mode === "lan" && <Input label="Adresse IPv4 de la cible" required
                  value={saisie.facade.bind ?? ""} placeholder="192.168.1.20" pattern="[0-9]+[.][0-9]+[.][0-9]+[.][0-9]+"
                  onChange={(e) => sauvegarder({ ...saisie, facade: { mode: "lan", bind: e.target.value } })} />}
              </fieldset>
            )}
          </div>
        );
      })}
    </div>
  );
}

function Champ({ champ, valeur, changer }: { champ: ChampApplication; valeur: ValeurApplication; changer: (v: ValeurApplication) => void }) {
  const label = champ.label.fr;
  const choix = Object.fromEntries((champ.choices ?? []).map((v) => [v, champ.choice_labels?.[v]?.fr ?? v]));
  if (champ.type === "boolean") return <Checkbox label={label} checked={valeur === true} onCheckedChange={(v) => changer(Boolean(v))} />;
  if (champ.type === "select") return <Select label={label} className="w-full" value={String(valeur ?? "")} items={choix} onValueChange={(v) => changer(String(v))} />;
  if (champ.type === "list") {
    const liste = Array.isArray(valeur) ? valeur : [];
    return (
      <fieldset className="flex min-w-0 flex-col gap-2 border-0 p-0">
        <legend className="mb-1 text-sm font-medium">{label}</legend>
        {Object.entries(choix).map(([v, libelle]) => <Checkbox key={v} label={libelle} checked={liste.includes(v)}
          onCheckedChange={(coche) => changer(coche ? [...liste, v] : liste.filter((x) => x !== v))} />)}
      </fieldset>
    );
  }
  const type = champ.secret ? "password" : champ.type === "email" ? "email" : champ.type === "integer" ? "number" : "text";
  return <Input label={label} type={type} required={champ.required} value={typeof valeur === "string" || typeof valeur === "number" ? valeur : ""}
    min={champ.min} max={champ.max} pattern={champ.pattern?.replace(/-\]/g, "\\-]")}
    placeholder={champ.type === "hostname" ? "fichiers.exemple.fr" : undefined}
    autoComplete={champ.secret ? "new-password" : "off"} spellCheck={false}
    onChange={(e) => changer(e.target.value === "" ? "" : champ.type === "integer" ? e.target.valueAsNumber : e.target.value)} />;
}

/** Les champs facultatifs effacés reprennent leur valeur par défaut. */
export function demandesApplications(saisies: SaisieApplication[]): SaisieApplication[] {
  return saisies.map((s) => ({ ...s, settings: Object.fromEntries(Object.entries(s.settings).filter(([, v]) => v !== "")) }));
}

const ETAPES = ["machine", "base", "application", "certificat", "controle"];
const ETIQUETTES = ["Machine", "Base de données", "Application", "Certificat", "Contrôle"];
const ETATS_ETAPE: Record<string, string> = { en_cours: "en cours", ok: "terminé", echec: "échec", delegue: "délégué", sauvegardee: "sauvegarde terminée" };
export function ProgressionApplication({ app }: { app: ApplicationInstallee }) {
  const index = ETAPES.indexOf(app.step ?? "");
  const etat = app.step_status ?? "";
  const atteinte = index + (["ok", "delegue", "sauvegardee"].includes(etat) ? 1 : 0);
  const termine = app.status === "success";
  const valeur = termine ? 100 : Math.min(80, Math.max(0, atteinte * 20));
  const libelle = index < 0
    ? app.status === "pending" ? "En attente de la cible ou du worker" : "Aucune étape signalée"
    : `${ETIQUETTES[index]} · ${ETATS_ETAPE[etat] ?? etat}`;
  return <Meter label="Avancement de l’installation" value={valeur} customValue={libelle}
    className="w-full" indicatorClassName={termine ? "bg-kumo-success" : "bg-kumo-contrast"} />;
}

const COMMANDES: Record<CommandeApplication, string> = {
  update: "Mettre à jour", backup: "Sauvegarder", "reset-access": "Réinitialiser l’accès",
  restore: "Restaurer", remove: "Retirer", retry: "Relancer l’installation",
};

export function ApplicationsCible({ cible, id, compatible = true }: { cible: CibleApplication; id: string; compatible?: boolean }) {
  const moi = useMoi();
  const lecture = useCallback(() => source.applications(cible, id), [cible, id]);
  const { donnees, erreur } = useLecture(lecture, 5000);
  const [ajouter, setAjouter] = useState(false);
  const write = peut(moi, "applications.write");
  return (
    <Carte titre="Applications" commande={write && compatible && donnees?.ready &&
      <Button size="sm" variant="secondary" onClick={() => setAjouter(!ajouter)}>{ajouter ? "Annuler" : "Ajouter"}</Button>}>
      {!donnees ? <Attente erreur={erreur} /> : (
        <div className="flex min-w-0 flex-col gap-4">
          {erreur && <Banner variant="alert" title="Les applications n’ont pas pu être actualisées" description={erreur.message} />}
          {ajouter && donnees.ready && <AjouterApplication cible={cible} id={id} exclues={donnees.items.map((a) => a.application)} fermer={() => setAjouter(false)} />}
          {donnees.items.length === 0 && !ajouter && <p className="m-0 text-sm text-kumo-subtle">Aucune application sur cette cible.</p>}
          {donnees.items.map((app) => <FicheApplication key={app.id} app={app} disponible={donnees.ready && !erreur} />)}
        </div>
      )}
    </Carte>
  );
}

function AjouterApplication({ cible, id, exclues, fermer }: { cible: CibleApplication; id: string; exclues: string[]; fermer: () => void }) {
  const { donnees, erreur } = useLecture(source.catalogueApplications);
  const [saisies, setSaisies] = useState<SaisieApplication[]>([]);
  const [envoi, setEnvoi] = useState(false);
  if (!donnees) return <Attente erreur={erreur} />;
  const catalogue = donnees.items.filter((app) => !exclues.includes(app.id) || saisies.some((s) => s.application === app.id));
  if (!catalogue.length) return <p className="m-0 text-sm text-kumo-subtle">Aucune application disponible.</p>;
  return (
    <form className="flex flex-col gap-3" onSubmit={(e) => {
      e.preventDefault();
      const [demande] = demandesApplications(saisies);
      if (!demande || envoi) return;
      setEnvoi(true);
      void executer(source.installerApplication(cible, id, demande), "Installation de l’application programmée").then((ok) => {
        if (ok) fermer();
        setEnvoi(false);
      });
    }}>
      <ChoixApplications catalogue={catalogue} saisies={saisies} changer={(choix) => setSaisies(choix.slice(-1))} />
      <Button type="submit" variant="primary" disabled={!saisies.length || envoi}>Installer l’application</Button>
    </form>
  );
}

function FicheApplication({ app, disponible }: { app: ApplicationInstallee; disponible: boolean }) {
  const moi = useMoi();
  const [acces, setAcces] = useState<AccesApplication>();
  const [fenetre, setFenetre] = useState<"restore" | "remove" | "reset-access">();
  const [confirmation, setConfirmation] = useState("");
  const actif = app.status === "running" || app.status === "pending";
  const peutEcrire = peut(moi, "applications.write");
  const peutAcces = peut(moi, "applications.access");
  const retiree = app.operation === "remove" && app.status === "success";
  const nom = app.name;
  const titreOperation = app.operation === "install" ? "Installation" : COMMANDES[app.operation];
  const adresseDisponible = app.address && (!["remove", "restore"].includes(app.operation) || app.status === "success");
  const actions = (["update", "backup", "reset-access", "restore", "remove", "retry"] as const).filter((action) => {
    if (action === "reset-access") return peutAcces && Boolean(app.address);
    if (!peutEcrire) return false;
    if (action === "restore") return Boolean(app.last_backup);
    if (action === "retry") return app.operation === "install" && ["failed", "interrupted"].includes(app.status);
    return Boolean(app.address);
  });
  const envoyer = (commande: CommandeApplication, confirm?: string) => source.commanderApplication(app.id, commande, confirm);
  const proposer = (commande: "restore" | "remove" | "reset-access") => {
    setConfirmation("");
    setFenetre(commande);
  };
  return (
    <article className="flex min-w-0 flex-col gap-3 rounded-xl p-3.5 ring ring-kumo-line">
      <h3 className="m-0 text-base font-medium">{nom}</h3>
      <Details lignes={[
        { libelle: "Version", valeur: app.version },
        { libelle: "État", valeur: retiree ? "Retirée" : <BadgeIssue issue={app.status === "interrupted" ? "aborted" : app.status} /> },
        { libelle: "Dernière sauvegarde", valeur: app.last_backup_at ? quandExact(app.last_backup_at)
          : app.last_backup ? <span className="break-all">{app.last_backup}</span> : "Aucune" },
      ]} />
      {app.operation === "install" ? <ProgressionApplication app={app} /> : actif && <p className="m-0 text-sm text-kumo-subtle">{titreOperation}</p>}
      {app.reason && <Banner variant="alert" title={app.status === "interrupted" ? "Opération interrompue" : "L’opération a échoué"} description={app.reason} />}
      {adresseDisponible && app.address && (
        <>
          {app.operation === "install" && app.status === "success" && <h4 className="m-0 text-base font-medium">Tout est prêt</h4>}
          <div className="min-w-0"><Copiable valeur={app.address} /></div>
          {peutAcces && !acces && (app.initial_access_available || app.console_reset_available) && (
            <BoutonEnvoi variant="secondary" envoyer={() => executer(source.accesApplication(app.id).then(setAcces), "Accès affiché")}>Afficher l’accès</BoutonEnvoi>
          )}
          {peutAcces && acces && <CopieAcces acces={acces} />}
          {/^https?:\/\//i.test(app.address) && <LinkButton href={app.address} variant="secondary" target="_blank" rel="noopener noreferrer">Ouvrir l’application</LinkButton>}
        </>
      )}
      <div className="flex flex-wrap gap-2 empty:hidden">
        {actions.map((action) => (
          <Button size="sm" key={action} disabled={actif || !disponible} variant="secondary" onClick={() => {
            if (action === "restore" || action === "remove" || action === "reset-access") proposer(action);
            else void executer(envoyer(action), "Opération programmée");
          }}>{COMMANDES[action]}</Button>
        ))}
      </div>
      {fenetre && (
        <Confirmation ouvert fermer={() => setFenetre(undefined)} titre={COMMANDES[fenetre] + " " + nom + " ?"}
          texte={fenetre === "restore" ? "La dernière sauvegarde remplacera les données actuelles." : fenetre === "remove"
            ? "L’application sera arrêtée et son adresse retirée. Les données seront conservées." : "Un nouveau mot de passe remplacera le précédent."}
          action={COMMANDES[fenetre]} danger bloque={actif || !disponible || (fenetre !== "reset-access" && confirmation !== app.application)}
          surAction={async () => {
            await envoyer(fenetre, fenetre === "reset-access" ? undefined : confirmation);
            setAcces(undefined);
            invalider();
            annoncer("Opération programmée");
          }}>
          {fenetre === "reset-access" ? undefined : <ChampConfirmation mot={app.application} valeur={confirmation} surSaisie={setConfirmation} />}
        </Confirmation>
      )}
    </article>
  );
}

function CopieAcces({ acces }: { acces: AccesApplication }) {
  const [message, setMessage] = useState<ReactNode>();
  return (
    <>
      <p className="m-0 text-sm text-kumo-subtle">Copiez cet accès avant de quitter la page. Changez le mot de passe à la première connexion.</p>
      <div className="flex flex-wrap gap-2">
        {(["login", "password"] as const).map((champ) => <Button key={champ} size="sm" variant="secondary" onClick={async (e) => {
          const bouton = e.currentTarget;
          const ok = await copier(acces[champ], bouton.parentElement ?? bouton, bouton);
          setMessage(ok ? (champ === "login" ? "Identifiant copié." : "Mot de passe copié.")
            : <Input label={champ === "login" ? "Identifiant à copier" : "Mot de passe à copier"} value={acces[champ]} readOnly autoComplete="off" />);
        }}>{champ === "login" ? "Copier l’identifiant" : "Copier le mot de passe"}</Button>)}
      </div>
      <div role="status" className="text-sm empty:hidden">{message}</div>
    </>
  );
}
