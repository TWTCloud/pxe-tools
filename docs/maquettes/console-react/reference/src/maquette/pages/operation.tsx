/** Suivi d’un effacement ou d’un test de disques : où il en est, disque par disque. */
import { Button, Collapsible, LinkButton, Loader, Meter, cn } from "@cloudflare/kumo";
import { CaretRightIcon, CheckIcon, XCircleIcon, XIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { BadgeIssue, Carte, Confirmation, Details, EnTete, Page } from "../composants.tsx";
import type { Appareil, Issue } from "../donnees.ts";
import { ETAPES_OPERATION, annoncer, annulerTest, cloturerOperation, de, nomAppareil, useMaquette, type Operation } from "../magasin.ts";
import { lien } from "../route.ts";
import { FenetreAction, type DemandeAction } from "./actions.tsx";

const enCours = (o: Operation) => o.issue === "attente" || o.issue === "encours";

export function SuiviOperation({ appareil: a }: { appareil: Appareil }) {
  const { operations } = useMaquette();
  const o = operations[a.id];
  const [cloture, setCloture] = useState(false);
  const [action, setAction] = useState<DemandeAction | null>(null);
  const nom = nomAppareil(a);

  if (!o)
    return (
      <Page>
        <EnTete titre="Aucune opération à suivre" texte={`Aucun effacement ni test de disques n’est en cours sur ${nom}. Les opérations passées sont dans son activité.`}
          actions={<LinkButton href={lien(`/appareils/${a.id}/activite`)} variant="secondary">Voir son activité</LinkButton>} />
      </Page>
    );

  const effacement = o.type === "effacement";
  return (
    <Page className="max-w-[1080px]">
      <EnTete
        titre={<>{effacement ? "Effacement" : "Test des disques"} <span className="whitespace-nowrap">{de(nom)}</span></>}
        etiquette={<BadgeIssue issue={o.issue} />}
        texte={<>Sur <a href={lien(`/appareils/${a.id}`)} className="text-kumo-default underline decoration-kumo-line underline-offset-3 hover:decoration-current">{nom}</a>, demandé {o.demandee}.</>}
        actions={!enCours(o) ? undefined : effacement
          ? <Button variant="secondary" onClick={() => setCloture(true)}>Clôturer le suivi…</Button>
          : <Button variant="secondary" onClick={() => { annulerTest(a.id); annoncer("Test annulé", nom, "default"); }}>Annuler le test</Button>}
      />

      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_320px]">
        <div className="double-bordure min-w-0">
          <div className="overflow-hidden rounded-[10px] bg-kumo-base ring ring-kumo-line">
            <Maintenant a={a} o={o} relancer={() => setAction({ nom: effacement ? "effacer" : "tester", appareils: [a] })} />
            <DisquesSuivis a={a} o={o} />
            <Etapes o={o} />
            <Journal o={o} />
          </div>
        </div>
        <Carte titre="Vos choix">
          <Details lignes={[
            { libelle: "Opération", valeur: effacement ? "Effacement" : "Test des disques" },
            { libelle: "Disques", valeur: String(o.disques.length) },
            { libelle: "Ensuite", valeur: o.apres },
          ]} />
        </Carte>
      </div>

      <Confirmation
        ouvert={cloture} fermer={() => setCloture(false)} titre="Clôturer le suivi ?" action="Clôturer le suivi" danger
        texte={o.issue === "attente"
          ? "L’effacement n’a pas commencé. Si vous clôturez, l’appareil ne sera pas effacé à son prochain démarrage."
          : <>TWT Deploy cessera d’attendre des nouvelles de l’appareil. <strong className="font-medium text-kumo-default">Cela n’arrête pas l’effacement</strong> : allez d’abord voir son écran.</>}
        surAction={() => { cloturerOperation(a.id); annoncer("Suivi clôturé", nom, "default"); }}
      />
      <FenetreAction demande={action} fermer={() => setAction(null)} />
    </Page>
  );
}

