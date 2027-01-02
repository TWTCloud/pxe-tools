import { source } from "@donnees";
import { Banner, Button, Checkbox, DropdownMenu, Input, LayerCard, Link, LinkButton, Meter, Select } from "@cloudflare/kumo";
import { CaretDownIcon, TrashIcon } from "@phosphor-icons/react";
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { AccesApplication, ApplicationCatalogue, ApplicationInstallee, ChampApplication, CibleApplication, CommandeApplication, DisqueAppareil, Inventaire, SaisieApplication, ValeurApplication } from "../api/types.ts";
import { BadgeIssue, ChampConfirmation, Confirmation, Copiable, Details } from "../composants.tsx";
import { copier } from "../copie.ts";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { memoireMio } from "../releve.ts";
import { Attente } from "../reglages/communs.tsx";
import { lien } from "../route.ts";
import { quandExact } from "../temps.ts";
import { Repli } from "./pieces-assistant.tsx";
import { BoutonEnvoi, EMPILEE } from "./pieces-fiche.tsx";

const MODES = {
  public: { titre: "Certificat public", aide: "Un certificat public sécurise les connexions par Internet." },
  lan: { titre: "Réseau local", aide: "L’application est accessible sur votre réseau local." },
  behind: { titre: "Derrière un serveur web existant", aide: "Votre serveur web reçoit et transmet les connexions à l’application." },
};
const OPTIONS_ACCES = (Object.keys(MODES) as (keyof typeof MODES)[]).map((value) => ({
  value, label: <span className="block whitespace-normal">{MODES[value].titre}
    <span className="block text-sm text-kumo-subtle">{MODES[value].aide}</span>
  </span>,
}));

const nombreGo = new Intl.NumberFormat("fr-FR", { maximumFractionDigits: 3 });

export function ChoixApplications({ catalogue, saisies, changer, inventaire, disque }: {
  catalogue: ApplicationCatalogue[]; saisies: SaisieApplication[]; changer: (saisies: SaisieApplication[]) => void;
  inventaire?: Pick<Inventaire, "memory_bytes" | "memory_modules"> | null; disque?: Pick<DisqueAppareil, "size_bytes">;
}) {
  const memoire = inventaire ? memoireMio(inventaire) : 0;
  const espace = disque?.size_bytes ?? 0;
  return (
    <div className="flex flex-col gap-5">
      {catalogue.map((app) => {
        const saisie = saisies.find((s) => s.application === app.id);
        const autres = saisies.filter((s) => s.application !== app.id);
        const sauvegarder = (s: SaisieApplication) => changer([...autres, s]);
        const { memory_mib, disk_gib } = app.recommended;
        const manqueMemoire = memoire > 0 && memoire < memory_mib;
        const manqueDisque = espace > 0 && espace < disk_gib * 2 ** 30;
        return (
          <div className="min-w-0 rounded-xl p-3.5 ring ring-kumo-line" key={app.id}>
            <Checkbox checked={Boolean(saisie)} label={app.name} onCheckedChange={(coche) => {
              if (coche) sauvegarder({ application: app.id, settings: {}, facade: { mode: "public" } });
              else changer(autres);
            }} />
            <p className="mt-1 mb-0 text-sm text-kumo-subtle">{app.description.fr}</p>
            <p className="mt-1 mb-0 text-sm text-kumo-subtle">{nombreGo.format(memory_mib / 1024)} Go de mémoire et {nombreGo.format(disk_gib)} Go de disque conseillés</p>
            {(manqueMemoire || manqueDisque) && <Banner className="mt-3" size="sm" variant="alert"
              description={manqueMemoire && manqueDisque ? "La machine a moins de mémoire et le disque est plus petit que conseillé."
                : manqueMemoire ? "La machine a moins de mémoire que conseillé." : "Le disque est plus petit que conseillé."} />}
            {saisie && <ReglagesApplication app={app} saisie={saisie} sauvegarder={sauvegarder} />}
          </div>
        );
      })}
    </div>
  );
}

