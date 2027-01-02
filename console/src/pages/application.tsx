/** Une application sur un serveur : ce qui s’y passe, ses mises à jour et son historique. */
import { source } from "@donnees";
import { Banner, Button, DropdownMenu, Link, LinkButton } from "@cloudflare/kumo";
import { ArrowSquareOutIcon, CaretDownIcon, CheckCircleIcon, ClockCounterClockwiseIcon, FloppyDiskIcon, LockSimpleIcon, LockSimpleOpenIcon, TrashIcon, WarningOctagonIcon } from "@phosphor-icons/react";
import { useCallback, useState } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { CommandeApplication, DetailApplication } from "../api/types.ts";
import { Carte, ChampConfirmation, Confirmation, Copiable, Details, EnTete, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer, annoncerAnnulable } from "../messages.ts";
import { Attente } from "../reglages/communs.tsx";
import { aller, lien } from "../route.ts";
import { dateAjout, heureDe } from "../temps.ts";
import { CatalogueRefuse } from "./applications-installees.tsx";
import { Introuvable } from "./introuvable.tsx";
import { Agir, BadgeApplication, BadgeBase, Empreinte, Etapes, FenetreJournal, FenetreRetour, Nouveautes, dite } from "./pieces-application.tsx";
import { EMPILEE } from "./pieces-fiche.tsx";
import { etatDe, raconter, retourDe } from "./suivi-application.ts";

type Fenetre = "retour" | "journal" | "remettre" | "retirer" | "maintenant" | "sauvegarder" | null;
type Ouvrir = (fenetre: Fenetre) => void;
const INDISPONIBLE = "Le serveur n’est pas disponible.";

export function FicheApplicationInstallee({ id }: { id: string }) {
  const lire = useCallback(() => source.application(id), [id]);
  const { donnees: app, erreur } = useLecture(lire, 3000);
  if (!app) {
    return erreur instanceof ErreurApi && erreur.statut === 404 ? <Introuvable />
      : <Page><Attente erreur={erreur} />{erreur && <Button variant="secondary" onClick={invalider}>Réessayer</Button>}</Page>;
  }
  return <Contenu app={app} erreur={erreur} />;
}