function Maintenant({ a, o, relancer }: { a: Appareil; o: Operation; relancer: () => void }) {
  const effacement = o.type === "effacement";
  const nom = nomAppareil(a);
  const contenu: Record<Issue, { titre: ReactNode; texte: ReactNode; actions?: ReactNode }> = {
    attente: {
      titre: `Démarrez ${nom} pour commencer`,
      texte: `Allumez-le, ou redémarrez-le s’il est déjà allumé. ${effacement ? "L’effacement" : "Le test"} part tout seul dès qu’il passe par le réseau.`,
    },
    encours: {
      titre: effacement ? "Effacement en cours" : "Test des disques en cours",
      texte: <>
        <p className="m-0">Laissez l’appareil allumé et branché. Vous pouvez quitter cette page.{effacement && " Un effacement ne s’annule pas."}</p>
        <p className="mt-1 mb-0 text-sm text-kumo-subtle">Dernier signal reçu {o.dernierSignal}. Cette page s’actualise seule.</p>
      </>,
    },
    reussie: {
      titre: effacement ? "Les disques choisis sont vides" : "Test terminé",
      texte: effacement ? "Plus aucun fichier à récupérer sur ces disques." : "La note et le conseil d’emploi de chaque disque sont dans l’onglet Disques.",
      actions: effacement
        ? <LinkButton href={lien(`/appareils/${a.id}/installer`)} variant="primary">Installer un système</LinkButton>
        : <LinkButton href={lien(`/appareils/${a.id}/disques`)} variant="primary">Voir les résultats</LinkButton>,
    },
    echec: {
      titre: <span className="flex items-center gap-2.5"><XCircleIcon size={24} weight="fill" className="shrink-0 text-kumo-danger" />{o.cause ?? "L’opération s’est arrêtée."}</span>,
      texte: "Regardez le journal ci-dessous et l’état des disques avant de recommencer.",
      actions: <Button variant="primary" onClick={relancer}>{effacement ? "Reprogrammer l’effacement…" : "Reprogrammer le test…"}</Button>,
    },
    annulee: { titre: "Test annulé", texte: "TWT Deploy n’attend plus de signal de l’appareil. Le test s’arrête à son prochain contact." },
    cloturee: {
      titre: "Suivi clôturé",
      texte: "TWT Deploy ne sait pas comment l’effacement s’est terminé. Regardez l’écran de l’appareil, puis corrigez son état dans ses réglages.",
      actions: <LinkButton href={lien(`/appareils/${a.id}/reglages`)} variant="secondary">Corriger son état</LinkButton>,
    },
  };
  const bloc = contenu[o.issue];
  return (
    <div className={cn("border-b border-kumo-hairline px-5 py-5 sm:px-6", o.issue === "echec" && "bg-kumo-danger-tint")} role="status">
      <h2 className="m-0 text-[19px] leading-7 font-semibold tracking-[-0.01em] text-kumo-default">{bloc.titre}</h2>
      <div className="mt-1 text-base text-pretty text-kumo-default">{bloc.texte}</div>
      {bloc.actions && <div className="mt-4 flex flex-wrap gap-2">{bloc.actions}</div>}
    </div>
  );
}