function ReglagesApplication({ app, saisie, sauvegarder }: {
  app: ApplicationCatalogue; saisie: SaisieApplication; sauvegarder: (s: SaisieApplication) => void;
}) {
  const champ = (c: ChampApplication) => <Champ key={c.name} champ={c} valeur={saisie.settings[c.name] ?? c.default} changer={(valeur) => {
    const settings = { ...saisie.settings };
    if (valeur === null) delete settings[c.name];
    else settings[c.name] = valeur;
    sauvegarder({ ...saisie, settings });
  }} />;
  const mode = saisie.facade.mode;
  return (
    <fieldset className="mt-4 flex min-w-0 flex-col gap-3 border-0 p-0">
      <legend className="sr-only">{app.name}</legend>
      {app.fields.filter((c) => c.group === null).map(champ)}
      <Select label="Accès à l’application" className="w-full" value={mode} description={MODES[mode].aide}
        items={OPTIONS_ACCES} renderValue={(v) => MODES[v].titre}
        onValueChange={(v) => { if (v) sauvegarder({ ...saisie, facade: { mode: v } }); }} />
      {mode === "lan" && <Input label="Adresse locale de la machine" required
        value={saisie.facade.bind ?? ""} placeholder="192.168.1.20" pattern="[0-9]+[.][0-9]+[.][0-9]+[.][0-9]+"
        onChange={(e) => sauvegarder({ ...saisie, facade: { mode: "lan", bind: e.target.value } })} />}
      {Object.entries(app.field_groups).map(([groupe, titre]) => {
        const champs = app.fields.filter((c) => c.group === groupe);
        return champs.length > 0 && <VoletApplication key={groupe} titre={titre.fr}>{champs.map(champ)}</VoletApplication>;
      })}
    </fieldset>
  );
}

function VoletApplication({ titre, children }: { titre: string; children: ReactNode }) {
  const [ouvert, ouvrir] = useState(false);
  return (
    <div onInvalidCapture={() => {
      // Le navigateur doit pouvoir placer le focus dans le volet lors de la validation du formulaire.
      if (!ouvert) flushSync(() => ouvrir(true));
    }}>
      <Repli ouvert={ouvert} ouvrir={ouvrir} titre={titre} garder>{children}</Repli>
    </div>
  );
}

function Champ({ champ, valeur, changer }: { champ: ChampApplication; valeur: ValeurApplication; changer: (v: ValeurApplication) => void }) {
  const label = champ.label.fr;
  const choix = Object.fromEntries((champ.choices ?? []).map((v) => [v, champ.choice_labels?.[v]?.fr ?? v]));
  if (champ.type === "boolean") return <Checkbox label={label} checked={valeur === true} onCheckedChange={(v) => changer(Boolean(v))} />;
  if (champ.type === "select") return <Select label={label} description={champ.help?.fr} required={champ.required}
    className="w-full" value={valeur === null ? null : String(valeur)} items={choix} onValueChange={(v) => changer(v)} />;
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
  return <Input label={label} description={champ.help?.fr} type={type} required={champ.required} value={typeof valeur === "string" || typeof valeur === "number" ? valeur : ""}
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
const ETATS_ETAPE: Record<string, string> = { en_cours: "en cours", ok: "terminé", echec: "échec", delegue: "délégué", demarree: "démarrée", sauvegardee: "sauvegarde terminée", retiree: "application retirée" };
const enCours = (app: ApplicationInstallee) => app.status === "running" || app.status === "pending";
export function ProgressionApplication({ app }: { app: ApplicationInstallee }) {
  const interrompue = app.status === "interrupted";
  if (!enCours(app) && !interrompue) return null;
  const index = ETAPES.indexOf(app.step ?? "");
  const etat = app.step_status ?? "";
  const atteinte = index + (["ok", "delegue", "sauvegardee"].includes(etat) ? 1 : 0);
  const valeur = Math.min(80, Math.max(0, atteinte * 20));
  const libelle = app.step === "retour" && !interrompue ? "Retour à l’état précédent" : index < 0
    ? app.status === "pending" ? "En attente de démarrage" : interrompue ? "Arrêtée avant la première étape" : "Démarrage"
    : interrompue ? `Arrêtée à l’étape ${ETIQUETTES[index]}` : `${ETIQUETTES[index]} · ${ETATS_ETAPE[etat] ?? etat}`;
  return <Meter label={app.operation === "install" ? "Avancement de l’installation" : "Avancement de l’opération"}
    value={valeur} customValue={libelle} className="w-full" indicatorClassName="bg-kumo-contrast" />;
}

const COMMANDES: Record<Exclude<CommandeApplication, "update" | "rollback" | "recover">, string> = {
  backup: "Sauvegarder", "reset-access": "Réinitialiser l’accès",
  restore: "Restaurer", remove: "Retirer", retry: "Relancer l’installation",
};
const OPERATIONS = { update: "Mise à jour", rollback: "Retour à une version précédente", recover: "Remise en service", backup: "Sauvegarde", "reset-access": "Réinitialisation de l’accès", restore: "Restauration", remove: "Retrait" };

export function ApplicationsCible({ cible, id, inventaire }: { cible: CibleApplication; id: string; inventaire?: Inventaire | null }) {
  const moi = useMoi();
  const lecture = useCallback(() => source.applications(cible, id), [cible, id]);
  const { donnees, erreur } = useLecture(lecture, 5000);
  const [ajouter, setAjouter] = useState(false);
  const write = peut(moi, "applications.write");
  const titre = useId();
  return (
    <section aria-labelledby={titre} className="flex min-w-0 flex-col gap-3">
      <header className="flex items-center justify-between gap-3">
        <h2 id={titre} className="m-0 text-lg font-medium text-kumo-default">Applications</h2>
        {write && donnees?.ready && <Button size="sm" variant="secondary" onClick={() => setAjouter(!ajouter)}>{ajouter ? "Annuler" : "Ajouter"}</Button>}
      </header>
      {!donnees ? <Attente erreur={erreur} /> : (
        <div className="flex min-w-0 flex-col gap-4">
          {erreur && <Banner variant="alert" title="Les applications n’ont pas pu être actualisées" description={erreur.message} />}
          {ajouter && donnees.ready && <AjouterApplication cible={cible} id={id} inventaire={inventaire}
            exclues={donnees.items.map((a) => a.application)} fermer={() => setAjouter(false)} />}
          {donnees.items.length === 0 && !ajouter && <p className="m-0 text-sm text-kumo-subtle">{donnees.unavailable ?? "Aucune application installée."}</p>}
          {donnees.items.map((app) => <FicheApplication key={app.id} app={app} disponible={donnees.ready && !erreur} />)}
        </div>
      )}
    </section>
  );
}

function AjouterApplication({ cible, id, exclues, fermer, inventaire }: {
  cible: CibleApplication; id: string; exclues: string[]; fermer: () => void; inventaire?: Inventaire | null;
}) {
  const { donnees, erreur } = useLecture(source.catalogueApplications);
  const [saisies, setSaisies] = useState<SaisieApplication[]>([]);
  const [envoi, setEnvoi] = useState(false);
  if (!donnees) return <Attente erreur={erreur} />;
  if (donnees.unavailable) return <Banner variant="alert" title="Applications indisponibles" description={donnees.unavailable} />;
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
      <ChoixApplications catalogue={catalogue} saisies={saisies} changer={(choix) => setSaisies(choix.slice(-1))}
        inventaire={inventaire} disque={inventaire?.disks.length === 1 ? inventaire.disks[0] : undefined} />
      <Button type="submit" variant="primary" disabled={!saisies.length || envoi}>Installer l’application</Button>
    </form>
  );
}

