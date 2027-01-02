import { Badge, Banner, Button, LayerDialog, Loader, Radio, cn, type ButtonProps } from "@cloudflare/kumo";
import { ArrowCircleUpIcon, CheckCircleIcon, CircleIcon, DatabaseIcon, LockSimpleIcon, WarningOctagonIcon, XCircleIcon, type Icon } from "@phosphor-icons/react";
import { useState } from "react";
import { source } from "@donnees";
import { invalider } from "../api/signal.ts";
import type { ApplicationServeur, DetailApplication } from "../api/types.ts";
import { ChampConfirmation, Confirmation, Copiable } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { annoncer } from "../messages.ts";
import { dateListe } from "../temps.ts";
import { avancement, duree, etapesDe, etatDe, retourDe, type EtatApplication } from "./suivi-application.ts";

/** La date en début de ligne : « Aujourd’hui à 15:18 ». */
export const dite = (iso: string) => dateListe(iso).replace(/^./, (c) => c.toUpperCase());

const REFUS = "Vous n’avez pas l’autorisation d’effectuer cette action.";

/** Un bouton visible mais interdit dit pourquoi, à la souris comme au clavier. */
export function Agir({ raison, ...props }: Omit<ButtonProps, "title"> & { raison?: string | undefined }) {
  const motif = peut(useMoi(), "applications.write") ? raison : REFUS;
  return <Button {...(props as ButtonProps)} {...(motif ? { disabled: true, title: motif } : {})} />;
}

const ETATS: Record<EtatApplication, { libelle: string; ton: "error" | "info" | "secondary" | "outline"; icone: Icon | null }> = {
  arretee: { libelle: "Arrêtée", ton: "error", icone: XCircleIcon },
  interrompue: { libelle: "Opération interrompue", ton: "error", icone: WarningOctagonIcon },
  echec: { libelle: "Échec", ton: "error", icone: WarningOctagonIcon },
  cours: { libelle: "", ton: "outline", icone: null },
  nouvelle: { libelle: "Nouvelle version", ton: "info", icone: ArrowCircleUpIcon },
  figee: { libelle: "Version conservée", ton: "secondary", icone: LockSimpleIcon },
  ajour: { libelle: "À jour", ton: "secondary", icone: CheckCircleIcon },
};
const EN_COURS: Record<ApplicationServeur["operation"], string> = {
  install: "Installation en cours", update: "Mise à jour en cours", rollback: "Retour en cours", restore: "Restauration en cours",
  recover: "Remise en service", backup: "Sauvegarde en cours", "reset-access": "Réinitialisation de l’accès", remove: "Retrait en cours",
};

export function BadgeApplication({ app }: { app: ApplicationServeur }) {
  const etat = etatDe(app);
  const { libelle, ton, icone: Icone } = ETATS[etat];
  const remise = retourDe(app.steps);
  const dit = etat === "cours" ? (remise ? "Retour à l’état précédent" : EN_COURS[app.operation])
    : etat === "echec" && app.operation === "update" && remise === "ok" ? "Échec, ancienne version remise" : libelle;
  return (
    <Badge variant={ton} className="whitespace-nowrap">
      <span className="inline-flex items-center gap-1.5">
        {Icone ? <Icone size={13} weight={ton === "secondary" ? "regular" : "fill"} aria-hidden /> : <Loader size={11} aria-hidden="true" />}
        {dit}
      </span>
    </Badge>
  );
}

export const BadgeBase = () => <Badge variant="warning" className="whitespace-nowrap"><span className="inline-flex items-center gap-1.5"><DatabaseIcon size={13} aria-hidden />Modifie la base de données</span></Badge>;

/** L’empreinte complète se copie ; l’écran n’en montre que le début. */
export function Empreinte({ valeur }: { valeur: string }) {
  return <span className="inline-flex max-w-full items-center gap-1"><span className="donnee">{valeur.slice(7, 19)}</span><Copiable valeur={valeur} nom="Copier l’empreinte complète" iconeSeule /></span>;
}

export function Nouveautes({ liste }: { liste: string[] }) {
  return <ul className="m-0 flex list-disc flex-col gap-1 pl-4.5 text-base text-kumo-default marker:text-kumo-subtle">{liste.map((n) => <li key={n}>{n}</li>)}</ul>;
}

/* ------------------------------------------------------------------ Étapes en direct */

type Point = "fait" | "cours" | "echec" | "attente";
function Repere({ etat }: { etat: Point }) {
  if (etat === "cours") return <Loader size={18} aria-hidden="true" />;
  const I = etat === "fait" ? CheckCircleIcon : etat === "echec" ? XCircleIcon : CircleIcon;
  return <I size={20} weight={etat === "attente" ? "regular" : "fill"} className={etat === "fait" ? "text-kumo-success" : etat === "echec" ? "text-kumo-danger" : "text-kumo-inactive"} aria-hidden />;
}
const DITS: Record<Point, string> = { fait: "Terminé", cours: "En cours", echec: "Échec", attente: "À venir" };