function Contenu({ app, erreur }: { app: DetailApplication; erreur: Error | undefined }) {
  const moi = useMoi();
  const [fenetre, ouvrir] = useState<Fenetre>(null);
  const [mot, setMot] = useState("");
  const fermer = () => { ouvrir(null); setMot(""); };
  const etat = etatDe(app);
  const occupe = etat === "cours";
  const retiree = app.operation === "remove" && app.status === "success";
  const adresse = app.address && /^https?:\/\//i.test(app.address) ? app.address : null;
  const fermee = occupe ? "L’application est fermée pendant l’opération." : etat === "arretee" ? "L’application est arrêtée." : undefined;
  const raison = occupe ? "Une opération est en cours." : app.ready ? undefined : INDISPONIBLE;
  const commander = async (commande: CommandeApplication, corps?: { confirm?: string; version?: string }) => {
    await source.commanderApplication(app.id, commande, corps);
    invalider();
    annoncer("Opération programmée");
  };
  const serveur = lien(app.host.kind === "devices" ? `/appareils/${app.host.id}` : "/reglages/serveurs-existants");

  return (
    <Page className="@container">
      <EnTete titre={app.name} {...(retiree ? {} : { etiquette: <BadgeApplication app={app} /> })}
        texte={<span className="inline-flex flex-wrap items-center gap-x-2"><span>Sur {app.host.name}</span>{app.address && <Copiable valeur={app.address} />}</span>}
        actions={app.address && <>
          {adresse && (fermee ? <Button variant="secondary" icon={ArrowSquareOutIcon} disabled title={fermee}>Ouvrir l’application</Button>
            : <LinkButton variant="secondary" icon={ArrowSquareOutIcon} href={adresse} target="_blank" rel="noopener noreferrer">Ouvrir l’application</LinkButton>)}
          {(raison || !peut(moi, "applications.write") ? <Agir variant="secondary" raison={raison}>Actions<CaretDownIcon size={12} /></Agir> : (
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button variant="secondary">Actions<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
              <DropdownMenu.Content className="min-w-64">
                <DropdownMenu.Item icon={FloppyDiskIcon} onClick={() => ouvrir("sauvegarder")}>Sauvegarder maintenant…</DropdownMenu.Item>
                <DropdownMenu.Item icon={ClockCounterClockwiseIcon} disabled={app.previous.length === 0 || etat === "arretee"} onClick={() => ouvrir("retour")}>Revenir à une version précédente…</DropdownMenu.Item>
                <DropdownMenu.Separator />
                <DropdownMenu.Item icon={TrashIcon} variant="danger" onClick={() => ouvrir("retirer")}>Retirer du serveur…</DropdownMenu.Item>
              </DropdownMenu.Content>
            </DropdownMenu>
          ))}
        </>} />

      {erreur && <Banner className="mb-4" variant="alert" title="La fiche n’a pas pu être actualisée" description={erreur.message} />}
      <CatalogueRefuse catalogue={app.catalogue} />
      <div className="grid items-start gap-5 @min-[980px]:grid-cols-[minmax(0,1fr)_340px]">
        <div className="flex min-w-0 flex-col gap-5">
          {retiree ? <Banner variant="default" title="Cette application a été retirée du serveur" description="Ses données et ses sauvegardes sont conservées." />
            : <Situation app={app} ouvrir={ouvrir} commander={commander} />}
          {app.address && !retiree && <MisesAJour app={app} occupe={occupe} />}
          <Historique app={app} />
        </div>
        <Carte titre="Détails">
          <Details lignes={[
            { libelle: "Version", valeur: <span className="chiffres">{app.version}</span> },
            ...(app.release.published_at ? [{ libelle: "Publiée", valeur: dateAjout(`${app.release.published_at}T12:00:00`).replace(/ à .*/, "").replace(/^./, (c) => c.toUpperCase()) }] : []),
            ...(app.release.digest ? [{ libelle: "Empreinte", valeur: <Empreinte valeur={app.release.digest} /> }] : []),
            { libelle: "Serveur", valeur: <Link href={serveur}>{app.host.name}</Link> },
            { libelle: "Sauvegarde", valeur: app.last_backup_at ? dite(app.last_backup_at) : "Aucune" },
          ]} />
        </Carte>
      </div>

      <FenetreRetour app={app} ouvert={fenetre === "retour"} fermer={fermer} />
      <FenetreJournal app={app} ouvert={fenetre === "journal"} fermer={fermer} />
      <Confirmation ouvert={fenetre === "maintenant"} fermer={fermer} titre={`Mettre à jour vers la ${app.available?.version ?? ""} ?`} action="Mettre à jour" bloque={!app.available}
        texte={`${app.name} sera coupé deux à trois minutes sur ${app.host.name}. Une sauvegarde est faite avant, et remise si l’application ne répond pas.`}
        surAction={() => commander("update", app.available ? { version: app.available.version } : {})} />
      <Confirmation ouvert={fenetre === "sauvegarder"} fermer={fermer} titre="Sauvegarder maintenant ?" action="Sauvegarder"
        texte="L’application est coupée le temps de copier ensemble la base et les fichiers." surAction={() => commander("backup")} />
      <Confirmation ouvert={fenetre === "remettre"} fermer={fermer} titre={`Remettre ${app.name} en service ?`} action="Remettre en service"
        texte={`L’application redémarre en ${app.version}. Si une opération s’est arrêtée avant la fin, la copie faite juste avant est d’abord restaurée.`} surAction={() => commander("recover")} />
      <Confirmation ouvert={fenetre === "retirer"} fermer={fermer} danger titre={`Retirer ${app.name} de ${app.host.name} ?`} action="Retirer" bloque={mot !== app.application}
        texte="L’application est arrêtée et son adresse fermée. Ses données et ses sauvegardes restent sur le serveur."
        surAction={async () => { await commander("remove", { confirm: mot }); aller("/applications"); }}>
        <ChampConfirmation mot={app.application} valeur={mot} surSaisie={setMot} />
      </Confirmation>
    </Page>
  );
}

/* --------------------------------------------------------------- Ce qui se passe maintenant */