function FicheApplication({ app, disponible }: { app: ApplicationInstallee; disponible: boolean }) {
  const moi = useMoi();
  const [acces, setAcces] = useState<AccesApplication>();
  const [fenetre, setFenetre] = useState<"restore" | "remove" | "reset-access">();
  const [confirmation, setConfirmation] = useState("");
  const actif = enCours(app);
  const interrompue = app.status === "interrupted";
  const peutEcrire = peut(moi, "applications.write");
  const peutAcces = peut(moi, "applications.access");
  const retiree = app.operation === "remove" && app.status === "success";
  const nom = app.name;
  const adresse = (!["remove", "restore"].includes(app.operation) || app.status === "success") ? app.address : null;
  const lienApplication = adresse && /^https?:\/\//i.test(adresse) ? adresse : null;
  const actions = (["backup", "reset-access", "restore", "remove"] as const).filter((action) => {
    if (action === "reset-access") return peutAcces && Boolean(app.address);
    if (!peutEcrire) return false;
    if (action === "restore") return Boolean(app.last_backup);
    return Boolean(app.address);
  });
  const peutRelancer = peutEcrire && app.operation === "install" && (app.status === "failed" || interrompue);
  const refusRelance = disponible ? undefined : "La machine n’est pas disponible.";
  const explicationRelance = useId();
  const envoyer = (commande: CommandeApplication, confirm?: string) => source.commanderApplication(app.id, commande, confirm === undefined ? {} : { confirm });
  const proposer = (commande: "restore" | "remove" | "reset-access") => {
    setConfirmation("");
    setFenetre(commande);
  };
  return (
    <article className="min-w-0">
      <LayerCard>
        <LayerCard.Primary className="gap-3 px-4 py-3.5">
          <header className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <h3 className="m-0 text-lg leading-6 font-medium break-words text-kumo-default">{nom}</h3>
              <p className="m-0 text-sm text-kumo-subtle">{app.version}</p>
            </div>
            <BadgeIssue issue={retiree ? "closed" : app.status === "interrupted" ? "aborted" : app.status}
              libelle={retiree ? "Retirée" : app.status === "success" ? "En service" : undefined} />
          </header>
          {adresse && <div className="flex min-w-0 items-center gap-1 text-sm">
            {lienApplication
              ? <Link className="min-w-0 break-all" href={lienApplication} target="_blank" rel="noopener noreferrer">{adresse}</Link>
              : <span className="break-all">{adresse}</span>}
            <Copiable valeur={adresse} nom="Copier l’adresse" iconeSeule />
          </div>}
          {(adresse || app.last_backup) && <Details lignes={[
            { libelle: "Dernière sauvegarde", valeur: app.last_backup_at ? quandExact(app.last_backup_at)
              : app.last_backup ? <span className="break-all">{app.last_backup}</span> : "Aucune" },
          ]} />}
          {app.operation !== "install" && (actif || interrompue) && <p className="m-0 text-sm text-kumo-subtle">{OPERATIONS[app.operation]}</p>}
          <ProgressionApplication app={app} />
          {interrompue ? <Banner variant="alert" title="Opération interrompue"
            description="Le serveur TWT Deploy a redémarré pendant l’opération. Vérifiez la machine avant de relancer." />
            : app.status === "failed" && <Banner variant="error" title="L’opération a échoué"
              description={<span className="wrap-anywhere whitespace-pre-line">{app.reason}</span>} />}
          {adresse && peutAcces && !acces && (app.initial_access_available || app.console_reset_available) &&
            <AccesDisponible key={app.access_expires_at} app={app} lire={() => executer(source.accesApplication(app.id).then(setAcces), "Accès affiché")} />}
          {adresse && peutAcces && acces && <CopieAcces acces={acces} />}
          {(app.address || actions.length > 0 || peutRelancer) && <div className="flex flex-wrap items-center gap-2">
            {lienApplication && <LinkButton href={lienApplication} variant="primary" target="_blank" rel="noopener noreferrer">Ouvrir l’application</LinkButton>}
            {app.address && <LinkButton href={lien(`/applications/${app.id}`)} variant="secondary">Versions et historique</LinkButton>}
            {actions.length > 0 && <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="secondary" disabled={actif || !disponible}>Actions<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
              <DropdownMenu.Content>
                {actions.filter((action) => action !== "remove").map((action) => (
                  <DropdownMenu.Item key={action} onClick={() => {
                    if (action === "restore" || action === "reset-access") proposer(action);
                    else void executer(envoyer(action), "Opération programmée");
                  }}>{COMMANDES[action]}</DropdownMenu.Item>
                ))}
                {actions.includes("remove") && <>
                  {actions.length > 1 && <DropdownMenu.Separator />}
                  <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => proposer("remove")}>Retirer</DropdownMenu.Item>
                </>}
              </DropdownMenu.Content>
            </DropdownMenu>}
            {peutRelancer && <Button variant="secondary" disabled={Boolean(refusRelance)}
              aria-describedby={refusRelance ? explicationRelance : undefined}
              onClick={() => void executer(envoyer("retry"), "Opération programmée")}>{COMMANDES.retry}</Button>}
          </div>}
          {peutRelancer && refusRelance && <p id={explicationRelance} className="m-0 text-sm text-kumo-subtle">{refusRelance}</p>}
        </LayerCard.Primary>
      </LayerCard>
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

function AccesDisponible({ app, lire }: { app: ApplicationInstallee; lire: () => Promise<unknown> }) {
  const echeance = app.access_expires_at;
  const [expire, setExpire] = useState(false);
  useEffect(() => {
    if (!echeance) return;
    const timer = setTimeout(() => setExpire(true), Math.max(0, Date.parse(echeance) - Date.now()));
    return () => clearTimeout(timer);
  }, [echeance]);
  if (expire || (echeance && Date.parse(echeance) <= Date.now())) return null;
  return <Banner className={EMPILEE} variant="secondary"
    description={<>
      <h4 className="m-0 text-base font-medium">{app.initial_access_available ? "Tout est prêt" : "Nouvel accès disponible"}</h4>
      {echeance && <span>L’accès expire <time dateTime={echeance}>{quandExact(echeance).replace(/^(?=\d)/, "le ")}</time>.</span>}
    </>}
    action={<BoutonEnvoi variant="secondary" envoyer={lire}>Afficher l’accès</BoutonEnvoi>} />;
}

function CopieAcces({ acces }: { acces: AccesApplication }) {
  const [message, setMessage] = useState<ReactNode>();
  const premier = useRef<HTMLButtonElement>(null);
  useEffect(() => { premier.current?.focus(); }, []);
  return (
    <>
      <p className="m-0 text-sm text-kumo-subtle">Copiez cet accès avant de quitter la page. Changez le mot de passe à la première connexion.</p>
      <div className="flex flex-wrap gap-2">
        {(["login", "password"] as const).map((champ) => <Button key={champ} size="sm" variant="secondary"
          ref={champ === "login" ? premier : undefined} onClick={async (e) => {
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
