import { source } from "@donnees";
import { Badge, Banner, Button, Collapsible, DropdownMenu, InputArea, LinkButton, Loader, Radio, Select, Switch, Table, Tabs, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, CaretDownIcon, CaretRightIcon, ClockIcon, DownloadSimpleIcon, EraserIcon, FloppyDiskIcon, HeartbeatIcon, LifebuoyIcon, PowerIcon, StopIcon, TrashIcon,
  WarningIcon, WarningOctagonIcon,
} from "@phosphor-icons/react";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import type {
  ActionAppareil, AffectationWindows, CommandesAnsible, CorrectionEtat, DemandeEnAttente, DerniereOperation, DisqueAppareil, EtatAppareil, FicheAppareil, HistoriqueAppareil, Inventaire, Moi, ReglagesAppareil,
} from "../api/types.ts";
import { Aide, BadgeEtat, BadgeIssue, Carte, Copiable, Details, ETATS, GENRES, Page, de, iconeAppareil, nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { disqueSysteme, lignesPartitions, memoire, santeDisque, taille, testsDe, typeDisque, type Sante } from "../releve.ts";
import { aller, lien, useRoute } from "../route.ts";
import { dateAjout, dateListe, depuis, quandExact } from "../temps.ts";
import { FenetreAction, disquesVisables, type DemandeAction, type NomAction } from "./actions.tsx";
import { ApplicationsCible } from "./applications.tsx";
import { estInstallable, nomSysteme, presenceDe, suiviDe } from "./appareils.tsx";
import { Introuvable } from "./introuvable.tsx";
import { BoutonEnvoi, EMPILEE } from "./pieces-fiche.tsx";
import { ARCHITECTURES, Schema } from "./schema.tsx";
import { BanniereWindows, ancienSysteme } from "./windows.tsx";

const ONGLETS = [
  { value: "", label: "Vue d’ensemble" },
  { value: "materiel", label: "Matériel" },
  { value: "disques", label: "Disques" },
  { value: "activite", label: "Activité" },
  { value: "reglages", label: "Réglages" },
];

export const estOnglet = (valeur: string) => ONGLETS.some((o) => o.value === valeur);

/** Un onglet sans aucun contenu permis au compte n’est pas montré. */
const ongletsPermis = (moi: Moi | undefined) =>
  ONGLETS.filter((o) => {
    if (o.value === "activite") return peut(moi, "activity.read");
    if (o.value === "reglages") return peut(moi, "devices.write") || peut(moi, "devices.delete") || peut(moi, "deployments.write") || peut(moi, "ansible.run");
    return true;
  });

export function Fiche({ id }: { id: string }) {
  const moi = useMoi();
  const { segments } = useRoute();
  const lireFiche = useCallback(() => source.fiche(id), [id]);
  const lireHistorique = useCallback(() => source.historique(id), [id]);
  const { donnees, erreur } = useLecture(lireFiche, 5000);
  // L’historique ne sert qu’à ces deux onglets : inutile de le relire sur les autres.
  const avecHistorique = segments[2] === "disques" || segments[2] === "activite";
  const historique = useLecture(avecHistorique ? lireHistorique : null, 5000);
  const lireWindows = useCallback(() => source.affectationWindows(id), [id]);
  const auRepos = donnees?.display_state === "pret" || donnees?.display_state === "installe";
  const windows = useLecture(auRepos && peut(moi, "deployments.write") ? lireWindows : null, 5000);

  if (erreur instanceof ErreurApi && erreur.statut === 404) return <Introuvable />;
  if (!donnees)
    return (
      <Page>
        {erreur ? <p role="alert" className="m-0 text-base text-kumo-default">{erreur.message}</p> : <div className="flex justify-center py-14"><Loader aria-label="Chargement de la fiche" /></div>}
      </Page>
    );
  return <VueFiche moi={moi} fiche={donnees} historique={historique.donnees} erreur={erreur ?? (avecHistorique ? historique.erreur : undefined)} windows={auRepos ? windows.donnees?.assignment : null} onglet={segments[2] ?? ""} />;
}

export function VueFiche({ moi, fiche: a, historique, windows, erreur, onglet: demande }: {
  moi: Moi | undefined;
  fiche: FicheAppareil;
  historique: HistoriqueAppareil | undefined;
  windows?: AffectationWindows["assignment"] | undefined;
  erreur?: Error | undefined;
  onglet: string;
}) {
  const ouverts = ongletsPermis(moi);
  const onglet = ouverts.some((o) => o.value === demande) ? demande : "";
  const suivi = peut(moi, "activity.read") ? suiviDe(a) : undefined;
  const [action, setAction] = useState<{ nom: NomAction; reparer?: string | undefined } | null>(null);
  const agir = (nom: NomAction, reparer?: string) => setAction({ nom, reparer });
  // La fenêtre suit la dernière lecture de la fiche : ses disques, son nom, son état.
  const demandee = useMemo<DemandeAction | null>(() => {
    if (action === null) return null;
    const { nom, reparer } = action;
    return nom === "supprimer" ? { nom, appareils: [a] } : nom === "effacer" ? { nom, appareil: a, reparer } : { nom, appareil: a };
  }, [action, a]);
  const onglets = useRef<HTMLDivElement>(null);
  // Kumo ne fait défiler ses onglets qu’au clic : sur petit écran, l’onglet de la page ouverte resterait sous la flèche.
  // La position de défilement appartient au DOM, et la liste n’est défilable qu’une fois mesurée par Kumo.
  useEffect(() => {
    const liste = onglets.current?.querySelector("[role=tablist]");
    if (!liste) return;
    const observateur = new ResizeObserver(() => liste.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" }));
    observateur.observe(liste);
    return () => observateur.disconnect();
  }, [onglet]);

  return (
    <>
      <div className="sticky top-0 z-10 flex shrink-0 flex-wrap items-center gap-x-4 gap-y-2 border-b border-kumo-hairline bg-kumo-canvas px-4 py-2.5 md:px-8">
        <div ref={onglets} className="-m-1 min-w-0 max-w-full overflow-x-auto p-1 [scrollbar-width:none]" data-debord>
          <Tabs tabs={ouverts} value={onglet} onValueChange={(v) => aller(`/appareils/${a.id}${v ? `/${v}` : ""}`)} />
        </div>
        <div className="ml-auto flex gap-2 whitespace-nowrap max-sm:w-full max-sm:[&>*]:grow max-sm:[&>*]:justify-center">
          <MenuActions a={a} agir={agir} />
          {suivi ? (
            <LinkButton href={lien(`/appareils/${a.id}/${suivi.vers}`)} variant="primary">{suivi.titre}</LinkButton>
          ) : estInstallable(a) && peut(moi, "deployments.write") ? (
            <LinkButton href={lien(`/appareils/${a.id}/installer`)} variant="primary" icon={DownloadSimpleIcon}>Installer un système</LinkButton>
          ) : null}
        </div>
      </div>

      <Page>
        <h1 className="sr-only">{nomAppareil(a)}</h1>
        {erreur && <Banner className="mb-4" variant="alert" title="La fiche n’a pas pu être actualisée" description={erreur.message} />}
        <Situation a={a} moi={moi} windows={windows} agir={agir} />
        {onglet === "" && <VueEnsemble a={a} moi={moi} />}
        {onglet === "materiel" && <Materiel a={a} moi={moi} />}
        {onglet === "disques" && <Disques a={a} historique={historique} agir={agir} />}
        {onglet === "activite" && <Activite a={a} moi={moi} historique={historique} />}
        {onglet === "reglages" && <Reglages a={a} moi={moi} agir={agir} />}
      </Page>
      <FenetreAction demande={demandee} fermer={() => setAction(null)} />
    </>
  );
}

/* ------------------------------------------------------------------------ Actions */

/** Les actions que le serveur accorde au compte ; celles que l’état refuse restent visibles, grisées. */
function MenuActions({ a, agir }: { a: FicheAppareil; agir: (nom: NomAction) => void }) {
  const { actions, presence } = a;
  const secours = presence?.kind === "rescue";
  const entrees: { nom: NomAction; libelle: string; icone: typeof PowerIcon; acces: ActionAppareil | null; separe?: boolean; danger?: boolean }[] = [
    { nom: "redemarrer", libelle: "Redémarrer…", icone: ArrowClockwiseIcon, acces: actions.reboot },
    { nom: "arreter", libelle: "Arrêter…", icone: StopIcon, acces: actions.shutdown },
    { nom: "inventaire", libelle: "Refaire l’inventaire…", icone: ArrowClockwiseIcon, acces: actions.rediscover },
    secours
      ? { nom: "quitter-secours", libelle: "Quitter le mode récupération…", icone: LifebuoyIcon, acces: actions.rescue_exit }
      : { nom: "secours", libelle: "Démarrer en mode récupération…", icone: LifebuoyIcon, acces: actions.rescue },
    { nom: "tester", libelle: "Tester les disques…", icone: HeartbeatIcon, acces: actions.disktest, separe: true },
    { nom: "effacer", libelle: "Effacer des disques…", icone: EraserIcon, acces: actions.wipe, danger: true },
    { nom: "modele", libelle: "Enregistrer comme modèle…", icone: FloppyDiskIcon, acces: actions.save_model, separe: true },
  ];
  const permises = entrees.filter((e) => e.acces !== null);
  if (!permises.length) return null;
  return (
    <DropdownMenu>
      <DropdownMenu.Trigger render={<Button variant="secondary" disabled={!permises.some((e) => e.acces?.allowed)}><PowerIcon size={16} />Actions<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
      <DropdownMenu.Content className="min-w-72">
        {permises.map((e, i) => (
          <Entree key={e.nom} separe={Boolean(e.separe) && i > 0}>
            <DropdownMenu.Item icon={e.icone} {...(e.danger ? { variant: "danger" as const } : {})} disabled={!e.acces?.allowed} onClick={() => agir(e.nom)}>{e.libelle}</DropdownMenu.Item>
          </Entree>
        ))}
      </DropdownMenu.Content>
    </DropdownMenu>
  );
}

function Entree({ separe, children }: { separe: boolean; children: ReactNode }) {
  return <>{separe && <DropdownMenu.Separator />}{children}</>;
}

/* ---------------------------------------------------------------------- Situation */

const DEMANDES: Record<DemandeEnAttente["kind"], { titre: string; explication: string }> = {
  reboot: { titre: "Redémarrage demandé", explication: "S’il ne redémarre pas dans quelques minutes, faites-le à la main." },
  shutdown: { titre: "Arrêt demandé", explication: "S’il reste allumé, éteignez-le à la main." },
  rediscover: { titre: "Inventaire demandé", explication: "S’il n’a pas redémarré tout seul, redémarrez-le à la main." },
  rescue: { titre: "Mode récupération demandé", explication: "S’il n’a pas redémarré tout seul, redémarrez-le à la main." },
};

const PHASES: Record<DemandeEnAttente["phase"], string> = {
  queued: "La commande attend le service de traitement.",
  sending: "Le serveur contacte l’appareil.",
  waiting_device: "L’appareil recevra l’instruction à son prochain contact.",
  sent: "Commande envoyée. La console ne reçoit pas de confirmation de l’appareil : sans réaction, faites-le à la main.",
  failed: "Elle n’a pas pu être transmise à l’appareil.",
};

/** Ce qui se passe maintenant, et quoi faire. Une seule bannière à la fois. */
function Situation({ a, moi, windows, agir }: { a: FicheAppareil; moi: Moi | undefined; windows: AffectationWindows["assignment"] | undefined; agir: (nom: NomAction) => void }) {
  const demande = a.pending_request;
  const nature = a.last_operation?.kind;
  const rate = a.last_operation?.outcome === "failed" ? nature : undefined;
  const prevu = a.planned_system ?? a.system;
  const activite = peut(moi, "activity.read");
  const bouton = (vers: string, libelle: string, discret = false) => (
    <LinkButton href={lien(`/appareils/${a.id}/${vers}`)} size="sm" variant={discret ? "ghost" : "secondary"}>{libelle}</LinkButton>
  );
  const suivre = activite ? bouton("suivi", "Suivre") : undefined;
  const corriger = a.actions.correct_status?.allowed ? bouton("reglages", "Corriger son état") : undefined;
  const commande = (permise: ActionAppareil | null, nom: NomAction, libelle: string) =>
    permise?.allowed ? <Button size="sm" variant="secondary" onClick={() => agir(nom)}>{libelle}</Button> : null;
  const inventorier = commande(a.actions.rediscover, "inventaire", "Refaire l’inventaire");

  let banniere: ReactNode = null;
  if (a.display_state === "echec" && (rate === "wipe" || rate === "disktest"))
    banniere = (
      <Banner className={EMPILEE} variant="error" icon={<WarningOctagonIcon size={18} weight="fill" />} title={rate === "wipe" ? "L’effacement a échoué" : "Le test des disques a échoué"}
        description="L’appareil a signalé une erreur. Regardez le journal avant de recommencer."
        action={<>{activite && bouton("operation", "Comprendre", true)}{commande(rate === "wipe" ? a.actions.wipe : a.actions.disktest, rate === "wipe" ? "effacer" : "tester", "Recommencer")}</>} />
    );
  else if (a.display_state === "inconnu" && nature === "wipe")
    banniere = (
      <Banner className={EMPILEE} variant="alert" icon={<WarningOctagonIcon size={18} />} title="L’effacement s’est-il terminé ?"
        description="Le suivi a été clôturé avant la fin. Regardez l’écran de l’appareil, puis corrigez son état." action={corriger} />
    );
  else if (a.display_state === "echec" && rate !== "install")
    banniere = (
      <Banner className={EMPILEE} variant="error" icon={<WarningOctagonIcon size={18} weight="fill" />} title="La dernière opération a échoué"
        description="Regardez l’activité de l’appareil avant de recommencer." action={activite ? bouton("activite", "Voir l’activité") : undefined} />
    );
  else if (a.display_state === "echec")
    banniere = (
      <Banner className={EMPILEE} variant="error" icon={<WarningOctagonIcon size={18} weight="fill" />} title={`L’installation${prevu ? ` ${de(nomSysteme(prevu))}` : ""} a échoué`}
        description="L’appareil a signalé une erreur. Refaites l’inventaire, puis relancez l’installation."
        action={<>{activite && bouton("suivi", "Comprendre", true)}{inventorier}</>} />
    );
  else if (a.display_state === "inconnu")
    banniere = (
      <Banner className={EMPILEE} variant="alert" icon={<WarningOctagonIcon size={18} />} title="Comment cette installation s’est-elle terminée ?"
        description="Le suivi a été clôturé avant la fin. Regardez l’écran de l’appareil, puis indiquez ce que vous y voyez. S’il annonce lui-même la fin, elle sera enregistrée." action={corriger} />
    );
  else if (a.display_state === "programmee")
    banniere = (
      <Banner className={EMPILEE} variant="alert" icon={<ClockIcon size={18} />} title={`${prevu ? nomSysteme(prevu) : "Un système"} sera installé au prochain démarrage`}
        description="Démarrez l’appareil par le réseau, ou redémarrez-le. Rien n’est effacé avant." action={suivre} />
    );
  else if (a.display_state === "installation")
    banniere = (
      <Banner className={EMPILEE} icon={<DownloadSimpleIcon size={18} />} title={`${prevu ? nomSysteme(prevu) : "Le système"} s’installe`} description="L’appareil reçoit son système." action={suivre} />
    );
  // Tant que la demande d’inventaire n’est pas partie, ou si elle a raté, c’est elle qu’il faut dire.
  else if (a.display_state === "inventaire" && !(demande && ["queued", "sending", "failed"].includes(demande.phase)))
    banniere = <Banner title="TWT Deploy lit le matériel de cet appareil" description="S’il n’a pas redémarré tout seul, redémarrez-le à la main. La lecture prend ensuite une à deux minutes." />;
  else if (a.display_state === "effacement")
    banniere = <Banner className={EMPILEE} variant="alert" title={a.last_operation?.outcome === "pending" ? "Effacement des disques en attente du démarrage" : "Effacement des disques en cours"}
      description="Si l’appareil n’a pas redémarré tout seul, redémarrez-le à la main. L’effacement ne s’annule pas." />;
  else if (a.display_state === "diagnostic")
    banniere = <Banner className={EMPILEE} title={a.last_operation?.outcome === "pending" ? "Test des disques en attente du démarrage" : "Test des disques en cours"}
      description="Si l’appareil n’a pas redémarré tout seul, redémarrez-le à la main. Vous pouvez déjà préparer l’installation : elle attendra la fin du test."
      action={<>
        {a.actions.cancel_disktest?.allowed && <BoutonEnvoi variant="ghost" envoyer={() => executer(source.annulerTest(a.id), "Test annulé", nomAppareil(a))}>Annuler le test</BoutonEnvoi>}
        {peut(moi, "deployments.write") && bouton("installer", "Préparer l’installation")}
      </>} />;
  else if (a.display_state === "aInventorier")
    banniere = <Banner className={EMPILEE} variant="alert" title="Le matériel de cet appareil n’est pas connu" description="Il a été vu sur le réseau. Refaites l’inventaire avant de l’installer." action={inventorier ?? undefined} />;
  else if (a.display_state === "attendu")
    banniere = <Banner title="Cet appareil n’a pas encore démarré par le réseau" description="Allumez-le et choisissez « Network Boot » dans son menu de démarrage. Son matériel s’affichera ici." />;
  else if (demande) {
    const { titre, explication } = DEMANDES[demande.kind];
    const finie = demande.phase === "sent" || demande.phase === "failed";
    banniere = (
      <Banner className={EMPILEE} variant={demande.phase === "failed" ? "error" : "default"} icon={<ClockIcon size={18} />} title={titre}
        description={finie ? PHASES[demande.phase] : `${PHASES[demande.phase]} ${explication}`}
        action={<>
          {demande.job_id && peut(moi, "jobs.read") && <LinkButton href={lien(`/activite/serveur/${demande.job_id}`)} size="sm" variant="ghost">Voir la tâche</LinkButton>}
          {demande.cancellable && peut(moi, "devices.power") && <BoutonEnvoi variant="secondary" envoyer={() => executer(source.annulerDemande(a.id), "Demande annulée", nomAppareil(a))}>Annuler la demande</BoutonEnvoi>}
        </>} />
    );
  } else if (a.presence?.kind === "rescue")
    banniere = <Banner className={EMPILEE} icon={<LifebuoyIcon size={18} />} title="Mode récupération" description="L’appareil lance le système de secours à chaque démarrage par le réseau." action={commande(a.actions.rescue_exit, "quitter-secours", "Quitter ce mode") ?? undefined} />;
  // Une fois l’appareil noté installé, le premier démarrage n’est plus une nouvelle, sauf si la fiche garde l’ancien système.
  else if (windows && !(windows.first_boot && a.display_state === "installe" && !ancienSysteme(a))) banniere = <BanniereWindows a={a} affectation={windows} />;

  const Icone = iconeAppareil(a);
  const presence = presenceDe(a.presence);
  return (
    <div className="mb-5 flex flex-col gap-4">
      {banniere}
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-xl bg-kumo-base px-4 py-2.5 ring ring-kumo-hairline">
        <Icone size={18} className="shrink-0 text-kumo-subtle" />
        <span className="chiffres text-base font-semibold text-kumo-default">Appareil {a.number}</span>
        <span className="text-base font-medium text-kumo-default">{a.model ? `${a.vendor} ${a.model}` : "Modèle encore inconnu"}</span>
        <BadgeEtat etat={a.display_state} />
        {presence && (
          <span className="flex items-center gap-1 text-sm text-kumo-default">
            {presence}
            <Aide sujet="présence de l’appareil">
              {a.presence?.kind === "rescue" ? "Au démarrage par le réseau, il lance le système de secours de TWT Deploy."
                : a.presence?.kind === "waiting" ? "TWT Deploy a démarré un petit système qui attend vos instructions. Passé ce délai, il éteint l’appareil."
                  : "TWT Deploy ne l’entend plus : il s’est sans doute éteint après l’attente. Rallumez-le pour continuer."}
            </Aide>
          </span>
        )}
        {a.actions.identify?.allowed && (
          <BoutonEnvoi variant="secondary" envoyer={() => executer(source.identifier(a.id), "Bandeau demandé", `L’écran de l’appareil ${a.number} l’affiche dans quelques secondes, pendant une minute.`)}>Identifier</BoutonEnvoi>
        )}
        {a.ip && <Copiable valeur={a.ip} />}
        <span className="ml-auto text-sm text-kumo-subtle max-sm:ml-0" title={a.last_boot_at ? quandExact(a.last_boot_at) : "Cet appareil n’a pas encore démarré par le réseau"}>
          {a.last_boot_at ? `Dernier démarrage par le réseau ${depuis(a.last_boot_at)}` : `Ajouté ${dateAjout(a.created_at)}`}
        </span>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ Vue d’ensemble */

function titreOperation(a: FicheAppareil, { kind, outcome }: DerniereOperation): string {
  // Une installation annulée rend à l’appareil son ancien système : ce n’est pas celui qu’elle visait.
  const systeme = a.planned_system ?? (outcome === "success" ? a.system : null);
  if (kind === "install") return `Installation${systeme ? ` ${de(nomSysteme(systeme))}` : ""}`;
  return GENRES[kind];
}

function VueEnsemble({ a, moi }: { a: FicheAppareil; moi: Moi | undefined }) {
  const activite = peut(moi, "activity.read");
  const derniere = a.last_operation;
  const processeur = a.inventory?.cpu.model ?? (a.display_state === "inventaire" ? "En cours de lecture" : undefined);
  return (
    <>
      <Schema a={a} moi={moi} />
      {peut(moi, "applications.read") && <div className="mt-5">
        <ApplicationsCible cible="devices" id={a.id} compatible={a.system?.family === "debian" && /^13(?:\.|$)/.test(a.system.version ?? "")} />
      </div>}
      <div className={cn("mt-5 grid items-start gap-5", activite ? "lg:grid-cols-3" : "lg:grid-cols-2")}>
        {activite && (
          <Carte className="lg:col-span-2" titre="Dernière opération" corps="p-0" commande={<LinkButton href={lien(`/appareils/${a.id}/activite`)} variant="ghost" size="xs">Tout voir</LinkButton>}>
            {derniere ? (
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3">
                <span className="min-w-0 flex-1 basis-56 text-base text-kumo-default">{titreOperation(a, derniere)}</span>
                <BadgeIssue issue={derniere.outcome} />
                <span className="w-28 text-sm text-kumo-subtle sm:text-right" title={quandExact(derniere.at)}>{depuis(derniere.at)}</span>
              </div>
            ) : (
              <p className="m-0 px-4 py-6 text-base text-kumo-subtle">Aucune opération pour le moment.</p>
            )}
          </Carte>
        )}
        <div className={activite ? "flex flex-col gap-5" : "contents"}>
          <Carte titre="Détails" commande={<LinkButton href={lien(`/appareils/${a.id}/materiel`)} variant="ghost" size="xs">Matériel</LinkButton>}>
            <Details
              lignes={[
                { libelle: "Adresse MAC", valeur: <Copiable valeur={a.mac} /> },
                ...(a.serial ? [{ libelle: "Numéro de série", valeur: <Copiable valeur={a.serial} /> }] : []),
                ...(processeur ? [{ libelle: "Processeur", valeur: processeur }] : []),
                { libelle: "Ajouté", valeur: dateAjout(a.created_at) },
              ]}
            />
          </Carte>
          {a.access && <CarteAcces {...a.access} />}
          <Note a={a} modifiable={peut(moi, "devices.write")} />
        </div>
      </div>
    </>
  );
}

function CarteAcces({ account, root_login, ssh_keys }: NonNullable<FicheAppareil["access"]>) {
  return (
    <Carte titre="Accès de la configuration prévue" corps="p-0">
      <div className="p-4">
        <Details lignes={[
          { libelle: "Compte administrateur", valeur: <Copiable valeur={account} /> },
          { libelle: "Connexion root", valeur: root_login ? "Autorisée" : "Désactivée" },
        ]} />
        <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">
          Ces accès viennent de la dernière installation demandée. Ils ne prouvent pas que le système en place les accepte.
          {ssh_keys.length === 0 && " Aucune clé SSH : connexion par mot de passe."}
        </p>
      </div>
      {ssh_keys.length > 0 && (
        <Repli titre={`Clés SSH publiques (${ssh_keys.length})`}>
          <pre className="m-0 px-4 pb-4 font-mono text-xs break-all whitespace-pre-wrap text-kumo-default">{ssh_keys.join("\n")}</pre>
        </Repli>
      )}
    </Carte>
  );
}

function Note({ a, modifiable }: { a: FicheAppareil; modifiable: boolean }) {
  const [texte, setTexte] = useState<string | null>(null);
  const [envoi, setEnvoi] = useState(false);
  const enregistrer = (notes: string) => {
    setEnvoi(true);
    void executer(source.changerReglages(a.id, { notes }), "Note enregistrée").then((reussi) => {
      setEnvoi(false);
      if (reussi) setTexte(null);
    });
  };
  return (
    <Carte titre="Note" commande={modifiable && texte === null ? <Button variant="ghost" size="xs" onClick={() => setTexte(a.notes ?? "")}>{a.notes ? "Modifier" : "Ajouter"}</Button> : undefined}>
      {texte !== null ? (
        <div className="flex flex-col gap-3">
          <InputArea aria-label="Note" value={texte} onChange={(e) => setTexte(e.target.value)} rows={3} placeholder="Où il se trouve, à quoi il sert…" />
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" disabled={envoi} onClick={() => setTexte(null)}>Annuler</Button>
            <Button size="sm" variant="primary" disabled={envoi} onClick={() => enregistrer(texte.trim())}>Enregistrer</Button>
          </div>
        </div>
      ) : (
        <p className={cn("m-0 text-base text-pretty whitespace-pre-line", a.notes ? "text-kumo-default" : "text-kumo-subtle")}>{a.notes || "Rien de noté. Par exemple : où il se trouve, à quoi il sert."}</p>
      )}
    </Carte>
  );
}

/* ----------------------------------------------------------------------- Matériel */

function Inconnu({ titre = "Le matériel n’est pas encore connu", texte = "Il s’affichera ici dès que l’inventaire sera terminé." }: { titre?: string; texte?: string }) {
  return (
    <div className="rounded-xl px-6 py-14 text-center ring ring-kumo-hairline">
      <p className="m-0 text-base font-medium text-kumo-default">{titre}</p>
      <p className="mx-auto mt-1 mb-0 max-w-md text-base text-pretty text-kumo-subtle">{texte}</p>
    </div>
  );
}

const NON_LU = "Non lu";
const assembler = (...parts: (string | null)[]) => parts.filter(Boolean).join(" ") || NON_LU;
const ouiNon = (valeur: boolean | null, oui: string, non: string) => (valeur === null ? NON_LU : valeur ? oui : non);
const frequence = (mhz: number | null) => (mhz === null ? NON_LU : `${mhz.toLocaleString("fr-FR")} MHz`);
const debit = ({ link, speed_mbps }: Inventaire["interfaces"][number]) =>
  link === "down" ? "Pas de lien" : speed_mbps === null ? "Inconnu" : speed_mbps >= 1000 ? `${(speed_mbps / 1000).toLocaleString("fr-FR")} Gbit/s` : `${speed_mbps} Mbit/s`;
const barrette = ({ size_mb, type, speed_mts }: Inventaire["memory_modules"][number]) =>
  assembler(size_mb === null ? null : `${(size_mb / 1024).toLocaleString("fr-FR")} Go`, type, speed_mts === null ? null : String(speed_mts));
const MICROLOGICIELS: Record<string, string> = { UEFI: "UEFI", BIOS: "BIOS (ancien) : seul Debian peut y être installé" };

function Materiel({ a, moi }: { a: FicheAppareil; moi: Moi | undefined }) {
  const r = a.inventory;
  if (!r) return <Inconnu />;
  const { firmware, cpu } = r;
  return (
    <div className="flex flex-col gap-5">
      <div className="grid items-start gap-5 lg:grid-cols-2">
        <Carte titre="Machine">
          <Details lignes={[
            { libelle: "Fabricant", valeur: r.vendor ?? NON_LU },
            { libelle: "Modèle", valeur: r.product ?? NON_LU },
            { libelle: "Numéro de série", valeur: r.serial ? <Copiable valeur={r.serial} /> : NON_LU },
            { libelle: "Carte mère", valeur: assembler(r.board_vendor, r.board_name) },
            { libelle: "Carte graphique", valeur: r.gpus.map((g) => assembler(g.vendor, g.model)).join(", ") || "Aucune détectée" },
          ]} />
        </Carte>
        <Carte titre="Calcul et mémoire">
          <Details lignes={[
            { libelle: "Processeur", valeur: cpu.model ?? NON_LU },
            { libelle: "Cœurs", valeur: cpu.cores === null ? NON_LU : `${cpu.cores} cœurs${(cpu.sockets ?? 1) > 1 ? `, ${cpu.sockets} processeurs` : ""}` },
            { libelle: "Mémoire", valeur: memoire(r) ?? NON_LU },
            { libelle: "Barrettes", valeur: r.memory_modules.length ? <span className="flex flex-col">{r.memory_modules.map((b, i) => <span key={i}>{barrette(b)}</span>)}</span> : NON_LU },
          ]} />
        </Carte>
      </div>
      <Carte titre="Réseau" corps="@container p-0">
        <Table className="tableau">
          <Table.Header variant="compact"><Table.Row><Table.Head>Port</Table.Head><Table.Head>Adresse MAC</Table.Head><Table.Head className="@max-[500px]:hidden">Débit</Table.Head></Table.Row></Table.Header>
          <Table.Body>
            {r.interfaces.map((port, i) => (
              <Table.Row key={port.mac ?? i}>
                <Table.Cell>
                  <span className="block whitespace-nowrap">{r.interfaces.length > 1 ? `Port réseau ${i + 1}` : "Port réseau"}</span>
                  <span className="block text-sm whitespace-nowrap text-kumo-subtle">{[port.name, port.driver].filter(Boolean).join(", ")}</span>
                  <span className="block text-sm text-kumo-subtle @min-[500px]:hidden">{debit(port)}</span>
                </Table.Cell>
                <Table.Cell>{port.mac ? <Copiable valeur={port.mac} /> : NON_LU}</Table.Cell>
                <Table.Cell className="@max-[500px]:hidden"><span className={cn("whitespace-nowrap", port.link === "down" && "text-kumo-subtle")}>{debit(port)}</span></Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table>
      </Carte>
      <Carte titre="Démarrage et sécurité">
        <Details lignes={[
          { libelle: "Micrologiciel", valeur: firmware.boot_mode === null ? NON_LU : (MICROLOGICIELS[firmware.boot_mode] ?? firmware.boot_mode) },
          { libelle: "Secure Boot", valeur: ouiNon(firmware.secure_boot, "Activé", "Désactivé") },
          { libelle: "Puce de sécurité (TPM)", valeur: ouiNon(firmware.tpm_present, firmware.tpm_version ?? "Présente", "Absent") },
        ]} />
      </Carte>
      <ToutLeDetail r={r} architecture={a.architecture} />
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm text-kumo-subtle">
        <span>{r.received_at && `Relevé ${quandExact(r.received_at)}.`}</span>
        {moi?.admin && <Button variant="ghost" size="sm" icon={DownloadSimpleIcon} onClick={() => source.telechargerReleve(a.id)}>Télécharger le relevé complet (JSON)</Button>}
      </div>
    </div>
  );
}

/** Ce que le relevé contient en plus : utile à un technicien, replié pour les autres. */
function detailReleve(r: Inventaire, architecture: string | null) {
  const { firmware, cpu } = r;
  const bloc = (titre: string, lignes: [libelle: string, valeur: string][]) => ({ titre, lignes });
  const virtualisation = cpu.virtualization === "vmx" ? "VT-x" : cpu.virtualization === "svm" ? "AMD-V" : (cpu.virtualization ?? NON_LU);
  return [
    bloc("Micrologiciel et noyau", [["Fabricant", firmware.bios_vendor ?? NON_LU], ["Version", firmware.bios_version ?? NON_LU], ["Noyau du relevé", firmware.kernel ?? NON_LU]]),
    bloc("Processeur", [
      ["Architecture", (architecture && ARCHITECTURES[architecture]) || (cpu.arch ?? NON_LU)],
      ["Sockets", cpu.sockets === null ? NON_LU : String(cpu.sockets)],
      ["Fréquence relevée", frequence(cpu.current_mhz)],
      ["Fréquence maximale", frequence(cpu.max_mhz)],
      ["Virtualisation", virtualisation],
    ]),
    ...r.memory_modules.map((b, i) =>
      bloc(`Barrette ${i + 1}`, [["Emplacement", b.locator ?? NON_LU], ["Capacité et type", barrette(b)], ["Fabricant", b.manufacturer ?? NON_LU], ["Référence", b.part_number ?? NON_LU], ["Numéro de série", b.serial ?? NON_LU]]),
    ),
    ...r.interfaces.map((port, i) =>
      bloc(`Interface ${port.name ?? i + 1}`, [
        ["Adresses IPv4", port.ipv4.join(", ") || "–"],
        ["Adresses IPv6", port.ipv6.join(", ") || "–"],
        ["Pilote", port.driver ?? NON_LU],
        ["Identifiant PCI", [port.pci_vendor_id, port.pci_device_id].filter(Boolean).join(":") || NON_LU],
        ["MTU", port.mtu === null ? NON_LU : String(port.mtu)],
      ]),
    ),
    bloc("Sorties vidéo", r.display_connectors.map((s, i) => [s.connector ?? `Sortie ${i + 1}`, s.status === "connected" ? `Branchée${s.first_mode ? `, ${s.first_mode}` : ""}` : "Non branchée"])),
    bloc("USB", r.usb_devices.map((u, i) => [u.product_name ?? `Périphérique ${i + 1}`, [u.vid && u.pid ? `${u.vid}:${u.pid}` : null, u.speed_mbps === null ? null : `${u.speed_mbps} Mbit/s`].filter(Boolean).join(", ") || NON_LU])),
  ].filter((b) => b.lignes.length > 0);
}

function ToutLeDetail({ r, architecture }: { r: Inventaire; architecture: string | null }) {
  const [ouvert, setOuvert] = useState(false);
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
      <Collapsible.Trigger render={<Button variant="ghost" size="sm"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />Tout le détail du relevé</Button>} />
      <Collapsible.Panel>
        <div className="grid items-start gap-5 pt-3 pb-px lg:grid-cols-2">
          {detailReleve(r, architecture).map((bloc) => (
            <Carte key={bloc.titre} titre={bloc.titre}>
              <Details lignes={bloc.lignes.map(([libelle, valeur]) => ({ libelle, valeur: <span className="break-words">{valeur}</span> }))} />
            </Carte>
          ))}
        </div>
      </Collapsible.Panel>
    </Collapsible.Root>
  );
}

/* ------------------------------------------------------------------------ Disques */

type TestDisque = HistoriqueAppareil["disk_history"][number]["tests"][number];
type Note = NonNullable<TestDisque["grade"]> | "?";

const MODES: Record<string, string> = {
  smart_short: "Test SMART court",
  smart_long: "Test SMART long",
  badblocks_quick_ro: "Lecture de la surface",
  badblocks_long_ro: "Lecture approfondie de la surface",
  badblocks_fixed_rw: "Écriture avec motif fixe",
  badblocks_quick_rw: "Écriture avec motif aléatoire",
  badblocks_long_rw: "Écriture avec plusieurs motifs",
};

/** Le conseil donné d’après la dernière note. */
const CONSEILS: Record<Note, string> = {
  A: "Données de production avec sauvegarde.",
  B: "Stockage redondant, ou données sauvegardées ailleurs.",
  C: "Données jetables uniquement.",
  D: "Disque à remplacer.",
  "?": "Test incomplet. Relancez un test avant de décider.",
};

const TON_NOTE: Record<Note, string> = { A: "bg-kumo-success", B: "bg-kumo-success", C: "bg-kumo-warning", D: "bg-kumo-danger", "?": "bg-kumo-fill" };

function Disques({ a, historique, agir }: { a: FicheAppareil; historique: HistoriqueAppareil | undefined; agir: (nom: NomAction, reparer?: string) => void }) {
  const disques = a.inventory?.disks;
  const vises = new Set(disquesVisables(a).map((d) => d.disque.path));
  if (!disques) return <Inconnu />;
  if (!disques.length) return <Inconnu titre="Aucun disque détecté" texte="Le dernier inventaire n’a trouvé aucun disque sur cet appareil." />;
  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="m-0 max-w-xl text-base text-pretty text-kumo-subtle">Lu au dernier inventaire. La santé et le contenu sont estimés d’après le relevé SMART et les partitions.</p>
        <div className="flex gap-2">
          {a.actions.disktest && <Button size="sm" variant="secondary" disabled={!a.actions.disktest.allowed} onClick={() => agir("tester")}>Tester les disques…</Button>}
          {a.actions.wipe && <Button size="sm" variant="secondary-destructive" disabled={!a.actions.wipe.allowed} onClick={() => agir("effacer")}>Effacer des disques…</Button>}
        </div>
      </div>
      {disques.map((d) => (
        <CarteDisque key={d.path} d={d} tests={historique && testsDe(historique, d)}
          reparation={a.actions.wipe && vises.has(d.path) ? { permise: a.actions.wipe.allowed, ouvrir: () => agir("effacer", d.path) } : undefined} />
      ))}
    </div>
  );
}

function SanteDisque({ etat, libelle }: Sante) {
  return (
    <span className="flex items-center gap-2 text-base">
      {etat === "surveiller" ? <WarningIcon size={16} weight="fill" className="text-kumo-warning" />
        : etat === "remplacer" ? <WarningOctagonIcon size={16} weight="fill" className="text-kumo-danger" />
          : <span className={cn("size-2 rounded-full", etat === "bonne" ? "bg-kumo-success" : "bg-kumo-fill")} />}
      {libelle}
    </span>
  );
}

const nombre = (valeur: number | null, unite = "") => (valeur === null ? NON_LU : `${valeur.toLocaleString("fr-FR")}${unite}`);
const compteur = (valeur: number | null, aucun: string) => (valeur === null ? NON_LU : valeur === 0 ? aucun : String(valeur));
const IDENTITES = { valid: "Vérifiée", ambiguous: "Ambiguë : plusieurs disques portent la même", missing: "Aucune identité fiable" };

function detailsDisque(d: DisqueAppareil) {
  const { smart, identity, mmc } = d;
  return [
    { libelle: "Numéro de série", valeur: d.serial ? <Copiable valeur={d.serial} /> : NON_LU },
    { libelle: "Identité", valeur: identity.kind === "single" ? "Seul disque de l’appareil, sans identifiant" : IDENTITES[identity.status] },
    ...(identity.kind === "wwid" && identity.value ? [{ libelle: "Identifiant WWID", valeur: <Copiable valeur={identity.value} /> }] : []),
    { libelle: "Autodiagnostic", valeur: smart.verdict === null ? "Indisponible" : smart.verdict === "passed" ? "Réussi" : "Échec" },
    { libelle: "Temps de fonctionnement", valeur: nombre(smart.power_on_hours, " h") },
    { libelle: "Température", valeur: nombre(smart.temperature_c, " °C") },
    { libelle: "Zones remplacées", valeur: compteur(smart.reallocated, "Aucune") },
    { libelle: "Secteurs en attente", valeur: compteur(smart.pending, "Aucun") },
    { libelle: "Erreurs de transmission", valeur: compteur(smart.crc_errors, "Aucune") },
    { libelle: "Branchement", valeur: `${d.transport?.toUpperCase() ?? NON_LU}${d.rotational === null ? "" : d.rotational ? ", disque qui tourne" : ", mémoire flash"}` },
    { libelle: "Microprogramme", valeur: d.firmware ?? NON_LU },
    ...(mmc
      ? [
          ...([["Nom", mmc.name], ["CID", mmc.cid], ["CSD", mmc.csd], ["Fabricant (code)", mmc.manfid], ["OEM (code)", mmc.oemid], ["Fabrication", mmc.date], ["Révision", mmc.fwrev], ["Usure estimée", mmc.life_time], ["Fin de vie (avertissement)", mmc.pre_eol_info]] as const)
            .filter(([, valeur]) => valeur)
            .map(([libelle, valeur]) => ({ libelle, valeur: <span className="donnee break-all">{valeur}</span> })),
          ...mmc.hardware_regions.map((z) => ({ libelle: "Zone matérielle", valeur: `${z.path ?? NON_LU}, ${taille(z.size_bytes)}${z.read_only ? ", en lecture seule" : ""}` })),
        ]
      : []),
  ];
}

function CarteDisque({ d, tests, reparation }: {
  d: DisqueAppareil;
  tests: TestDisque[] | undefined;
  /** Nul pour un compte qui ne peut pas effacer, ou un disque que le moteur ne sait pas désigner. */
  reparation: { permise: boolean; ouvrir: () => void } | undefined;
}) {
  const sante = santeDisque(d);
  const partitions = lignesPartitions(d);
  const dernier = tests?.[0];
  return (
    <Carte titre={<span className="donnee">{d.path}</span>} corps="p-0" commande={disqueSysteme(d) ? <span className="text-sm text-kumo-subtle">Système probable</span> : undefined}>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-3 p-4">
        <span className="min-w-0 flex-1 basis-56">
          <span className="block text-lg font-medium">{taille(d.size_bytes)}</span>
          <span className="block text-base text-kumo-subtle">{[typeDisque(d), d.model].filter(Boolean).join(", ")}</span>
        </span>
        <SanteDisque {...sante} />
      </div>
      {sante.conseil && <p className="m-0 border-t border-kumo-hairline px-4 py-3 text-base text-pretty">{sante.conseil}</p>}
      <div className="border-t border-kumo-hairline">
        {partitions.length === 0 ? (
          <p className="m-0 px-4 py-3 text-base text-kumo-subtle">{d.filesystem_status === "available" ? "Aucun fichier détecté sur ce disque." : "Les partitions n’ont pas été lues. Refaites l’inventaire."}</p>
        ) : (
          <ul className="m-0 list-none p-0">
            {partitions.map((p) => (
              <li key={p.nom} className="flex items-baseline justify-between gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
                <span className="min-w-0">{p.contenu}</span>
                <span className="chiffres shrink-0 text-kumo-subtle">{p.taille}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-kumo-hairline px-4 py-3">
        {dernier ? (
          <>
            <Badge variant="outline"><span aria-hidden="true" className={cn("size-2 rounded-full", TON_NOTE[dernier.grade ?? "?"])} />{dernier.grade ? `Note ${dernier.grade}` : "Note incomplète"}</Badge>
            <span className="min-w-0 flex-1 basis-56 text-base text-pretty">{CONSEILS[dernier.grade ?? "?"]}</span>
            <span className="text-sm text-kumo-subtle">{MODES[dernier.mode] ?? dernier.mode}{dernier.at && `, ${dateAjout(dernier.at)}`}</span>
          </>
        ) : (
          <span className="text-base text-kumo-subtle">{d.identity.kind === "single" ? "Sans identifiant, ce disque n’a pas d’historique : ses tests se lisent dans l’activité." : tests ? "Pas encore testé. Un test donne une note et un conseil d’emploi." : "L’historique des tests n’est pas encore lu."}</span>
        )}
        {dernier?.grade === "D" && reparation && (
          <div className="flex w-full flex-wrap items-center gap-x-3 gap-y-2">
            <Button size="sm" variant="secondary-destructive" disabled={!reparation.permise} onClick={reparation.ouvrir}>Réparer…</Button>
            <span className="text-sm text-kumo-subtle">Réécrit tout le disque : ses données sont effacées.</span>
          </div>
        )}
      </div>
      {!!tests?.length && (
        <Repli titre={`Historique des tests (${tests.length})`}>
          <ul className="m-0 list-none p-0 pb-2">
            {tests.map((t) => (
              <li key={t.id} className="flex flex-col gap-1 px-4 py-2 text-sm sm:flex-row sm:gap-4">
                <span className="w-28 shrink-0 text-kumo-subtle">{t.at ? dateAjout(t.at) : NON_LU}</span>
                <span className="min-w-0 flex-1 text-kumo-default">
                  {MODES[t.mode] ?? t.mode}, {t.grade ? `note ${t.grade}` : "note incomplète"}
                  {t.reasons.length > 0 && <span className="block text-kumo-subtle">{t.reasons.join(". ")}.</span>}
                </span>
              </li>
            ))}
            {!tests.some((t) => t.slowdowns_measured) && <li className="px-4 pt-1 pb-2 text-sm text-kumo-subtle">Les ralentissements ne sont pas mesurés.</li>}
          </ul>
        </Repli>
      )}
      <Repli titre="Relevé de santé (SMART) et détails techniques">
        <Details className="px-4 pb-4" lignes={detailsDisque(d)} />
        {partitions.length > 0 && (
          <ul className="m-0 flex list-none flex-col gap-2 px-4 pb-4 font-mono text-xs text-kumo-default">
            {partitions.map((p) => <li key={p.nom} className="break-words">{[p.nom, p.format, p.libelle, p.uuid].filter(Boolean).join(" · ")}</li>)}
          </ul>
        )}
      </Repli>
    </Carte>
  );
}

/** Une zone repliée dans une carte, avec toute la largeur pour cible. */
function Repli({ titre, children }: { titre: string; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(false);
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert} className="border-t border-kumo-hairline">
      <Collapsible.Trigger render={<button type="button" className="flex h-10 w-full cursor-pointer items-center gap-2 px-4 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{titre}</button>} />
      <Collapsible.Panel>{children}</Collapsible.Panel>
    </Collapsible.Root>
  );
}

/* ----------------------------------------------------------------------- Activité */

const MENUS: Record<string, string> = {
  discovery: "Inventaire du matériel",
  wipe: "Effacement des disques",
  install: "Installation",
  disktest: "Test des disques",
  rescue: "Mode récupération",
  local: "Démarrage sur le disque",
  other: "Autre choix",
};

const ISSUES_INSTALLATION: Record<string, DerniereOperation["outcome"]> = { pending: "pending", in_progress: "running", success: "success", failed: "failed", aborted: "cancelled" };

function Activite({ a, moi, historique }: { a: FicheAppareil; moi: Moi | undefined; historique: HistoriqueAppareil | undefined }) {
  if (!historique) return <div className="flex justify-center py-14"><Loader aria-label="Chargement de l’activité" /></div>;
  const { installations, boots, events } = historique;
  const activite = peut(moi, "activity.read");
  return (
    <div className="flex flex-col gap-5">
      {activite && <a href={lien(`/activite?appareil=${a.id}`)} className="self-end text-sm text-kumo-link">Toutes les opérations de cet appareil</a>}
      {!!installations?.length && (
        <Carte titre="Installations" corps="p-0">
          <ul className="m-0 list-none p-0">
            {installations.map((i) => (
              <li key={i.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
                <span className="min-w-0 flex-1 basis-56 text-base text-kumo-default">
                  {i.started_at ? `Commencée ${dateListe(i.started_at)}` : "Pas encore commencée"}
                  {activite && i.action_id && <> · <a href={lien(`/appareils/${a.id}/suivi?action=${i.action_id}`)} className="text-kumo-link">Ouvrir le suivi</a></>}
                  {i.ansible_status === "failed" && <span className="block text-sm text-kumo-subtle">La configuration Ansible a échoué.</span>}
                </span>
                {i.status && ISSUES_INSTALLATION[i.status] && <BadgeIssue issue={ISSUES_INSTALLATION[i.status]!} />}
              </li>
            ))}
          </ul>
        </Carte>
      )}
      {a.display_state !== "attendu" && (
        <Carte titre="Démarrages par le réseau" corps="p-0">
          {!boots?.length ? (
            <p className="m-0 px-4 py-6 text-base text-kumo-subtle">Aucun démarrage par le réseau enregistré.</p>
          ) : (
            <ul className="m-0 list-none p-0">
              {boots.map((b, rang) => {
                const propose = MENUS[b.default_menu] ?? b.default_menu;
                const lance = b.selected_menu === null ? null : b.selected_menu === "agent_callback" ? propose : (MENUS[b.selected_menu] ?? b.selected_menu);
                return (
                  <li key={`${b.served_at} ${rang}`} className="flex flex-col gap-0.5 border-t border-kumo-hairline px-4 py-3 first:border-t-0 sm:flex-row sm:items-baseline sm:gap-4">
                    <span className="w-44 shrink-0 text-sm text-kumo-subtle">{dateListe(b.served_at)}</span>
                    <span className="min-w-0 flex-1 text-base text-kumo-default">
                      {lance ?? "L’appareil n’a pas signalé son choix"}
                      {lance !== propose && <span className="block text-sm text-kumo-subtle">Menu proposé : {propose.toLowerCase()}</span>}
                    </span>
                  </li>
                );
              })}
            </ul>
          )}
          <Repli titre="Journal de l’appareil">
            {!events?.length ? (
              <p className="m-0 px-4 pb-3 text-sm text-kumo-subtle">Rien pour le moment.</p>
            ) : (
              <ul className="m-0 list-none p-0 pb-2">
                {events.map((e, i) => (
                  <li key={i} className="flex flex-col gap-0.5 px-4 py-2 text-sm sm:flex-row sm:gap-4">
                    <span className="w-44 shrink-0 text-kumo-subtle">{dateListe(e.at)}</span>
                    <span className="min-w-0 break-words text-kumo-default">{e.message}</span>
                  </li>
                ))}
              </ul>
            )}
          </Repli>
        </Carte>
      )}
    </div>
  );
}

/* ----------------------------------------------------------------------- Réglages */

const DEMARRAGE_LOCAL: Record<FicheAppareil["local_boot_source"], string> = {
  pxe: "Activé automatiquement après l’installation.",
  manual: "Activé à la main.",
  none: "Désactivé : l’appareil reste dans le menu de TWT Deploy.",
};

/** Les quatre états vers lesquels le moteur accepte de corriger un appareil. */
const CORRECTIONS: { status: CorrectionEtat["status"]; etat: EtatAppareil }[] = [
  { status: "discovered", etat: "pret" },
  { status: "installed", etat: "installe" },
  { status: "failed", etat: "echec" },
  { status: "unknown", etat: "aInventorier" },
];

function Reglages({ a, moi, agir }: { a: FicheAppareil; moi: Moi | undefined; agir: (nom: NomAction) => void }) {
  const [envoi, setEnvoi] = useState(false);
  const [avance, setAvance] = useState(false);
  const [choix, setChoix] = useState<string>();
  const courant = CORRECTIONS.find((c) => c.etat === a.display_state)?.status ?? "courant";
  const corrige = choix ?? courant;
  const envoyer = (ecriture: Promise<unknown>, succes: string, texte?: string) => {
    setEnvoi(true);
    void executer(ecriture, succes, texte).then((reussi) => {
      setEnvoi(false);
      if (reussi) setChoix(undefined);
    });
  };
  const regler = (reglages: ReglagesAppareil, texte?: string) => envoyer(source.changerReglages(a.id, reglages), "Réglage enregistré", texte);
  const modifier = peut(moi, "devices.write");

  return (
    <div className="mx-auto flex max-w-[792px] flex-col gap-5">
      {modifier && (
        <Carte titre="Démarrage sur son disque" commande={<Switch aria-label="Démarrage sur son disque" size="sm" disabled={envoi} checked={a.local_boot_source !== "none"}
          onCheckedChange={(v) => regler({ local_boot_source: v ? "manual" : "none" }, v ? "L’appareil démarre sur son disque quand rien n’est prévu." : "L’appareil restera dans le menu de TWT Deploy.")} />}>
          <p className="m-0 text-base text-pretty text-kumo-default">Une fois un système installé, quand l’appareil passe par le réseau et qu’aucune opération n’est prévue, TWT Deploy le laisse démarrer normalement.</p>
          <p className="mt-2 mb-0 text-sm text-pretty text-kumo-subtle">{DEMARRAGE_LOCAL[a.local_boot_source]}{a.display_state !== "installe" && " Sans effet pour l’instant\u00a0: aucun système n’est noté installé sur cet appareil."}</p>
          {a.boot_hint && <p className="mt-2 mb-0 text-sm text-pretty text-kumo-subtle">{a.boot_hint}</p>}
        </Carte>
      )}
      <Carte titre="Adresse réservée" commande={a.reservation && a.actions.remove_reservation && (
        <Button size="sm" variant="secondary" disabled={envoi || !a.actions.remove_reservation.allowed} onClick={() => envoyer(source.retirerReservation(a.id), "Réservation retirée", nomAppareil(a))}>Retirer</Button>
      )}>
        {a.reservation ? (
          <p className="m-0 text-base text-pretty text-kumo-default"><span className="donnee">{a.reservation.address}</span>, sur le réseau <span className="donnee">{a.reservation.subnet}</span>. TWT Deploy donne toujours cette adresse à l’appareil.{a.actions.remove_reservation?.reason && <span className="mt-2 block text-sm text-kumo-subtle">{a.actions.remove_reservation.reason}</span>}</p>
        ) : (
          <p className="m-0 text-base text-pretty text-kumo-default">Aucune. Elle se réserve au moment d’installer Debian, quand TWT Deploy distribue lui-même les adresses du réseau.</p>
        )}
      </Carte>
      {a.ansible && <CarteAnsible id={a.id} ansible={a.ansible} />}
      {modifier && (
        <Collapsible.Root open={avance} onOpenChange={setAvance}>
          <Collapsible.Trigger render={<Button variant="ghost" size="sm"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Réglages avancés</Button>} />
          <Collapsible.Panel>
            <div className="flex flex-col gap-5 pt-3 pb-px">
              <Carte titre="Envoi des fichiers de démarrage">
                <Radio.Group legend="Méthode" value={a.boot_mode} onValueChange={(v) => { if (!envoi && v !== a.boot_mode) regler({ boot_mode: v as "http" | "tftp" }); }}>
                  <Radio.Item value="http" label="HTTP, rapide (conseillé)" />
                  <Radio.Item value="tftp" label="TFTP, pour un appareil ancien qui ne démarre pas en HTTP" />
                </Radio.Group>
              </Carte>
              {a.actions.correct_status && (
                <Carte titre="Corriger l’état affiché" commande={<Button size="sm" variant="secondary" disabled={envoi || corrige === courant || corrige === "courant"}
                  onClick={() => envoyer(source.corrigerEtat(a.id, { status: corrige as CorrectionEtat["status"] }), "État corrigé")}>Corriger</Button>}>
                  <Select label="État" value={corrige} onValueChange={(v) => setChoix(String(v))} className="w-full"
                    items={{
                      ...(courant === "courant" ? { courant: ETATS[a.display_state].libelle } : {}),
                      ...Object.fromEntries(CORRECTIONS.map((c) => [c.status, ETATS[c.etat].libelle])),
                    }}
                    description="Utile si l’appareil a changé sans passer par TWT Deploy. Cela clôture aussi le suivi en cours, sans rien arrêter sur l’appareil, et ne fait pas quitter le mode récupération." />
                </Carte>
              )}
            </div>
          </Collapsible.Panel>
        </Collapsible.Root>
      )}
      {a.actions.delete && (
        <Carte titre="Supprimer l’appareil" commande={<Button size="sm" variant="secondary-destructive" icon={TrashIcon} onClick={() => agir("supprimer")}>Supprimer…</Button>}>
          <p className="m-0 text-base text-pretty text-kumo-default">TWT Deploy oublie sa fiche et son historique. L’ordinateur n’est pas modifié, et réapparaîtra s’il démarre à nouveau par le réseau.</p>
        </Carte>
      )}
    </div>
  );
}

/** Affichée quand le module Ansible est activé et que le compte peut l’utiliser. */
function CarteAnsible({ id, ansible }: { id: string; ansible: CommandesAnsible }) {
  const [envoi, setEnvoi] = useState(false);
  const envoyer = (ecriture: Promise<unknown>, succes: string, texte?: string) => {
    setEnvoi(true);
    void executer(ecriture, succes, texte).then(() => setEnvoi(false));
  };
  const lancer = (commande: "pull" | "redeploy" | "retry", succes: string) =>
    envoyer(source.commandeAnsible(id, commande), succes, "La tâche apparaît dans Activité.");
  return (
    <Carte titre="Configuration automatique (Ansible)">
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="secondary" disabled={envoi || !ansible.redeploy.allowed} onClick={() => lancer("redeploy", "Redéploiement demandé")}>Redéployer le rôle</Button>
        <Button size="sm" variant="secondary" disabled={envoi || !ansible.retry.allowed} onClick={() => lancer("retry", "Nouvel essai demandé")}>Réessayer une exécution en échec</Button>
        <Button size="sm" variant="ghost" disabled={envoi} onClick={() => lancer("pull", "Synchronisation demandée")}>Synchroniser le dépôt</Button>
      </div>
      {ansible.redeploy.reason && <p className="mt-2 mb-0 text-sm text-pretty text-kumo-subtle">{ansible.redeploy.reason}</p>}
      <div className="mt-4">
        <Switch label="Redéployer après les changements GitHub qui concernent cet appareil" disabled={envoi} checked={ansible.auto_deploy} onCheckedChange={(v) => envoyer(source.redeploiementAutomatique(id, v), "Réglage enregistré")} />
      </div>
      <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">« Synchroniser le dépôt » agit sur tout le serveur, pas seulement sur cet appareil.</p>
    </Carte>
  );
}