function DisquesSuivis({ a, o }: { a: Appareil; o: Operation }) {
  return (
    <ul aria-label="Avancement par disque" className="m-0 list-none border-b border-kumo-hairline p-0">
      {o.disques.map((suivi) => {
        const d = a.disques.find((x) => x.id === suivi.id);
        return (
          <li key={suivi.id} className="border-t border-kumo-hairline px-5 py-4 first:border-t-0 sm:px-6">
            <p className="m-0 text-base font-medium text-kumo-default">{d ? `${d.taille}, ${d.type}` : "Disque"} <span className="donnee font-normal text-kumo-subtle">{d?.chemin}</span></p>
            <p className="mt-0.5 mb-0 text-sm text-kumo-subtle">{suivi.mode}</p>
            {suivi.progres === undefined ? (
              <p className="mt-2 mb-0 text-sm text-kumo-subtle">{o.issue === "attente" || o.issue === "encours" ? "En attente de son tour." : "Pas commencé."}</p>
            ) : (
              <Meter label="Avancement" value={suivi.progres} customValue={`${suivi.progres} %`} className="mt-2 w-full" indicatorClassName={cn("bg-none", suivi.progres === 100 ? "bg-kumo-success" : "bg-kumo-contrast")} />
            )}
            {(suivi.passe !== undefined || suivi.blocs !== undefined) && (
              <p className="chiffres mt-1.5 mb-0 flex flex-wrap gap-x-3 text-sm text-kumo-subtle">
                {suivi.passe !== undefined && suivi.progres !== 100 && <span>Passe {suivi.passe}</span>}
                {suivi.blocs !== undefined && <span className={cn(suivi.blocs > 0 && "font-medium text-kumo-warning")}>{suivi.blocs} bloc{suivi.blocs > 1 ? "s" : ""} défectueux</span>}
                {suivi.restant && enCours(o) && <span>Encore environ {suivi.restant}</span>}
              </p>
            )}
          </li>
        );
      })}
    </ul>
  );
}

function Etapes({ o }: { o: Operation }) {
  const etapes = ETAPES_OPERATION[o.type];
  return (
    <ol aria-label="Étapes" className="m-0 list-none px-5 py-5 sm:px-6">
      {etapes.map((titre, n) => {
        const faite = n < o.etape;
        const active = n === o.etape && !faite;
        const echec = active && o.issue === "echec";
        const marche = active && o.issue === "encours";
        const etat = faite ? o.heures[n] : echec ? "En échec" : marche ? "En cours" : active && o.issue === "attente" ? "En attente" : enCours(o) ? "À venir" : "Non atteinte";
        return (
          <li key={titre} aria-current={active ? "step" : undefined} className="relative flex gap-3.5 pb-4 last:pb-0">
            {n < etapes.length - 1 && <span aria-hidden="true" className={cn("absolute top-6 bottom-0 left-[11px] w-px", faite ? "bg-kumo-success/50" : "bg-kumo-line")} />}
            <span className={cn("relative inline-flex size-[23px] shrink-0 items-center justify-center rounded-full", faite && "bg-kumo-success-tint text-kumo-success", echec && "bg-kumo-danger text-white", !faite && !echec && "bg-kumo-base ring ring-kumo-line")}>
              {faite ? <CheckIcon size={12} weight="bold" aria-label="Terminée" /> : echec ? <XIcon size={12} weight="bold" aria-label="En échec" /> : marche ? <Loader size={13} aria-label="En cours" /> : <span className="size-1.5 rounded-full bg-kumo-fill" />}
            </span>
            <span className={cn("min-w-0 flex-1 text-base leading-[23px]", active ? "font-semibold text-kumo-default" : faite ? "text-kumo-default" : "text-kumo-subtle")}>{titre}</span>
            <span className="chiffres shrink-0 text-sm leading-[23px] text-kumo-subtle">{etat}</span>
          </li>
        );
      })}
    </ol>
  );
}

function Journal({ o }: { o: Operation }) {
  const [ouvert, setOuvert] = useState(o.issue === "echec");
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert} className="border-t border-kumo-hairline">
      <Collapsible.Trigger render={<button type="button" className="flex h-11 w-full cursor-pointer items-center gap-2 px-5 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset sm:px-6"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />Journal technique</button>} />
      <Collapsible.Panel>
        {o.journal.length === 0 ? (
          <p className="m-0 bg-kumo-elevated px-5 py-4 text-sm text-kumo-subtle sm:px-6">Aucune ligne de journal pour le moment.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1.5 bg-kumo-elevated px-5 py-4 font-mono text-xs text-kumo-default sm:px-6">
            {o.journal.map((ligne, n) => <li key={n} className="break-words">{ligne}</li>)}
          </ul>
        )}
      </Collapsible.Panel>
    </Collapsible.Root>
  );
}