function titreEnCours(app: DetailApplication): string {
  const vers = app.target_version ?? app.version;
  switch (app.operation) {
    case "install": return `Installation de la ${app.version}`;
    case "update": return `Mise à jour vers la ${vers}`;
    case "rollback": return `Retour à la ${vers}`;
    case "restore": return app.target_version ? `Retour à la ${vers}` : "Restauration de la sauvegarde";
    case "backup": return "Sauvegarde";
    case "recover": return "Remise en service";
    case "reset-access": return "Réinitialisation de l’accès";
    case "remove": return "Retrait";
  }
}

const OBJETS: Record<DetailApplication["operation"], (vers: string) => string> = {
  install: () => "L’installation a échoué", update: (v) => `La mise à jour vers la ${v} a échoué`, rollback: (v) => `Le retour à la ${v} a échoué`,
  restore: () => "La restauration a échoué", backup: () => "La sauvegarde a échoué", recover: () => "La remise en service a échoué",
  "reset-access": () => "La réinitialisation de l’accès a échoué", remove: () => "Le retrait a échoué",
};

function Situation({ app, ouvrir, commander }: { app: DetailApplication; ouvrir: Ouvrir; commander: (commande: CommandeApplication) => Promise<void> }) {
  const etat = etatDe(app);
  const neuve = app.available;
  const raison = app.ready ? undefined : INDISPONIBLE;
  const journal = <Button size="sm" variant="secondary" onClick={() => ouvrir("journal")}>Voir le journal</Button>;
  const icone = <WarningOctagonIcon size={18} weight="fill" />;
  const relancer = <Agir variant="secondary" size="sm" raison={raison} onClick={() => void executer(commander("retry"), "Installation relancée")}>Relancer l’installation</Agir>;
  const visee = app.target_version ?? app.version;

  if (etat === "cours") return (
    <Carte titre={titreEnCours(app)}>
      <div className="flex flex-col gap-4" role="status">
        <Etapes app={app} />
        <p className="m-0 text-base text-pretty text-kumo-subtle">{app.status === "pending" ? "L’opération attend son tour. Vous pouvez quitter cette page."
          : retourDe(app.steps) ? "Aucune donnée n’est perdue : l’application est restée fermée pendant l’opération."
            : app.operation === "install" ? "L’adresse ouvre après le contrôle. Vous pouvez quitter cette page."
              : app.operation === "reset-access" ? "Vous pouvez quitter cette page." : "L’application est fermée pendant l’opération. Vous pouvez quitter cette page."}</p>
      </div>
    </Carte>
  );
  if (etat === "interrompue") return (
    <Banner variant="error" icon={icone} title="Opération interrompue"
      description={<span className="block">TWT Deploy a redémarré pendant l’opération. L’application est peut-être arrêtée.
        <span className="mt-3 flex flex-wrap gap-2">{app.operation === "install" ? relancer : app.address && <Agir variant="primary" size="sm" raison={raison} onClick={() => ouvrir("remettre")}>Remettre en service</Agir>}{journal}</span></span>} />
  );
  if (etat === "arretee") return (
    <Banner variant="error" icon={icone} title={`${app.name} est arrêté sur ${app.host.name}`}
      description={<span className="block">{OBJETS[app.operation](visee)} et la {app.version} n’a pas pu être remise. Sa copie est gardée sur le serveur. Corrigez la cause indiquée dans le journal, puis restaurez-la.
        <span className="mt-3 flex flex-wrap gap-2"><Agir variant="primary" size="sm" raison={raison} onClick={() => ouvrir("remettre")}>Restaurer la sauvegarde</Agir>{journal}</span></span>} />
  );
  const remise = retourDe(app.steps) === "ok";
  return (
    <>
      {etat === "echec" && (
        <Banner variant="error" icon={icone} title={OBJETS[app.operation](visee)}
          description={<span className="block">{remise ? `La ${app.version} et ses données ont été remises, sans perte\u00a0: l’adresse était fermée.` : "Le journal indique ce qui s’est passé."}{app.operation === "update" && ` La ${visee} ne sera pas réinstallée seule.`}
            <span className="mt-3 flex flex-wrap gap-2">{app.operation === "install" ? relancer : app.operation === "update" && neuve && !app.kept
              && <Agir variant="secondary" size="sm" raison={raison} onClick={() => ouvrir("maintenant")}>{neuve.version === visee ? "Réessayer" : `Mettre à jour vers la ${neuve.version}`}</Agir>}{journal}</span></span>} />
      )}
      {app.kept && (
        <Banner variant="default" className={EMPILEE} icon={<LockSimpleIcon size={18} />} title={`Cette application reste sur la ${app.version}`} description="Les corrections de sécurité ne sont plus proposées non plus."
          action={<Agir size="sm" variant="secondary" icon={LockSimpleOpenIcon} onClick={() => garder(app, false)}>Ne plus conserver</Agir>} />
      )}
      {neuve && !app.kept && !(etat === "echec" && app.operation === "update") && app.address && (
        <Carte titre={`Version ${neuve.version}`} commande={neuve.changes_data ? <BadgeBase /> : undefined}>
          {neuve.notes && <Nouveautes liste={neuve.notes.fr} />}
          {neuve.changes_data && <p className="mt-3 mb-0 text-base text-pretty text-kumo-subtle">Une fois l’application rouverte, revenir à la {app.version} demandera de restaurer la sauvegarde.</p>}
          <div className="mt-4"><Agir variant="primary" raison={raison} onClick={() => ouvrir("maintenant")}>Mettre à jour maintenant</Agir></div>
        </Carte>
      )}
    </>
  );
}

