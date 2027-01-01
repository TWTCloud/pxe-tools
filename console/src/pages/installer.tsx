/** L’assistant d’installation, en plein écran : système, disque, réglages, vérification. */
import { source } from "@donnees";
import { Banner, Button, Checkbox, Input, InputArea, LinkButton, Loader, Radio, Select, SensitiveInput, cn } from "@cloudflare/kumo";
import { CaretRightIcon, CheckIcon, HardDriveIcon, ProhibitIcon, StackIcon, WarningIcon, WarningOctagonIcon, XIcon } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { ErreurApi, SessionTerminee } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { AppareilListe, BlocageInstallation, Choix, DemandePartition, FicheAppareil, OptionsInstallation, RequeteListe, SaisieApplication, VerificationPartition } from "../api/types.ts";
import marque from "../assets/marque.svg";
import { Cadre, LogoFamille, iconeAppareil, nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { creerGarde, messageDEchec } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { SANS_IDENTIFIANT, contenuDisque, lignesPartitions, santeDisque, taille, typeDisque } from "../releve.ts";
import { aller, lien } from "../route.ts";
import { estProxmox, famille, utiliseKickstart } from "../systemes.ts";
import { ChampLibre } from "../modeles/champs.tsx";
import { CarteChoix, Repli, Resume, Retour } from "./pieces-assistant.tsx";
import { FenetreAction, disquesVisables, type DemandeAction } from "./actions.tsx";
import { ChoixApplications, demandesApplications } from "./applications.tsx";
import { ReseauDeLInstallation } from "./reseau-installation.tsx";
import {
  REPRISE, apresRefus, choisitSonDisque, choixDebian, demandeDe, disquesDe, erreursDe, estServeurWindows, modeleRetenu, modelesDe, prepareWindows, proposeAnsible, reglagesInitiaux, surchargesDites, systemesDe,
  type Choix as Saisie, type DisquePropose, type Etape, type ModeleChoix, type Reglages, type Systeme,
} from "./installation.ts";
import { confirmationPartition, demandePartition, partirDe, retourPartition, type Partitionnement } from "./partitionnement.ts";
import { EtapePartitionnement, EtapeVerificationPartition } from "./partitionner.tsx";

const ETAPES: { id: Etape; titre: string }[] = [
  { id: "systeme", titre: "Système" },
  { id: "disque", titre: "Disque" },
  { id: "reglages", titre: "Nom et réglages" },
  { id: "applications", titre: "Applications" },
  { id: "verification", titre: "Vérification" },
];

/* ----------------------------------------------------------------- Mise en page */

/** Plein écran, trois colonnes : le sujet, le choix du moment, l’avancement. */
function Cadrage({ sousTitre, etapes, pied, children, fermer }: { sousTitre?: ReactNode; etapes?: ReactNode; pied?: ReactNode; children: ReactNode; fermer: string }) {
  return (
    <div className="flex h-dvh flex-col overflow-x-clip overflow-y-auto bg-kumo-canvas" id="contenu">
      <header className="relative z-1 flex h-[58px] shrink-0 items-center justify-between px-4 md:px-7">
        <a href={lien("/")} className="flex items-center gap-2.5 rounded-lg text-kumo-default no-underline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
          <img src={marque} alt="" className="size-6" />
          <span className="text-[15px] font-semibold tracking-[-0.01em]">TWT Deploy</span>
        </a>
        <LinkButton href={lien(fermer)} variant="ghost" shape="square" aria-label="Quitter l’installation"><XIcon size={18} /></LinkButton>
      </header>
      <main className="relative mx-auto grid w-full max-w-[1440px] flex-1 content-start gap-x-14 px-4 pt-4 pb-16 lg:grid-cols-[1fr_540px_1fr] lg:px-7 lg:pt-[58px]">
        <Guides />
        <div className="relative pb-5 lg:pt-7 lg:pb-0 lg:text-right">
          <h1 className="m-0 text-base font-medium text-kumo-default">Installer un système</h1>
          {sousTitre && <div className="mt-0.5 text-sm text-kumo-subtle">{sousTitre}</div>}
        </div>
        <div className="relative min-w-0 lg:pt-7">
          {children}
          {pied && <div className="mt-5 px-2 text-center text-sm text-pretty text-kumo-subtle">{pied}</div>}
        </div>
        <div className="relative max-lg:order-first max-lg:pb-3 lg:pt-7">{etapes}</div>
      </main>
    </div>
  );
}

/** Filets de guidage et petits carrés aux croisements. */
function Guides() {
  const carre = "absolute size-2 rounded-[2px] bg-kumo-canvas ring ring-kumo-line";
  return (
    <div aria-hidden="true" className="pointer-events-none absolute inset-0 max-lg:hidden">
      <div className="absolute top-[58px] left-[-100vw] h-px w-[300vw] border-t border-dashed border-kumo-line" />
      <div className="absolute top-[-58px] left-[calc(50%-298px)] h-[max(100%,100dvh)] border-l border-dashed border-kumo-line" />
      <div className="absolute top-[-58px] left-[calc(50%+298px)] h-[max(100%,100dvh)] border-l border-dashed border-kumo-line" />
      <span className={cn(carre, "top-[54px] left-[calc(50%-302px)]")} />
      <span className={cn(carre, "top-[54px] left-[calc(50%+294px)]")} />
    </div>
  );
}

function Choix({ icone, titre, texte, choisi, refuse, surClic }: { icone: ReactNode; titre: ReactNode; texte?: ReactNode; choisi?: boolean; refuse?: boolean; surClic: () => void }) {
  return (
    <li>
      <button
        type="button"
        disabled={refuse}
        aria-current={choisi ? "true" : undefined}
        onClick={surClic}
        className={cn(
          "group flex w-full items-center gap-3.5 rounded-xl px-3.5 py-3 text-left ring transition-colors focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none",
          refuse ? "cursor-not-allowed bg-kumo-canvas ring-kumo-hairline" : "cursor-pointer bg-kumo-base ring-kumo-line hover:bg-kumo-tint",
          choisi && "ring-2 ring-kumo-contrast",
        )}
      >
        <span className={cn(refuse && "opacity-45 grayscale")}>{icone}</span>
        <span className="min-w-0 flex-1">
          <span className={cn("block text-base font-medium", refuse ? "text-kumo-subtle" : "text-kumo-default")}>{titre}</span>
          {texte && <span className="mt-0.5 block text-sm text-pretty text-kumo-subtle">{texte}</span>}
        </span>
        {refuse ? <ProhibitIcon size={16} className="shrink-0 text-kumo-subtle" /> : <CaretRightIcon size={14} className="shrink-0 text-kumo-subtle transition-transform group-hover:translate-x-0.5" />}
      </button>
    </li>
  );
}

function Repere({ etape, valeurs, manuel, applications, revenir }: { etape: Etape; valeurs: (string | undefined)[]; manuel: boolean; applications: boolean; revenir: (id: Etape) => void }) {
  const etapes = ETAPES.filter((e) => applications || e.id !== "applications");
  const index = etapes.findIndex((e) => e.id === etape);
  return (
    <>
      <p className="m-0 text-sm text-kumo-subtle lg:hidden">Étape {index + 1} sur {etapes.length}</p>
      <ol aria-label="Étapes" className="m-0 hidden list-none flex-col gap-3.5 p-0 text-sm lg:flex">
        {etapes.map((e, i) => {
          const titre = manuel && e.id === "disque" ? "Partitionnement" : e.titre;
          const faite = i < index;
          const contenu = (
            <>
              <span className="mt-[5px] flex size-2.5 shrink-0 items-center justify-center">
                {faite ? <CheckIcon size={12} weight="bold" className="text-kumo-subtle" /> : <span className={cn("size-1.5 rounded-full", i === index ? "bg-kumo-contrast" : "bg-kumo-fill")} />}
              </span>
              <span className="min-w-0">
                <span className={cn("block leading-5", i === index ? "font-medium text-kumo-default" : "text-kumo-subtle", faite && "group-hover:underline")}>{titre}</span>
                {faite && valeurs[i] && <span className="block text-kumo-default">{valeurs[i]}</span>}
              </span>
            </>
          );
          return (
            <li key={e.id} aria-current={i === index ? "step" : undefined}>
              {faite ? (
                <button type="button" onClick={() => revenir(e.id)} className="group flex cursor-pointer gap-2.5 rounded text-left focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{contenu}</button>
              ) : (
                <span className="flex gap-2.5">{contenu}</span>
              )}
            </li>
          );
        })}
      </ol>
    </>
  );
}

function Attente({ erreur }: { erreur: Error | undefined }) {
  return erreur ? <p role="alert" className="m-0 text-center text-base text-kumo-default">{erreur.message}</p> : <div className="flex justify-center py-8"><Loader aria-label="Chargement" /></div>;
}

/* -------------------------------------------------------------- Choix de l’appareil */

const PRETS: RequeteListe = { group: "ready", sort: "name", page: 1, per_page: 100 };
const INSTALLES: RequeteListe = { group: "installed", sort: "name", page: 1, per_page: 100 };
const lirePrets = () => source.liste(PRETS);
const lireInstalles = () => source.liste(INSTALLES);

export function ChoisirAppareil() {
  const prets = useLecture(lirePrets, 5000);
  const installes = useLecture(lireInstalles, 5000);
  const ligne = (a: AppareilListe) => {
    const Icone = iconeAppareil(a);
    return (
      <Choix key={a.id} icone={<Cadre><Icone size={18} /></Cadre>} titre={nomAppareil(a)}
        texte={<>{a.hostname && a.model ? `${a.vendor} ${a.model}, ` : ""}<span className="donnee">{a.ip ?? a.mac}</span></>}
        surClic={() => aller(`/appareils/${a.id}/installer`)} />
    );
  };
  return (
    <Cadrage fermer="/" pied={<>L’appareil n’est pas là ? Démarrez-le par le réseau, ou <a href={lien("/appareils?ajouter=1")} className="font-medium text-kumo-default underline">déclarez-le à l’avance</a>.</>}>
      <CarteChoix titre="Quel appareil ?" texte={prets.donnees?.devices.length === 0 ? "Aucun appareil n’attend de système pour le moment." : "Ces appareils ont démarré par le réseau et attendent un système."}>
        {!prets.donnees ? <Attente erreur={prets.erreur} /> : <ul className="m-0 flex list-none flex-col gap-2 p-0">{prets.donnees.devices.map(ligne)}</ul>}
        {installes.donnees && installes.donnees.devices.length > 0 && (
          <>
            <h3 className="mt-6 mb-2 text-sm font-medium text-kumo-subtle">Déjà installés : leur disque sera effacé</h3>
            <ul className="m-0 flex list-none flex-col gap-2 p-0">{installes.donnees.devices.map(ligne)}</ul>
          </>
        )}
      </CarteChoix>
    </Cadrage>
  );
}

/* --------------------------------------------------------------------- Installation */

const A_INVENTORIER: BlocageInstallation["code"][] = ["inventory_incomplete", "last_operation_failed", "unknown_architecture", "no_disk"];

/** Ce qui empêche toute installation, tel que le moteur le dit, et la sortie proposée. */
function Obstacle({ fiche, inventorier }: { fiche: FicheAppareil; inventorier: () => void }) {
  // Sans le droit, les causes techniques n’aideraient pas.
  const blocages = fiche.actions.install === null ? [] : fiche.blockers;
  const codes = blocages.map((b) => b.code);
  const refaire = codes.some((c) => A_INVENTORIER.includes(c)) && fiche.actions.rediscover?.allowed;
  const texte = fiche.actions.install === null ? "Votre compte ne permet pas d’installer un système." : (fiche.actions.install.reason ?? undefined);
  return (
    <CarteChoix titre="Installation impossible pour le moment" texte={blocages.length ? undefined : texte}>
      {blocages.length > 0 && (
        <ul className="mt-0 mb-5 flex list-disc flex-col gap-1.5 pl-5 text-base text-kumo-default">
          {blocages.map((b) => <li key={b.code}>{b.message}</li>)}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        {refaire && <Button variant="primary" onClick={inventorier}>Refaire l’inventaire…</Button>}
        {codes.includes("busy") && <LinkButton href={lien(`/appareils/${fiche.id}/suivi`)} variant="primary">Ouvrir le suivi</LinkButton>}
        {codes.includes("pxe_disabled") && <LinkButton href={lien("/reglages")} variant="primary">Ouvrir les réglages</LinkButton>}
        <LinkButton href={lien(`/appareils/${fiche.id}`)} variant="secondary">Voir la fiche</LinkButton>
      </div>
    </CarteChoix>
  );
}

export function Installer({ id }: { id: string }) {
  const lireFiche = useCallback(() => source.fiche(id), [id]);
  const lireOptions = useCallback(() => source.optionsInstallation(id), [id]);
  const { donnees: fiche, erreur } = useLecture(lireFiche, 5000);
  const { donnees: options, erreur: erreurOptions } = useLecture(lireOptions);
  const [demande, setDemande] = useState<DemandeAction | null>(null);
  const sujet = fiche && <>{nomAppareil(fiche)}{fiche.hostname && fiche.model && <><br />{fiche.vendor} {fiche.model}</>}</>;
  const fermer = `/appareils/${id}`;

  if (fiche && options && fiche.actions.install?.allowed) return <Assistant fiche={fiche} options={options} sujet={sujet} />;
  return (
    <Cadrage sousTitre={sujet} fermer={fermer}>
      {fiche && !fiche.actions.install?.allowed ? <Obstacle fiche={fiche} inventorier={() => setDemande({ nom: "inventaire", appareil: fiche })} /> : <Attente erreur={erreur ?? erreurOptions} />}
      <FenetreAction demande={demande} fermer={() => setDemande(null)} />
    </Cadrage>
  );
}

function Assistant({ fiche, options, sujet }: { fiche: FicheAppareil; options: OptionsInstallation; sujet: ReactNode }) {
  const { saved, domain } = options.debian;
  const [etape, setEtape] = useState<Etape>("systeme");
  const [cle, setCle] = useState("");
  // Le disque de la dernière installation part désigné, comme sur l’ancienne console.
  const [vise, setVise] = useState(saved?.disk ?? "");
  const [reglages, setReglages] = useState<Reglages>(() => reglagesInitiaux(fiche.hostname ?? "", options.network.dns, domain ?? ""));
  const [refus, setRefus] = useState("");
  const [applications, setApplications] = useState<SaisieApplication[]>([]);
  const [envoi, setEnvoi] = useState(false);
  // Non nul : les disques se partitionnent à la main. La vérification faite par le serveur vaut pour une seule saisie.
  const [manuel, setManuel] = useState<Partitionnement | null>(null);
  const [revue, setRevue] = useState<{ demande: DemandePartition; verification: VerificationPartition } | null>(null);
  const [garde] = useState(creerGarde);
  // Une vérification partie avant un changement de saisie ne doit plus pouvoir être confirmée.
  const version = useRef(0);
  const moi = useMoi();
  const [champRefuse, setChampRefuse] = useState<string>();

  const enTest = fiche.display_state === "diagnostic";
  const systemes = systemesDe(options);
  const systeme = systemes.find((s) => s.cle === cle);
  const modeles = systeme ? modelesDe(systeme, options) : [];
  const disques = systeme ? disquesDe(fiche.inventory?.disks ?? [], options, systeme) : [];
  const choisi = disques.find((d) => d.valeur === vise && !d.refus);
  const debian = systeme?.type === "debian" ? systeme : undefined;
  const indisponibilite = systeme && systeme.type !== "windows" ? systeme.image.applications_unavailable : undefined;
  const eligible = indisponibilite === null;
  const catalogue = eligible ? options.applications ?? [] : [];
  const erreurApplications = eligible ? options.applications_error : undefined;
  const proposeApplications = catalogue.length > 0 || Boolean(erreurApplications);
  const retenues = applications.filter((s) => catalogue.some((app) => app.id === s.application));
  const nomsApplications = catalogue.filter((app) => retenues.some((s) => s.application === app.id)).map((app) => app.name);
  const kickstart = systeme?.type === "linux" && utiliseKickstart(systeme.famille) ? systeme : undefined;
  const partitionnable = debian ?? kickstart;
  const departs = debian ? choixDebian(options.debian.starting_models, debian.image, options.debian.images) : [];
  const depart = departs.find((m) => m.id === manuel?.modeleId);
  // Les modèles qui fixent leurs disques : ils s’installent en choisissant ceux de cet appareil.
  const recettes = departs.filter((m) => m.modele.partition_plan);
  const modele = manuel && debian ? depart : systeme ? modeleRetenu(systeme, modeles, reglages.modeleId) : undefined;
  const releves = fiche.inventory?.disks ?? [];
  const disqueApplications = manuel
    ? releves.find((d) => manuel.recette.disques.length === 1 && d.path === manuel.recette.disques[0]?.chemin)
    : choisi?.disque;
  const cibles = disques.filter((d) => !d.refus);
  const appareil = {
    chemins: kickstart ? cibles.map((d) => d.disque.path) : releves.filter((d) => options.disks.some((v) => v.startsWith(`${d.path}:`))).map((d) => d.path),
    effacables: disquesVisables(fiche).map((d) => d.valeur).filter((v) => options.disks.includes(v)),
    bios: fiche.inventory?.firmware.boot_mode === "BIOS",
    kickstart: Boolean(kickstart),
  };
  // Ce qui a disparu entre-temps (image, modèle, disque) ramène à l’étape qui le choisit.
  const montree: Etape = !systeme ? "systeme"
    : etape === "applications" && !proposeApplications ? "reglages"
    : manuel ? (manuel.modeleId && !depart && etape !== "systeme" ? "disque" : etape === "verification" && !revue ? "reglages" : etape)
    : (etape === "reglages" || etape === "applications" || etape === "verification") && choisitSonDisque(systeme) && !choisi ? "disque" : etape;
  const changer = (choix: Partial<Reglages>) => {
    version.current += 1;
    setRevue(null);
    if (champRefuse && choix.fins && choix.fins[champRefuse] !== reglages.fins[champRefuse]) setRefus("");
    setReglages((avant) => ({ ...avant, ...choix }));
  };
  const partitionner = (plan: Partitionnement | null) => {
    version.current += 1;
    setRevue(null);
    setRefus("");
    setManuel(plan);
  };

  const derniere = systemes.find((s) => s.type === "debian" && s.image.id === saved?.image);
  const reprendre = (s: Systeme) => {
    const disque = disquesDe(fiche.inventory?.disks ?? [], options, s).find((d) => d.valeur === saved?.disk && !d.refus);
    setApplications([]);
    setCle(s.cle);
    partitionner(null);
    setVise(disque?.valeur ?? "");
    setEtape(disque ? "reglages" : "disque");
    changer({ modeleId: REPRISE, autreImage: false });
  };

  const signalerRefus = (erreur: Error, message: string) => {
    setChampRefuse(erreur instanceof ErreurApi && erreur.statut === 422 ? erreur.champ : undefined);
    setRefus(message);
  };

  const lancer = (saisie: Saisie, redemarrer: boolean) => {
    const demande = demandeDe(saisie, choisi?.valeur ?? "", { enTest, redemarrer });
    if (demande.systeme !== "windows" && retenues.length) demande.corps.applications = demandesApplications(retenues);
    const envoye = garde(() => source.installer(fiche.id, demande));
    if (!envoye) return;
    setEnvoi(true);
    envoye.then(
      () => {
        invalider();
        annoncer("Installation programmée", enTest ? "Elle attend la fin du test des disques." : redemarrer ? "Le redémarrage est demandé." : "Il ne reste qu’à démarrer l’appareil.");
        // Windows est réservé à l’appareil sans créer d’opération : il n’a pas d’écran de suivi.
        const suivi = !retenues.length && saisie.systeme.type !== "windows" && peut(moi, "activity.read");
        aller(`/appareils/${fiche.id}${suivi ? "/suivi" : ""}`);
      },
      (erreur: Error) => {
        setEnvoi(false);
        if (erreur instanceof SessionTerminee) return;
        const retour = apresRefus(erreur, messageDEchec(erreur));
        signalerRefus(erreur, retour.message);
        if (retour.etape === "disque") setVise("");
        setEtape(erreur instanceof ErreurApi && ["applications", "settings", "facade"].includes(erreur.champ ?? "") && proposeApplications ? "applications" : retour.etape === "disque" && !choisitSonDisque(saisie.systeme) ? "reglages" : retour.etape);
        invalider();
      },
    );
  };

  const envoyerPartition = (action: () => Promise<unknown>) => {
    const envoye = garde(action);
    if (!envoye) return;
    setEnvoi(true);
    setRefus("");
    envoye.then(
      () => setEnvoi(false),
      (erreur: Error) => {
        setEnvoi(false);
        if (erreur instanceof SessionTerminee) return;
        const retour = retourPartition(erreur, messageDEchec(erreur));
        signalerRefus(erreur, retour.message);
        setRevue(null);
        setEtape(erreur instanceof ErreurApi && ["applications", "settings", "facade"].includes(erreur.champ ?? "") && proposeApplications ? "applications" : retour.etape === "verification" ? "reglages" : retour.etape);
        invalider();
      },
    );
  };
  const verifier = () => {
    if (!partitionnable || !manuel) return;
    const demande = demandePartition(partitionnable, modele, reglages, manuel);
    const applications = kickstart && retenues.length ? demandesApplications(retenues) : undefined;
    const envoyee = version.current;
    envoyerPartition(async () => {
      const verification = await source.verifierPartition(fiche.id, applications ? { ...demande, applications } : demande);
      if (envoyee !== version.current) return;
      setRevue({ demande, verification });
      setEtape("verification");
    });
  };
  const programmerPartition = (redemarrer: boolean) => {
    if (!revue) return;
    envoyerPartition(async () => {
      const confirmation = confirmationPartition(revue.demande, revue.verification, reglages, redemarrer);
      if (retenues.length) confirmation.applications = demandesApplications(retenues);
      await source.partitionner(fiche.id, confirmation);
      invalider();
      annoncer("Installation programmée", redemarrer ? "Le redémarrage est demandé." : "Il ne reste qu’à démarrer l’appareil.");
      aller(`/appareils/${fiche.id}${!retenues.length && peut(moi, "activity.read") ? "/suivi" : ""}`);
    });
  };

  const verifierInstallation = () => {
    setRefus("");
    if (manuel) verifier();
    else setEtape("verification");
  };
  const retourVerification = () => setEtape(proposeApplications ? "applications" : "reglages");
  const valeurs = [
    systeme?.nom,
    manuel ? "À la main" : systeme && !choisitSonDisque(systeme) ? "Sur l’appareil" : choisi ? `${taille(choisi.disque.size_bytes)}, ${typeDisque(choisi.disque)}` : undefined,
    reglages.nom || undefined,
    nomsApplications.join(", ") || undefined,
  ];
  const refusFin = refus && champRefuse && debian && montree === "reglages"
    && options.debian.settings.some((groupe) => groupe.fields.some((champ) => champ.key === champRefuse))
    ? { champ: champRefuse, message: refus }
    : undefined;
  const bandeau = refus && !refusFin && <Banner className="mb-4" variant="alert" title="Rien n’a été programmé" description={refus} />;

  return (
    <Cadrage
      sousTitre={sujet}
      fermer={`/appareils/${fiche.id}`}
      etapes={<Repere etape={montree} applications={proposeApplications} valeurs={valeurs} manuel={manuel !== null} revenir={setEtape} />}
      pied={
        montree === "systeme" ? <>Seuls les systèmes compatibles avec cet appareil sont proposés. Le système voulu n’est pas dans la liste ? <a href={lien("/systemes/catalogue")} className="font-medium text-kumo-default underline">Ouvrir le catalogue</a></>
          : montree === "verification" ? "Vous pourrez encore annuler tant que l’appareil n’a pas redémarré."
          : montree === "disque" ? "Rien n’est effacé avant la dernière étape." : undefined
      }
    >
      {montree === "systeme" && (
        <CarteChoix titre="Quel système installer ?" texte="Dans le doute, prenez Debian : il fonctionne sur tous les appareils.">
          {enTest && <Banner className="mb-4" title="Un test de disque est en cours" description="Vous pouvez préparer Debian dès maintenant : il s’installera après le test, si le disque est sain." />}
          {systemes.length === 0 && <p className="m-0 text-base text-kumo-default">Aucune image n’est prête pour cet appareil.</p>}
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {derniere && (
              <Choix icone={<Cadre><LogoFamille id="debian" taille={20} /></Cadre>} titre="Réinstaller comme la dernière fois"
                texte={`${derniere.nom}, avec les réglages de la précédente installation (modèle « ${saved?.model} »).`}
                surClic={() => reprendre(derniere)} />
            )}
            {systemes.map((s) => {
              const interdit = enTest && s.type !== "debian";
              return (
                <Choix key={s.cle} refuse={interdit} choisi={s.cle === cle}
                  icone={<Cadre><LogoFamille id={s.famille} taille={20} /></Cadre>} titre={s.nom}
                  texte={interdit ? "Pendant un test de disque, seul Debian peut être préparé." : famille(s.famille).usage}
                  surClic={() => { setApplications([]); setCle(s.cle); partitionner(null); setEtape(choisitSonDisque(s) ? "disque" : "reglages"); changer({ modeleId: "", autreImage: false, ansible: "", playbook: "", variables: "", ...(s.cle !== cle ? { langue: "" } : {}) }); }} />
              );
            })}
          </ul>
          {fiche.inventory && fiche.inventory.firmware.boot_mode !== "UEFI" && (
            <p className="mt-4 mb-0 text-sm text-kumo-subtle">Les autres systèmes demandent un démarrage UEFI, que cet appareil n’a pas.</p>
          )}
        </CarteChoix>
      )}

      {montree === "disque" && partitionnable && manuel && (
        <EtapePartitionnement fiche={fiche} systeme={partitionnable} departs={departs} disques={appareil} plan={manuel} autreImage={reglages.autreImage} bandeau={bandeau}
          changer={partitionner} accepterImage={(autreImage) => changer({ autreImage })}
          retour={() => { partitionner(null); changer({ autreImage: false }); }} continuer={() => { setRefus(""); setEtape("reglages"); }} />
      )}

      {montree === "disque" && systeme && !manuel && (
        <CarteChoix titre="Sur quel disque ?" texte={disques.length > 1 ? "Le disque choisi sera entièrement effacé. Les autres ne sont pas concernés." : "Le disque choisi sera entièrement effacé."}>
          {bandeau}
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {disques.map((d) => <LigneDisque key={d.disque.path} propose={d} choisi={d.valeur === vise} dernier={d.valeur === saved?.disk} surClic={() => { setVise(d.valeur); setRefus(""); setEtape("reglages"); }} />)}
          </ul>
          {!enTest && recettes.length > 0 && (
            <>
              <h3 className="mt-5 mb-2 text-sm font-medium text-kumo-subtle">Ou suivre la recette d’un modèle</h3>
              <ul className="m-0 flex list-none flex-col gap-2 p-0">
                {recettes.map((m) => (
                  <Choix key={m.id} icone={<Cadre><StackIcon size={18} /></Cadre>} titre={m.nom} texte="Ses partitions sont prêtes : vous choisissez les disques de cet appareil."
                    surClic={() => { partitionner(partirDe(m.modele, appareil)); changer({ modeleId: "", autreImage: false }); }} />
                ))}
              </ul>
            </>
          )}
          {(debian || (kickstart && cibles.length > 0)) && !enTest && (
            <Button variant="ghost" className="mt-3 -ml-3 h-auto min-h-9 max-w-full py-1.5 text-left" onClick={() => { partitionner(partirDe(undefined, appareil)); changer({ modeleId: "", autreImage: false }); }}>
              {debian ? "Partitionner à la main, avec ou sans modèle" : "Partitionner à la main"}<CaretRightIcon size={14} className="shrink-0" />
            </Button>
          )}
          <Retour vers={() => setEtape("systeme")} />
        </CarteChoix>
      )}

      {montree === "reglages" && systeme && (
        <>
          {bandeau}
          {indisponibilite && (options.applications?.length ?? 0) > 0 && (
            <Banner className="mb-4" variant="alert" title="Applications indisponibles" description={indisponibilite} />
          )}
          <EtapeReglages
            refusFin={refusFin}
            fiche={fiche} options={options} saisie={{ systeme, modele, reglages, manuel: manuel !== null }} modeles={manuel && debian ? [] : modeles} envoi={envoi} changer={changer}
            applications={proposeApplications} suite={proposeApplications ? () => { setRefus(""); setEtape("applications"); } : verifierInstallation} retour={() => setEtape(choisitSonDisque(systeme) ? "disque" : "systeme")} />
        </>
      )}

      {montree === "applications" && (
        <CarteChoix titre="Applications" texte="Cette étape est facultative. Les applications s’installent une fois le système prêt.">
          {bandeau}
          {erreurApplications && <Banner className="mb-4" variant="alert" title="Applications indisponibles" description={erreurApplications} />}
          <form onSubmit={(e) => { e.preventDefault(); verifierInstallation(); }}>
            <ChoixApplications catalogue={catalogue} saisies={retenues} changer={(saisies) => {
              version.current += 1;
              setRevue(null);
              setApplications(saisies);
            }} inventaire={fiche.inventory}
              disque={disqueApplications} />
            <Retour vers={() => setEtape("reglages")}>
              <Button type="submit" variant="primary" disabled={envoi}>Vérifier avant d’installer</Button>
            </Retour>
          </form>
        </CarteChoix>
      )}

      {montree === "verification" && partitionnable && manuel && revue && (
        <EtapeVerificationPartition key={revue.verification.fingerprint} fiche={fiche} systeme={partitionnable} modele={modele} reglages={reglages}
          verification={revue.verification} applications={nomsApplications.join(", ")} propres={debian ? surchargesDites(reglages, options.debian.settings, depart !== undefined) : reglagesKickstartDits(reglages, options)} bandeau={bandeau} envoi={envoi}
          retour={retourVerification} lancer={programmerPartition} />
      )}

      {montree === "verification" && systeme && !manuel && (
        <>
          {bandeau}
          <EtapeVerification fiche={fiche} options={options} saisie={{ systeme, modele, reglages }} disque={choisitSonDisque(systeme) ? choisi : undefined}
            envoi={envoi} applications={nomsApplications.join(", ")} retour={retourVerification} lancer={(redemarrer) => lancer({ systeme, modele, reglages }, redemarrer)} />
        </>
      )}
    </Cadrage>
  );
}

const sansIdentifiant = (d: DisquePropose["disque"]) => (d.identity.kind === "single" ? ` · ${SANS_IDENTIFIANT}` : "");

export function LigneDisque({ propose: { disque: d, refus }, choisi, dernier, surClic }: { propose: DisquePropose; choisi: boolean; dernier: boolean; surClic: () => void }) {
  const contenu = contenuDisque(d);
  return (
    <Choix
      choisi={choisi} refuse={refus !== undefined} surClic={surClic}
      icone={<Cadre><HardDriveIcon size={18} /></Cadre>}
      titre={<>{taille(d.size_bytes)} <span className="font-normal text-kumo-subtle">{typeDisque(d)}</span></>}
      texte={<>
        <span className="block">{d.model ? `${d.model} · ` : ""}<span className="donnee">{d.path}</span>{sansIdentifiant(d)}</span>
        <span className={cn("mt-1 block", contenu ? "font-medium text-kumo-default" : "text-kumo-subtle")}>{contenu ? `Contient : ${contenu}` : "Vide : aucun fichier détecté"}</span>
        {dernier && <span className="mt-1 block">Utilisé à la dernière installation.</span>}
        {refus && <span className="mt-1 block">{refus}</span>}
        {["surveiller", "remplacer"].includes(santeDisque(d).etat) && <span className="mt-1 flex items-center gap-1.5 text-kumo-warning"><WarningIcon size={14} weight="fill" />Disque fatigué : choisissez-en un autre si possible</span>}
      </>}
    />
  );
}

/* ----------------------------------------------------------------- Nom et réglages */

export function EtapeReglages({ fiche, options, saisie, modeles, envoi, changer, suite, retour, applications, refusFin }: {
  fiche: FicheAppareil; options: OptionsInstallation; saisie: Saisie; modeles: ModeleChoix[]; envoi: boolean; applications: boolean;
  changer: (c: Partial<Reglages>) => void; suite: () => void; retour: () => void;
  refusFin?: { champ: string; message: string };
}) {
  const { systeme, modele, reglages: r } = saisie;
  const [essaye, setEssaye] = useState(false);
  const [avance, setAvance] = useState(r.reseau !== "" || r.parCarte);
  const [region, setRegion] = useState(Boolean(r.langue || r.clavier || r.fuseau));
  const [expert, setExpert] = useState(r.ansible !== "");
  const manuel = saisie.manuel ?? false;
  // Le compte reste à saisir : la partie qui le porte s’ouvre d’elle-même.
  const [propre, setPropre] = useState(() => Boolean(r.identifiant || r.nomComplet || r.groupes || r.secret || r.cles || r.racine || Object.values(r.fins).some(Boolean))
    || (systeme.type === "debian" && (modele ? !modele.acces : manuel)));
  const [fin, setFin] = useState(() => Object.values(r.fins).some(Boolean));
  const debian = systeme.type === "debian";
  const kickstart = systeme.type === "linux" && utiliseKickstart(systeme.famille);
  const regional = kickstart ? options.linux?.regional : undefined;
  const duModele = modele?.linux?.regional;
  const cleAnsible = !kickstart || options.linux?.ansible_ready;
  const reprise = debian && modele?.id === REPRISE;
  const suivre = reprise ? "Comme la dernière fois" : manuel && !modele ? "Valeur par défaut" : "Suivre le modèle";
  const windows = systeme.type === "windows";
  const proxmox = estProxmox(systeme.famille);
  const xcpNg = systeme.famille === "xcp-ng";
  const serveur = estServeurWindows(systeme);
  const prepare = prepareWindows(saisie);
  // Hors Debian et Windows, un modèle apporte son compte et son mot de passe.
  const compteASaisir = systeme.type === "linux" && !modele;
  const evaluation = windows && (systeme.modeles[0]?.evaluation ?? false);
  const erreurs = erreursDe(saisie);
  const champRefuse = refusFin?.champ;
  const reglageRefuse = useRef<HTMLDivElement>(null);
  const focusEnAttente = useRef(false);
  useEffect(() => {
    focusEnAttente.current = Boolean(champRefuse);
    if (champRefuse) {
      setPropre(true);
      setFin(true);
    }
  }, [champRefuse]);
  useEffect(() => {
    if (!champRefuse || !propre || !fin || !focusEnAttente.current) return;
    // Le titre prend le focus au montage de l’étape. Déplacer ensuite le focus fait défiler jusqu’au réglage.
    const attente = window.requestAnimationFrame(() => {
      focusEnAttente.current = false;
      reglageRefuse.current?.querySelector<HTMLElement>("input:not([type=hidden]), textarea, [role=combobox]")?.focus();
    });
    return () => window.cancelAnimationFrame(attente);
  }, [champRefuse, propre, fin]);
  const montrer = (e: string | undefined) => (essaye && e ? { error: e, "aria-invalid": true } : {});
  const aide = (champ: keyof Reglages, texte: string) => (essaye && erreurs[champ] ? {} : { description: texte });

  const envoyer = (e: FormEvent) => {
    e.preventDefault();
    setEssaye(true);
    if (erreurs.ip || erreurs.prefixe || erreurs.passerelle || erreurs.dns) setAvance(true);
    if (erreurs.playbook || erreurs.variables) setExpert(true);
    if (erreurs.cles || erreurs.identifiant || erreurs.secret || erreurs.secret2 || (r.racine && (erreurs.root || erreurs.root2))) setPropre(true);
    if (Object.keys(erreurs).length) {
      window.setTimeout(() => document.querySelector<HTMLElement>("form [aria-invalid=true]")?.focus(), 50);
      return;
    }
    suite();
  };

  const motDePasse = (libelle: string, texte: string) => (
    <SensitiveInput label={libelle} value={r.motDePasse} onValueChange={(v) => changer({ motDePasse: v })} autoComplete="new-password" {...aide("motDePasse", texte)} {...montrer(erreurs.motDePasse)} />
  );

  const motDePasseRoot = (
    <>
      <SensitiveInput label="Mot de passe root" value={r.root} onValueChange={(v) => changer({ root: v })} autoComplete="new-password" {...aide("root", "Le compte root est ouvert pour cette installation. 12 caractères au minimum.")} {...montrer(erreurs.root)} />
      <SensitiveInput label="Le même mot de passe root" value={r.root2} onValueChange={(v) => changer({ root2: v })} autoComplete="new-password" {...montrer(erreurs.root2)} />
    </>
  );
  const clesSsh = (cles?: string) => (
    <InputArea label="Clés SSH publiques" className="font-mono" rows={3} maxLength={8192} value={r.cles} onChange={(e) => changer({ cles: e.target.value })} spellCheck={false} placeholder={cles}
      {...aide("cles", kickstart && modele ? "Une clé par ligne. Un champ vide garde les clés du modèle." : "Une clé par ligne. Elles remplacent les clés existantes.")} {...montrer(erreurs.cles)} />
  );
  const choixRegion = (champ: "langue" | "clavier", label: string, choix: Choix[], valeur: string) => (
    <Select label={label} className="w-full" value={r[champ]} onValueChange={(v) => changer({ [champ]: String(v) })}
      items={{ "": `${choix.find((option) => option.value === valeur)?.label ?? valeur} (${modele ? "modèle" : "par défaut"})`,
        ...Object.fromEntries(choix.map((option) => [option.value, option.label])) }} />
  );

  return (
    <CarteChoix titre={windows && !choisitSonDisque(systeme) ? "Quel modèle ?" : "Comment s’appellera-t-il ?"}
      texte={manuel && debian ? (modele ? "Le modèle apporte le compte, le réseau et les réglages ; le partitionnement est le vôtre." : "Sans modèle : réglages Debian par défaut et réseau automatique (DHCP). Indiquez le compte à créer.")
        : debian ? "Le modèle s’occupe du compte et des logiciels de base." : windows && !choisitSonDisque(systeme) ? "Le disque, le compte et le nom se choisissent sur l’appareil, dans les écrans de Windows." : undefined}>
      <form noValidate onSubmit={envoyer} className="flex flex-col gap-5">
        {windows && choisitSonDisque(systeme) && (
          <Radio.Group legend="Premier démarrage de Windows" value={r.windows} onValueChange={(v) => changer({ windows: v as Reglages["windows"] })}>
            <Radio.Item value="unattended" label="Tout préparer : Windows sera prêt à utiliser" />
            <Radio.Item value="interactive" label="Répondre aux questions de Windows sur l’appareil" />
          </Radio.Group>
        )}
        {modeles.length > 0 && (
          <Select label={systeme.type === "linux" ? "Modèle d’installation (facultatif)" : "Modèle d’installation"} className="w-full"
            value={modele?.id ?? ""} onValueChange={(v) => changer({ modeleId: String(v), autreImage: false })}
            items={{ ...(systeme.type === "linux" ? { "": "Aucun modèle" } : {}), ...Object.fromEntries(modeles.map((m) => [m.id, m.remplace ? `${m.nom} (prévu pour ${m.remplace})` : m.nom])) }}
            {...(reprise ? { description: "Reprend la précédente installation, même si le modèle a changé depuis. Un champ laissé vide la conserve." } : modele?.compte ? { description: `Compte : ${modele.compte}.` } : {})} />
        )}
        {erreurs.modele && <p className="m-0 text-base text-kumo-danger">{erreurs.modele} <a href={lien("/systemes/modeles")} className="underline">Ouvrir les modèles</a></p>}
        {modele?.remplace && (
          <div>
            <Checkbox checked={r.autreImage} onCheckedChange={(v) => changer({ autreImage: Boolean(v) })} label={`Installer ${systeme.nom} à la place de ${modele.remplace}, cette fois`} />
            <p className={cn("mt-1 mb-0 text-sm", essaye && erreurs.autreImage ? "text-kumo-danger" : "text-kumo-subtle")}>Aucune image de {modele.remplace} n’est disponible. Le modèle ne change pas.</p>
          </div>
        )}
        {prepare && (
          <Select label="Langue de Windows" className="w-full" value={r.langue} onValueChange={(v) => changer({ langue: String(v) })}
            items={{ "": "Choisir…", ...Object.fromEntries((options.windows?.languages ?? []).map((l) => [l.code, l.label])) }}
            {...aide("langue", "Choisissez la langue de votre fichier ISO.")} {...montrer(erreurs.langue)} />
        )}
        {(!windows || prepare) && (
          <Input label="Nom de l’appareil" value={r.nom} onChange={(e) => changer({ nom: e.target.value.trim().toLowerCase() })} placeholder={proxmox ? "serveur-01.exemple.test" : "atelier-10"} autoComplete="off" autoCapitalize="none" spellCheck={false}
            {...aide("nom", windows ? "Le nom de l’ordinateur dans Windows. La fiche garde son nom." : "Il servira à le reconnaître sur le réseau.")} {...montrer(erreurs.nom)} />
        )}
        {debian && (
          <Input label="Domaine DNS" required={false} value={r.domaine} onChange={(e) => changer({ domaine: e.target.value.trim().toLowerCase() })} placeholder="atelier.example" maxLength={253} autoComplete="off" autoCapitalize="none" spellCheck={false}
            {...aide("domaine", reprise ? "Vide : celui de la dernière configuration." : manuel && !modele ? "Vide : aucun domaine propre à cette installation." : "Vide : celui du modèle.")} {...montrer(erreurs.domaine)} />
        )}
        {prepare && !serveur && (
          <Input label="Compte à créer" value={r.compte} onChange={(e) => changer({ compte: e.target.value.trim() })} autoComplete="off" autoCapitalize="none" spellCheck={false} {...montrer(erreurs.compte)} />
        )}
        {prepare && motDePasse(serveur ? "Mot de passe du compte Administrator" : "Mot de passe", serveur ? "8 caractères au minimum, de trois sortes." : "8 caractères au minimum.")}
        {prepare && serveur && !evaluation && (
          <Input label="Clé de produit" required={false} className="font-mono" value={r.cle} onChange={(e) => changer({ cle: e.target.value.trim() })} autoComplete="off" autoCapitalize="characters" spellCheck={false}
            {...aide("cle", "Vous pourrez aussi la saisir plus tard dans Windows.")} {...montrer(erreurs.cle)} />
        )}
        {compteASaisir && (
          <>
            {proxmox ? (
              <Input label="Adresse e-mail" type="email" value={r.courriel} onChange={(e) => changer({ courriel: e.target.value })} placeholder="admin@exemple.test" autoComplete="off" {...montrer(erreurs.courriel)} />
            ) : !xcpNg && (
              <Input label="Compte à créer" value={r.compte} onChange={(e) => changer({ compte: e.target.value.trim() })} autoComplete="off" autoCapitalize="none" spellCheck={false} {...montrer(erreurs.compte)} />
            )}
            {motDePasse(proxmox || xcpNg ? "Mot de passe du compte root" : "Mot de passe", "12 caractères au minimum. TWT Deploy ne vous le remontrera pas.")}
            <SensitiveInput label="Le même mot de passe" value={r.motDePasse2} onValueChange={(v) => changer({ motDePasse2: v })} autoComplete="new-password" {...montrer(erreurs.motDePasse2)} />
          </>
        )}
        {debian && !r.racine && modele?.root && motDePasseRoot}
        {!debian && <p className="m-0 text-sm text-pretty text-kumo-subtle">L’adresse de l’appareil est donnée automatiquement par le réseau (DHCP).</p>}
        {regional && (
          <Repli ouvert={region} ouvrir={setRegion} titre="Réglages régionaux">
            {choixRegion("langue", "Langue", regional.locales, duModele?.locale || "en_US.UTF-8")}
            {choixRegion("clavier", "Clavier", regional.keymaps, duModele?.keymap || "us")}
            <Input label="Fuseau horaire" value={r.fuseau} onChange={(e) => changer({ fuseau: e.target.value })} maxLength={64} autoCapitalize="none" spellCheck={false}
              placeholder={duModele?.zone || "UTC"} description={modele ? "Un champ vide garde le fuseau du modèle." : "Indiquez un fuseau comme Europe/Paris. Un champ vide garde UTC."} />
          </Repli>
        )}
        {kickstart && clesSsh(modele?.linux?.admin_user_pubkeys)}
        {debian && manuel && options.debian.cards.length > 0 && (
          <Repli ouvert={avance} ouvrir={setAvance} titre="Réglages du réseau">
            <ReseauDeLInstallation cartes={options.debian.cards} dns={options.network.dns} parCarte={r.parCarte} champs={r.cartes} changer={changer} />
          </Repli>
        )}
        {debian && !manuel && (
          <Repli ouvert={avance} ouvrir={setAvance} titre="Réglages du réseau">
            <Radio.Group legend="Adresse de l’appareil" value={r.reseau || "modele"} onValueChange={(v) => changer({ reseau: v === "modele" ? "" : (v as Reglages["reseau"]) })}>
              <Radio.Item value="modele" label={suivre} />
              <Radio.Item value="dhcp" label="Automatique, donnée par votre routeur (DHCP)" />
              <Radio.Item value="reservation" disabled={!options.network.reservations} label={options.network.reservations ? "Réservée par TWT Deploy" : "Réservée par TWT Deploy, quand il distribue les adresses"} />
              <Radio.Item value="static" label="Fixe, que vous choisissez" />
            </Radio.Group>
            {options.network.reserved_ip && (r.reseau === "dhcp" || r.reseau === "static") && (
              <p className="m-0 text-sm text-kumo-subtle">L’adresse réservée actuelle, <span className="donnee">{options.network.reserved_ip}</span>, sera retirée.</p>
            )}
            {r.reseau === "reservation" && (
              <Input label="Adresse IPv4 à réserver" required={false} className="font-mono" value={r.ip} onChange={(e) => changer({ ip: e.target.value.trim() })} placeholder="192.0.2.50" inputMode="decimal"
                {...aide("ip", "Vide : l’adresse fixe prévue par le modèle.")} {...montrer(erreurs.ip)} />
            )}
            {r.reseau === "static" && (
              <div className="grid gap-4 sm:grid-cols-2">
                <div className="sm:col-span-2"><Input label="Adresse IP" className="font-mono" value={r.ip} onChange={(e) => changer({ ip: e.target.value.trim() })} placeholder="192.0.2.40" inputMode="decimal" {...montrer(erreurs.ip)} /></div>
                <Input label="Préfixe réseau" className="font-mono" value={r.prefixe} onChange={(e) => changer({ prefixe: e.target.value.trim() })} inputMode="numeric" {...montrer(erreurs.prefixe)} />
                <Input label="Passerelle" required={false} className="font-mono" value={r.passerelle} onChange={(e) => changer({ passerelle: e.target.value.trim() })} placeholder="192.0.2.1" inputMode="decimal" {...montrer(erreurs.passerelle)} />
                <div className="sm:col-span-2"><Input label="Serveurs DNS" required={false} className="font-mono" value={r.dns} onChange={(e) => changer({ dns: e.target.value })} {...montrer(erreurs.dns)} /></div>
              </div>
            )}
          </Repli>
        )}
        {debian && (
          <Repli ouvert={propre} ouvrir={setPropre} titre="Compte administrateur et réglages de cette installation">
            <p className="m-0 text-sm text-kumo-subtle">{manuel && !modele ? "Sans modèle, l’identifiant est obligatoire, avec un mot de passe ou une clé SSH."
              : <>Un champ laissé vide garde la valeur {reprise ? "de la dernière configuration" : "du modèle"}.</>}</p>
            {modele && !modele.acces && <p className="m-0 text-sm text-kumo-subtle">Ce modèle n’a ni mot de passe ni clé SSH : saisissez le mot de passe du compte.</p>}
            <Input label="Identifiant du compte" value={r.identifiant} onChange={(e) => changer({ identifiant: e.target.value.trim() })} placeholder={modele?.compte} maxLength={32} autoComplete="off" autoCapitalize="none" spellCheck={false} {...montrer(erreurs.identifiant)} />
            <Input label="Nom complet" value={r.nomComplet} onChange={(e) => changer({ nomComplet: e.target.value })} maxLength={128} autoComplete="off" spellCheck={false} />
            <Input label="Groupes" value={r.groupes} onChange={(e) => changer({ groupes: e.target.value })} maxLength={256} autoComplete="off" autoCapitalize="none" spellCheck={false} description="Des noms séparés par des virgules." />
            <SensitiveInput label="Nouveau mot de passe du compte" value={r.secret} onValueChange={(v) => changer({ secret: v })} autoComplete="new-password" {...aide("secret", "12 caractères au minimum.")} {...montrer(erreurs.secret)} />
            <SensitiveInput label="Le même nouveau mot de passe" value={r.secret2} onValueChange={(v) => changer({ secret2: v })} autoComplete="new-password" {...montrer(erreurs.secret2)} />
            {clesSsh()}
            <Radio.Group legend="Connexion root" value={r.racine || "modele"} onValueChange={(v) => changer({ racine: v === "modele" ? "" : (v as Reglages["racine"]) })}>
              <Radio.Item value="modele" label={suivre} />
              <Radio.Item value="disabled" label="Désactivée" />
              <Radio.Item value="enabled" label="Autorisée, avec un mot de passe root saisi pour cette installation" />
            </Radio.Group>
            {r.racine === "enabled" && motDePasseRoot}
            <Repli ouvert={fin} ouvrir={setFin} titre="Réglages fins de Debian">
              {options.debian.settings.map((g) => (
                <fieldset key={g.id} className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
                  <legend className="mb-4 p-0 text-base font-medium text-kumo-default">{g.title}</legend>
                  {g.fields.map((c) => (
                    <div key={c.key} className="contents" ref={champRefuse === c.key ? reglageRefuse : undefined}>
                      <ChampLibre c={c} valeur={r.fins[c.key] ?? ""} changer={(x) => changer({ fins: { ...r.fins, [c.key]: x } })}
                        erreur={refusFin?.champ === c.key ? refusFin.message : undefined} />
                    </div>
                  ))}
                </fieldset>
              ))}
            </Repli>
          </Repli>
        )}
        {proposeAnsible(systeme) && options.ansible && (
          <Repli ouvert={expert} ouvrir={setExpert} titre="Avancé : configuration Ansible">
            <Radio.Group legend="Après l’installation" value={r.ansible || "modele"} onValueChange={(v) => changer({ ansible: v === "modele" ? "" : (v as Reglages["ansible"]) })}>
              <Radio.Item value="modele" label={kickstart && !modele ? "Aucun playbook" : suivre} />
              <Radio.Item value="off" label="Installer sans Ansible" />
              <Radio.Item value="override" disabled={options.ansible.mode === "pending" || !cleAnsible} label="Choisir le playbook et les variables" />
            </Radio.Group>
            {options.ansible.mode === "pending" && <p className="m-0 text-sm text-kumo-subtle">Les sources Ansible ne sont pas encore vérifiées : le playbook ne peut pas être choisi.</p>}
            {!cleAnsible && <p className="m-0 text-sm text-kumo-subtle">Renseignez le compte technique et la clé publique dans les réglages Ansible.</p>}
            {r.ansible === "override" && (
              <>
                {options.ansible.mode === "profile" ? (
                  <Select label="Playbook" className="w-full" value={r.playbook} onValueChange={(v) => changer({ playbook: String(v) })}
                    items={{ "": "Choisir…", ...Object.fromEntries(options.ansible.playbooks.map((p) => [p, p])) }} {...montrer(erreurs.playbook)} />
                ) : (
                  <Input label="Playbook" className="font-mono" value={r.playbook} onChange={(e) => changer({ playbook: e.target.value.trim() })} placeholder="poste" autoComplete="off" autoCapitalize="none" spellCheck={false}
                    {...aide("playbook", "Indiquez le nom du fichier sans son extension.")} {...montrer(erreurs.playbook)} />
                )}
                <InputArea label="Variables supplémentaires (objet JSON)" className="font-mono" rows={3} maxLength={8192} value={r.variables} onChange={(e) => changer({ variables: e.target.value })} spellCheck={false}
                  {...aide("variables", "Utilisez Ansible Vault pour les secrets.")} {...montrer(erreurs.variables)} />
              </>
            )}
          </Repli>
        )}
        {essaye && Object.keys(erreurs).length > 0 && <p role="alert" className="m-0 text-sm text-kumo-danger">Corrigez les champs signalés.</p>}
        {fiche.display_state === "installe" && <p className="m-0 text-sm text-kumo-subtle">Cet appareil a déjà un système : il sera remplacé.</p>}
        <Retour vers={retour}><Button type="submit" variant="primary" disabled={envoi}>{applications ? "Continuer" : "Vérifier avant d’installer"}</Button></Retour>
      </form>
    </CarteChoix>
  );
}

/* -------------------------------------------------------------------- Vérification */

function libelleReseau({ systeme, modele, reglages: r }: Saisie): string {
  if (systeme.type !== "debian") return "Automatique (DHCP)";
  if (r.reseau === "static") return `Adresse fixe ${r.ip}/${r.prefixe}`;
  if (r.reseau === "reservation") return r.ip ? `${r.ip}, réservée par TWT Deploy` : "Réservée par TWT Deploy";
  return r.reseau === "dhcp" ? "Automatique (DHCP)" : modele?.id === REPRISE ? "Comme la dernière fois" : "Selon le modèle";
}

function compte(saisie: Saisie): string {
  const { systeme, modele, reglages: r } = saisie;
  if (systeme.type === "windows") return !prepareWindows(saisie) ? "À créer sur l’appareil" : estServeurWindows(systeme) ? "Administrator" : r.compte;
  if (systeme.type === "debian" && r.identifiant) return r.identifiant;
  return modele?.compte || (estProxmox(systeme.famille) || systeme.famille === "xcp-ng" ? "root" : r.compte);
}

function reglagesKickstartDits(r: Reglages, options: OptionsInstallation) {
  return [
    { libelle: "Langue", valeur: options.linux?.regional?.locales.find((option) => option.value === r.langue)?.label ?? r.langue },
    { libelle: "Clavier", valeur: options.linux?.regional?.keymaps.find((option) => option.value === r.clavier)?.label ?? r.clavier },
    { libelle: "Fuseau horaire", valeur: r.fuseau.trim() },
    { libelle: "Clés SSH", valeur: r.cles.trim() ? String(r.cles.split("\n").filter((ligne) => ligne.trim()).length) : "" },
  ].filter((ligne) => ligne.valeur);
}

function ansible({ systeme, reglages: r }: Saisie): string | undefined {
  if (!proposeAnsible(systeme)) return undefined;
  return r.ansible === "off" ? "Désactivé pour cette installation" : r.ansible === "override" ? r.playbook : undefined;
}

export function EtapeVerification({ fiche, options, saisie, disque, envoi, applications, retour, lancer }: {
  fiche: FicheAppareil; options: OptionsInstallation; saisie: Saisie; /** Absent quand Windows le demande sur l’appareil. */ disque: DisquePropose | undefined;
  envoi: boolean; applications?: string; retour: () => void; lancer: (redemarrer: boolean) => void;
}) {
  const { systeme, modele, reglages: r } = saisie;
  const [accord, setAccord] = useState(false);
  const [attente, setAttente] = useState(false);
  const [redemarrer, setRedemarrer] = useState(false);
  const enTest = fiche.display_state === "diagnostic";
  const d = disque?.disque;
  const autres = (fiche.inventory?.disks ?? []).filter((x) => x.path !== d?.path);
  const windows = systeme.type === "windows";
  const nomme = !windows || prepareWindows(saisie);
  const remplacee = windows && options.windows?.replaces && options.windows.replaces.id !== fiche.id ? options.windows.replaces.name : undefined;
  const lignes: { libelle: string; valeur: ReactNode }[] = [
    { libelle: "Appareil", valeur: fiche.hostname && fiche.model ? `${fiche.hostname} (${fiche.vendor} ${fiche.model})` : nomAppareil(fiche) },
    ...(nomme && r.nom !== fiche.hostname ? [{ libelle: windows ? "Nom Windows" : "Nouveau nom", valeur: r.nom }] : []),
    { libelle: "Système", valeur: <span className="flex items-center gap-2"><LogoFamille id={systeme.famille} taille={16} />{systeme.nom}</span> },
    ...(modele ? [{ libelle: "Modèle", valeur: modele.nom }] : []),
    { libelle: "Compte", valeur: compte(saisie) },
    { libelle: "Réseau", valeur: libelleReseau(saisie) },
    ...(ansible(saisie) ? [{ libelle: "Ansible", valeur: ansible(saisie) }] : []),
    ...(applications ? [{ libelle: "Applications", valeur: applications }] : []),
    ...(modele?.remplace ? [{ libelle: "Version", valeur: `${systeme.nom} à la place de ${modele.remplace}` }] : []),
  ];
  const propres = systeme.type === "debian" ? surchargesDites(r, options.debian.settings)
    : utiliseKickstart(systeme.famille) ? reglagesKickstartDits(r, options) : [];
  const partitions = d ? lignesPartitions(d) : [];
  const pret = (!d || accord) && (!enTest || attente);

  return (
    <CarteChoix titre={`Installer ${systeme.nom} ?`}
      texte={`Relisez, puis confirmez. L’installation commencera ${enTest ? "après le test des disques, au démarrage suivant de l’appareil par le réseau" : "au prochain démarrage de l’appareil par le réseau"}.${windows ? " Pour Windows, le démarrage et la copie doivent tenir dans l’heure." : ""}`}>
      <Resume lignes={lignes} />
      {propres.length > 0 && (
        <>
          <h3 className="mt-5 mb-2 text-sm font-medium text-kumo-subtle">Propre à cette installation</h3>
          <Resume lignes={propres} />
        </>
      )}

      <div className="mt-4 overflow-hidden rounded-xl bg-kumo-danger-tint ring ring-kumo-danger/40">
        <div className="flex gap-3 px-4 py-3.5">
          <WarningOctagonIcon size={20} weight="fill" className="mt-0.5 shrink-0 text-kumo-danger" />
          <div className="min-w-0 flex-1 text-base">
            {!d ? (
              <p className="m-0 font-semibold text-kumo-default">Le disque choisi dans les écrans de Windows sera effacé</p>
            ) : (
              <>
                <p className="m-0 font-semibold text-kumo-default">Ce disque de {taille(d.size_bytes)} sera entièrement effacé</p>
                <p className="mt-2 mb-0 text-sm text-kumo-default">{d.model ? `${d.model} · ` : ""}<span className="donnee">{d.path}</span>{sansIdentifiant(d)}</p>
                {partitions.length > 0 ? (
                  <>
                    <p className="mt-2 mb-1 text-sm font-medium text-kumo-default">Vous perdrez pour de bon :</p>
                    <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm text-kumo-default">
                      {partitions.map((p) => <li key={p.nom} className="flex justify-between gap-4"><span>{p.contenu}</span><span className="chiffres shrink-0">{p.taille}</span></li>)}
                    </ul>
                  </>
                ) : (
                  <p className="mt-2 mb-0 text-sm text-kumo-default">{d.filesystem_status === "available" ? "Aucun fichier n’y a été détecté lors de l’inventaire." : "Son contenu n’a pas pu être lu : considérez qu’il contient des fichiers."}</p>
                )}
              </>
            )}
          </div>
        </div>
      </div>
      {remplacee && <Banner className="mt-3" variant="alert" title={`L’installation Windows prévue sur ${remplacee} sera annulée`} description="Le serveur ne prépare qu’un Windows à la fois." />}
      {d && autres.length > 0 && (
        <p className="mt-3 mb-0 text-sm text-pretty text-kumo-subtle">
          {autres.length > 1 ? "Les autres disques ne sont pas concernés : " : "L’autre disque n’est pas concerné : "}
          {autres.map((x) => `${taille(x.size_bytes)}${contenuDisque(x) ? ` (${contenuDisque(x)})` : ""}`).join(", ")}.
        </p>
      )}

      <div className="mt-5 flex flex-col gap-3">
        {enTest && <Checkbox checked={attente} onCheckedChange={(v) => setAttente(Boolean(v))} label="Attendre la fin du test avant d’installer. Un disque défectueux annulera l’installation." />}
        {d && <Checkbox checked={accord} onCheckedChange={(v) => setAccord(Boolean(v))} label={partitions.length > 0 ? "J’ai compris que le contenu de ce disque sera perdu" : "J’ai compris que ce disque sera effacé"} />}
        {systeme.type === "debian" && (
          <Checkbox checked={redemarrer} onCheckedChange={(v) => setRedemarrer(Boolean(v))} label={enTest ? "Redémarrer vers l’installation dès que le test réussit" : "Demander aussi le redémarrage de l’appareil"} />
        )}
      </div>
      <Retour vers={retour}>
        <Button variant="destructive" disabled={!pret || envoi} onClick={() => lancer(redemarrer)}>{d ? "Effacer le disque et installer" : "Programmer l’installation"}</Button>
      </Retour>
    </CarteChoix>
  );
}