export function Etapes({ app }: { app: ApplicationServeur }) {
  const etapes = etapesDe(app.operation, app.target_version ?? app.version);
  if (!etapes) return null;
  const fait = avancement(app.operation, app.steps);
  const recul = retourDe(app.steps) !== undefined;
  const lignes: { nom: string; detail: string; etat: Point }[] = recul
    ? [...etapes.slice(0, fait).map((e) => ({ ...e, etat: "fait" as const })),
      { nom: etapes[fait]?.nom ?? "Ouverture", detail: "Cette étape n’a pas abouti.", etat: "echec" },
      { nom: `Retour à la ${app.version}`, detail: "L’état précédent est remis. L’adresse reste fermée.", etat: "cours" }]
    : etapes.map((e, n) => ({ ...e, etat: n < fait ? "fait" : n === fait && app.status === "running" ? "cours" : "attente" }));
  return (
    <ol className="m-0 grid list-none gap-x-6 gap-y-4 p-0 @min-[640px]:grid-cols-4" aria-label="Étapes">
      {lignes.map((l) => (
        <li key={l.nom} className="flex gap-2.5" aria-current={l.etat === "cours" ? "step" : undefined}>
          <span className="flex h-5.5 shrink-0 items-center"><Repere etat={l.etat} /></span>
          <span className="min-w-0">
            <span className={cn("block text-base", l.etat === "attente" ? "text-kumo-subtle" : "font-medium text-kumo-default")}>{l.nom}<span className="sr-only"> : {DITS[l.etat]}</span></span>
            <span className="block text-sm text-pretty text-kumo-subtle">{l.detail}</span>
          </span>
        </li>
      ))}
    </ol>
  );
}

/* ------------------------------------------------------------------------- Retour */

/** Deux retours très différents : garder les données, ou les reprendre à la date de la sauvegarde. */
export function FenetreRetour({ app, ouvert, fermer }: { app: DetailApplication; ouvert: boolean; fermer: () => void }) {
  const [choix, setChoix] = useState<string>();
  const [mot, setMot] = useState("");
  const vise = app.previous.find((p) => p.version === choix) ?? app.previous[0];
  if (!vise) return null;
  const perte = !vise.keeps_data;
  const quitter = () => { fermer(); setMot(""); setChoix(undefined); };
  return (
    <Confirmation ouvert={ouvert} fermer={quitter} titre={`Revenir à la ${vise.version} ?`} danger={perte} bloque={perte && mot !== app.application}
      texte={`${app.name} sur ${app.host.name}, aujourd’hui en ${app.version}.`} action={perte ? "Restaurer l’ancienne version" : `Revenir à la ${vise.version}`}
      surAction={async () => {
        await source.commanderApplication(app.id, "rollback", { version: vise.version, ...(perte ? { confirm: mot } : {}) });
        invalider();
        annoncer("Retour programmé");
      }}>
      <div className="flex flex-col gap-4">
        {app.previous.length > 1 && (
          <Radio.Group legend="Version" value={vise.version} onValueChange={(v) => { setChoix(v); setMot(""); }}>
            {app.previous.map((p) => <Radio.Item key={p.version} value={p.version} label={p.version} />)}
          </Radio.Group>
        )}
        {perte ? (
          <>
            <Banner variant="error" title={`Les données reçues depuis ${duree(vise.backup_at)} seront perdues`}
              description={`La base de données a été modifiée depuis et la ${vise.version} ne sait plus la lire. La sauvegarde du ${dateListe(vise.backup_at).replace(/^aujourd’hui/, "jour")} doit être restaurée.`} />
            <p className="m-0 text-base text-pretty">L’état actuel est copié avant la restauration. Cette copie ne s’ouvre qu’avec la {app.version}.</p>
            <ChampConfirmation mot={app.application} valeur={mot} surSaisie={setMot} />
          </>
        ) : <p className="m-0 text-base text-pretty">Les données sont conservées. L’application est coupée une à deux minutes.</p>}
      </div>
    </Confirmation>
  );
}

/* ------------------------------------------------------------------------ Journal */

const NOMS: Record<string, string> = { machine: "serveur", base: "base", application: "application", certificat: "certificat", controle: "contrôle", retour: "retour" };
const DITES: Record<string, string> = {
  en_cours: "commencée", ok: "terminée", echec: "échec", delegue: "confié au serveur web existant", demarree: "démarrée",
  sauvegardee: "sauvegardée", retiree: "retirée",
};

export function FenetreJournal({ app, ouvert, fermer }: { app: ApplicationServeur; ouvert: boolean; fermer: () => void }) {
  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content size="lg">
        <LayerDialog.Title>Journal de l’opération</LayerDialog.Title>
        <LayerDialog.Description>{app.name} sur {app.host.name}{app.target_version ? `, vers la ${app.target_version}` : ""}.</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-4">
            {app.steps.length > 0 && <ol className="m-0 list-none rounded-lg bg-kumo-recessed p-4 font-mono text-[13px] leading-6" aria-label="Journal">
              {app.steps.map(([etape, etat, at], n) => (
                <li key={n} className="grid grid-cols-[8ch_12ch_minmax(0,1fr)] gap-x-[1.5ch]">
                  <span className="text-kumo-subtle">{at === null ? "" : new Date(at * 1000).toLocaleTimeString("fr-FR")}</span>
                  <span>{NOMS[etape] ?? etape}</span>
                  <span className="break-words">{DITES[etat] ?? etat}</span>
                </li>
              ))}
            </ol>}
            {app.reason && <p className="m-0 text-base wrap-anywhere whitespace-pre-line">{app.reason}</p>}
          </div>
        </LayerDialog.Body>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