/* ------------------------------------------------------------------- Mises à jour */

const regler = (app: DetailApplication, kept: boolean) => source.garderVersion(app.id, kept).then(invalider);

function garder(app: DetailApplication, kept: boolean) {
  const echec = (erreur: Error) => annoncer("La demande n’a pas abouti", erreur.message, "error");
  void regler(app, kept).then(() => annoncerAnnulable(kept ? `Version ${app.version} conservée` : "Version libérée",
    kept ? "Aucune version plus récente ne sera installée." : "Les nouvelles versions sont de nouveau proposées.",
    () => void regler(app, !kept).catch(echec)), echec);
}

function MisesAJour({ app, occupe }: { app: DetailApplication; occupe: boolean }) {
  return (
    <Carte titre="Mises à jour">
      <Details lignes={[
        { libelle: "Installation", valeur: "À la main" },
        { libelle: "Dernière lecture du catalogue", valeur: app.catalogue.read_at ? dite(app.catalogue.read_at) : "Catalogue installé avec TWT Deploy" },
      ]} />
      {!app.kept && (
        <div className="mt-4 border-t border-kumo-hairline pt-4">
          <Agir size="sm" variant="secondary" icon={LockSimpleIcon} raison={occupe ? "Une opération est en cours." : undefined} onClick={() => garder(app, true)}>Rester sur la {app.version}</Agir>
        </div>
      )}
    </Carte>
  );
}

/* --------------------------------------------------------------------- Historique */

function Historique({ app }: { app: DetailApplication }) {
  if (!app.history.length) return null;
  return (
    <Carte titre="Historique" corps="p-0">
      <ol className="m-0 list-none p-0">
        {app.history.map((e) => {
          const { titre, detail } = raconter(e);
          const reglage = e.operation === "keep" || e.operation === "release";
          return (
            <li key={e.id} className="flex gap-3 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
              <span className="flex h-5.5 w-4 shrink-0 items-center">
                {reglage ? <span className="mx-auto size-1.5 rounded-full bg-kumo-fill" aria-hidden />
                  : e.status === "success" ? <CheckCircleIcon size={16} weight="fill" className="text-kumo-success" aria-label="Réussi" />
                    : <WarningOctagonIcon size={16} weight="fill" className="text-kumo-danger" aria-label="Échec" />}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-base text-kumo-default">{titre}</span>
                {detail && <span className="block text-sm text-pretty text-kumo-subtle">{detail}</span>}
                <span className="block text-sm text-kumo-subtle">{dite(e.ended_at)}{e.actor && `, ${e.actor}`}</span>
              </span>
            </li>
          );
        })}
      </ol>
    </Carte>
  );
}
